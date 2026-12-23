//! Color arithmetic for the role tables: mixing, and Material's *harmonize*.
//!
//! A semantic color (green = on, red = critical) must keep its meaning under
//! any wallpaper, yet should not clash with it. Material You solves that by
//! turning the semantic hue a little toward the theme's source color: half the
//! distance, at most 15°. Here the turn is done in HSL, which keeps the fixed
//! color's saturation and lightness, so the neon stays neon.

use ratatui::style::Color;

/// `a` mixed toward `b` by `k` (0 = a, 1 = b). Non-RGB colors pass through.
pub fn mix(a: Color, b: Color, k: f64) -> Color {
    match (a, b) {
        (Color::Rgb(r1, g1, b1), Color::Rgb(r2, g2, b2)) => {
            let m = |x: u8, y: u8| (f64::from(x) + (f64::from(y) - f64::from(x)) * k).round() as u8;
            Color::Rgb(m(r1, r2), m(g1, g2), m(b1, b2))
        }
        _ => a,
    }
}

/// 24 bits that travel where a colour goes, for the window (`ui::scope`).
pub fn from_bits(n: u32) -> Color {
    let [_, r, g, b] = n.to_be_bytes();
    Color::Rgb(r, g, b)
}

/// How different two colours look at a glance: 0 the same, 1 black and white.
pub fn apart(a: Color, b: Color) -> f64 {
    match (a, b) {
        (Color::Rgb(r1, g1, b1), Color::Rgb(r2, g2, b2)) => {
            let d = |x: u8, y: u8| (f64::from(x) - f64::from(y)).powi(2);
            ((d(r1, r2) + d(g1, g2) + d(b1, b2)) / (3.0 * 255.0 * 255.0)).sqrt()
        }
        _ => 1.0,
    }
}

/// The largest turn `harmonize` makes, in degrees.
const MAX_TURN: f64 = 15.0;

/// `c` with its hue turned toward `toward`'s: half the gap, at most 15°.
/// Grey sources (no hue to turn to) leave `c` as it is.
pub fn harmonize(c: Color, toward: Color) -> Color {
    let (Some((h, s, l)), Some((h2, s2, _))) = (hsl(c), hsl(toward)) else {
        return c;
    };
    if s2 < 0.05 {
        return c;
    }
    let gap = (h2 - h + 540.0) % 360.0 - 180.0; // signed, in (-180, 180]
    let turn = (gap * 0.5).clamp(-MAX_TURN, MAX_TURN);
    from_hsl((h + turn).rem_euclid(360.0), s, l)
}

fn hsl(c: Color) -> Option<(f64, f64, f64)> {
    let Color::Rgb(r, g, b) = c else { return None };
    let (r, g, b) = (
        f64::from(r) / 255.0,
        f64::from(g) / 255.0,
        f64::from(b) / 255.0,
    );
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    let d = max - min;
    if d < 1e-9 {
        return Some((0.0, 0.0, l));
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    Some((h, s, l))
}

fn from_hsl(h: f64, s: f64, l: f64) -> Color {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match h as u32 / 60 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let u = |v: f64| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    Color::Rgb(u(r), u(g), u(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsl_round_trips() {
        for c in [
            Color::Rgb(0x3d, 0xff, 0x8a),
            Color::Rgb(0xff, 0x2e, 0x63),
            Color::Rgb(0x0b, 0x04, 0x10),
            Color::Rgb(0x80, 0x80, 0x80),
        ] {
            let (h, s, l) = hsl(c).unwrap();
            assert_eq!(from_hsl(h, s, l), c);
        }
    }

    #[test]
    fn harmonize_turns_at_most_fifteen_degrees_and_keeps_grey_sources_out() {
        let green = Color::Rgb(0x3d, 0xff, 0x8a);
        let purple = Color::Rgb(0x87, 0x48, 0xf1);
        let (h0, ..) = hsl(green).unwrap();
        let (h1, ..) = hsl(harmonize(green, purple)).unwrap();
        assert!((h1 - h0 - 15.0).abs() < 1.0, "{h0} → {h1}");
        assert_eq!(harmonize(green, Color::Rgb(0x80, 0x80, 0x80)), green);
        assert_eq!(harmonize(green, green), green);
    }
}
