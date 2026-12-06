//! The beam's motion: sinusoids whose sizes are the measurements.
//!
//! The original piece traces a Lissajous figure whose phase turns forever and
//! whose frequency ratio steps every 7 s. Here the same figure is driven by
//! aegis's numbers: in X-Y the horizontal amplitude is CPU watts and the
//! vertical one GPU watts, and the ratio is the CPU:GPU split rounded to a
//! small fraction; in DUAL each channel is a carrier whose envelope is that
//! channel's watts over the window. The oscillation itself is the display's,
//! the sizes are the data, and the panel prints the numbers.
//!
//! Easing follows reanimate's signals (https://github.com/reanimate/reanimate,
//! `Reanimate.Ease`): `curve_s` is its `curveS 2`, used for every change of
//! shape so the figure never jumps.

use super::view::{MAX_DT, Point, WINDOW_S};

/// reanimate's `curveS steep`, with steep = 2: slow out, slow in.
pub fn curve_s(s: f64) -> f64 {
    let s = s.clamp(0.0, 1.0);
    if s < 0.5 {
        0.5 * (2.0 * s).powi(2)
    } else {
        1.0 - 0.5 * (2.0 - 2.0 * s).powi(2)
    }
}

/// Frequency ratios the X-Y figure may take: `(x, y)` = (CPU, GPU). Small
/// fractions only: past 3 the figure is a knot no one reads.
pub const RATIOS: [(u8, u8); 7] = [(1, 1), (2, 1), (1, 2), (3, 2), (2, 3), (3, 1), (1, 3)];

/// How far `a:b` is from `cpu:gpu`, in log ratio.
fn miss((a, b): (u8, u8), cpu: f64, gpu: f64) -> f64 {
    ((f64::from(a) / f64::from(b)).ln() - (cpu.max(0.5) / gpu.max(0.5)).ln()).abs()
}

/// The CPU:GPU split as the closest small fraction.
pub fn ratio_for(cpu: f64, gpu: f64) -> (u8, u8) {
    RATIOS
        .into_iter()
        .min_by(|x, y| miss(*x, cpu, gpu).total_cmp(&miss(*y, cpu, gpu)))
        .unwrap_or((1, 1))
}

/// One frame of the beam: the clock, the eased watts, the ratio and how much
/// of the figure is showing (1 except while the ratio changes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beam {
    pub t: f64,
    pub cpu: f64,
    pub gpu: f64,
    pub ratio: (u8, u8),
    pub fade: f64,
}

impl Beam {
    /// A still frame at the given watts (tests, and before the first tick).
    pub fn still(cpu: f64, gpu: f64) -> Beam {
        Beam {
            t: 0.0,
            cpu,
            gpu,
            ratio: ratio_for(cpu, gpu),
            fade: 1.0,
        }
    }
}

/// Seconds the watts take to settle on a new sample (time constant).
const EASE_S: f64 = 0.35;
/// A ratio change: the figure shrinks to its center, swaps, and grows back.
const SWAP_S: f64 = 0.8;
/// Hysteresis: the new ratio must fit this much better before it is taken.
const SWAP_GAIN: f64 = 0.08;

/// Eases the beam toward each new sample and stages ratio changes.
#[derive(Clone, Debug, Default)]
pub struct Animator {
    last_t: Option<f64>,
    cpu: f64,
    gpu: f64,
    ratio: Option<(u8, u8)>,
    swap: Option<((u8, u8), f64)>,
}

impl Animator {
    /// The beam at time `t` (seconds, any origin) for the current targets.
    pub fn step(&mut self, t: f64, cpu: f64, gpu: f64) -> Beam {
        match self.last_t {
            None => {
                self.cpu = cpu;
                self.gpu = gpu;
            }
            Some(t0) => {
                let k = 1.0 - (-(t - t0).max(0.0) / EASE_S).exp();
                self.cpu += (cpu - self.cpu) * k;
                self.gpu += (gpu - self.gpu) * k;
            }
        }
        self.last_t = Some(t);
        let ratio = *self.ratio.get_or_insert_with(|| ratio_for(cpu, gpu));
        if self.swap.is_none() {
            let want = ratio_for(self.cpu, self.gpu);
            if want != ratio
                && miss(ratio, self.cpu, self.gpu) - miss(want, self.cpu, self.gpu) > SWAP_GAIN
            {
                self.swap = Some((want, t));
            }
        }
        let mut fade = 1.0;
        if let Some((want, t0)) = self.swap {
            let p = (t - t0) / SWAP_S;
            if p < 0.5 {
                fade = 1.0 - curve_s(2.0 * p);
            } else {
                self.ratio = Some(want);
                fade = curve_s(2.0 * p - 1.0);
                if p >= 1.0 {
                    self.swap = None;
                    fade = 1.0;
                }
            }
        }
        Beam {
            t,
            cpu: self.cpu,
            gpu: self.gpu,
            ratio: self.ratio.unwrap_or(ratio),
            fade,
        }
    }
}

/// `sin(phase + i·step)` for i = 0, 1, 2, …, by rotating a unit vector: one
/// complex multiply per value instead of a `sin` call. Over a few thousand
/// steps the drift stays far below a Braille dot.
#[derive(Clone, Copy, Debug)]
pub struct Osc {
    c: f64,
    s: f64,
    dc: f64,
    ds: f64,
}

impl Osc {
    pub fn new(phase: f64, step: f64) -> Osc {
        Osc {
            c: phase.cos(),
            s: phase.sin(),
            dc: step.cos(),
            ds: step.sin(),
        }
    }
}

impl Iterator for Osc {
    type Item = f64;
    fn next(&mut self) -> Option<f64> {
        let v = self.s;
        (self.c, self.s) = (
            self.c * self.dc - self.s * self.ds,
            self.s * self.dc + self.c * self.ds,
        );
        Some(v)
    }
}

/// The smallest 1-2-2.5-5 step ≥ `need` (and ≥ 1).
pub fn ladder(need: f64) -> f64 {
    step_of(need, &[1.0, 2.0, 2.5, 5.0])
}

/// A finer ladder for X-Y, so the figure fills the tube: 1-1.5-2-2.5-3-4-5-6-8.
pub fn fine_ladder(need: f64) -> f64 {
    step_of(need, &[1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0])
}

fn step_of(need: f64, steps: &[f64]) -> f64 {
    let need = need.max(1.0);
    let mut base = 1.0;
    loop {
        for m in steps {
            if m * base >= need {
                return m * base;
            }
        }
        base *= 10.0;
    }
}

/// Watts of one channel at time `at`, interpolated between two samples that
/// are no more than `MAX_DT` apart; `None` inside a gap (the beam is blanked
/// there, never drawn as zero).
pub fn at_time(series: &[Point], at: f64, f: impl Fn(&Point) -> Option<f64>) -> Option<f64> {
    let i = series.partition_point(|p| (p.t as f64) < at);
    let b = series.get(i)?;
    if (b.t as f64 - at).abs() < 1e-9 {
        return f(b);
    }
    let a = series.get(i.checked_sub(1)?)?;
    if b.t - a.t > MAX_DT {
        return None;
    }
    let k = (at - a.t as f64) / (b.t - a.t) as f64;
    Some(f(a)? + (f(b)? - f(a)?) * k)
}

/// The largest value of a channel in the last `secs` of the window.
pub fn recent_peak(
    series: &[Point],
    now: i64,
    secs: i64,
    f: impl Fn(&Point) -> Option<f64>,
) -> f64 {
    series
        .iter()
        .filter(|p| p.t > now - secs.min(WINDOW_S))
        .filter_map(f)
        .fold(0.0, f64::max)
}
