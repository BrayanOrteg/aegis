//! The panel's power wave: the real watts of the last minutes as a scrolling
//! area, with a ripple on top whose size and speed say how hard the machine
//! is working right now. The shape of the original (`smart-home-panel`, a sum
//! of three sines scrolling left) is kept for the ripple; the height under it
//! is data.
//!
//! Bands split the watts into five levels: idle, light, medium, high and max.
//! The defaults come from this PC's own record (idle 31–35 W, median 48 W,
//! p90 65 W, gaming up to 278 W); `~/.config/aegis/panel` may move them:
//!
//! ```text
//! bands = 40, 80, 150, 230
//! ```

use crate::theme::Role;
use std::path::Path;

/// One of the five levels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Band {
    Idle,
    Light,
    Medium,
    High,
    Max,
}

impl Band {
    pub const ALL: [Band; 5] = [Band::Idle, Band::Light, Band::Medium, Band::High, Band::Max];

    pub fn label(self) -> &'static str {
        match self {
            Band::Idle => "reposo",
            Band::Light => "ligero",
            Band::Medium => "medio",
            Band::High => "alto",
            Band::Max => "máximo",
        }
    }

    /// Calm cyan at rest, through green and yellow, to orange and red.
    pub fn role(self) -> Role {
        match self {
            Band::Idle => Role::Info,
            Band::Light => Role::Ok,
            Band::Medium => Role::Highlight,
            Band::High => Role::Warn,
            Band::Max => Role::Critical,
        }
    }

    /// The ripple: amplitude (share of the wave's height) and speed (rad/s).
    /// At rest the surface barely breathes; at the top it churns.
    pub fn ripple(self) -> (f64, f64) {
        match self {
            Band::Idle => (0.05, 0.7),
            Band::Light => (0.08, 1.1),
            Band::Medium => (0.12, 1.7),
            Band::High => (0.16, 2.5),
            Band::Max => (0.20, 3.4),
        }
    }
}

/// The four cuts between the five bands, in watts, ascending.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bands {
    pub cuts: [f64; 4],
}

impl Default for Bands {
    fn default() -> Self {
        Bands {
            cuts: [40.0, 80.0, 150.0, 230.0],
        }
    }
}

impl Bands {
    pub fn band(&self, w: f64) -> Band {
        let i = self.cuts.iter().take_while(|&&c| w >= c).count();
        Band::ALL[i]
    }

    /// The bottom of the wave's scale: half the first cut.
    fn floor(&self) -> f64 {
        self.cuts[0] / 2.0
    }

    /// The top of the wave's scale: 40 % past the last cut.
    fn ceil(&self) -> f64 {
        self.cuts[3] * 1.4
    }

    /// Watts as a height in `0..=1`, on a log scale: idle stays visible and a
    /// game does not flatten everything else.
    pub fn level(&self, w: f64) -> f64 {
        let (lo, hi) = (self.floor(), self.ceil());
        ((w.max(lo) / lo).ln() / (hi / lo).ln()).clamp(0.0, 1.0)
    }

    /// `bands = a, b, c, d` from the panel config. Anything else (missing
    /// file, other keys, not four ascending positive numbers) keeps the
    /// defaults: a bad line must not repaint the screen.
    pub fn load(path: &Path) -> Bands {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| Bands::parse(&t))
            .unwrap_or_default()
    }

    pub fn parse(text: &str) -> Option<Bands> {
        let line = text.lines().find_map(|l| {
            let (k, v) = l.split_once('=')?;
            (k.trim() == "bands").then_some(v)
        })?;
        let v: Vec<f64> = line
            .split(',')
            .map(|s| s.trim().parse::<f64>())
            .collect::<Result<_, _>>()
            .ok()?;
        let cuts: [f64; 4] = v.try_into().ok()?;
        let ok = cuts[0] > 0.0 && cuts.windows(2).all(|p| p[0] < p[1]) && cuts[3] < 100_000.0;
        ok.then_some(Bands { cuts })
    }
}

/// The ripple's height at column `k` and time `t`: the original's three
/// sines (slow swell, chop, glitter), scaled by `amp`, moving at `speed`.
pub fn ripple(k: f64, t: f64, (amp, speed): (f64, f64)) -> f64 {
    let p = t * speed;
    amp * (0.6 * (k * 0.21 - p).sin()
        + 0.3 * (k * 0.53 - p * 1.7 + 1.0).sin()
        + 0.1 * (k * 1.37 - p * 3.1).sin())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands_split_at_the_cuts() {
        let b = Bands::default();
        assert_eq!(b.band(0.0), Band::Idle);
        assert_eq!(b.band(39.9), Band::Idle);
        assert_eq!(b.band(40.0), Band::Light);
        assert_eq!(b.band(149.0), Band::Medium);
        assert_eq!(b.band(229.0), Band::High);
        assert_eq!(b.band(278.0), Band::Max);
    }

    #[test]
    fn level_keeps_idle_visible_and_tops_out_past_the_last_cut() {
        let b = Bands::default();
        let idle = b.level(33.0);
        assert!(idle > 0.15 && idle < 0.3, "{idle}");
        assert!(b.level(48.0) > idle);
        assert!(b.level(278.0) > 0.9);
        assert_eq!(b.level(1000.0), 1.0);
        assert_eq!(b.level(0.0), 0.0);
    }

    #[test]
    fn the_config_moves_the_cuts_and_a_bad_line_keeps_the_defaults() {
        assert_eq!(
            Bands::parse("# mine\nbands = 30, 60, 120, 200\n"),
            Some(Bands {
                cuts: [30.0, 60.0, 120.0, 200.0]
            })
        );
        assert_eq!(Bands::parse("bands = 30, 20, 120, 200"), None);
        assert_eq!(Bands::parse("bands = 30, 60, 120"), None);
        assert_eq!(Bands::parse("bands = 0, 60, 120, 200"), None);
        assert_eq!(Bands::parse("other = 1"), None);
    }

    #[test]
    fn the_ripple_grows_with_the_band() {
        let peak = |b: Band| {
            (0..400)
                .map(|k| ripple(f64::from(k), 1.3, b.ripple()).abs())
                .fold(0.0, f64::max)
        };
        assert!(peak(Band::Idle) < peak(Band::Medium));
        assert!(peak(Band::Medium) < peak(Band::Max));
        assert!(peak(Band::Max) <= 0.20 + 1e-9);
    }
}
