//! The "halftone dots" look of ascii-magic (`runtime/glyphs.js`, look `dots`)
//! for a terminal: each shaded cell becomes `·`, `•` or `●` by how much ink it
//! carries. On a canvas the site draws real circles whose area is the
//! brightness; a terminal has one glyph per cell, so the dot size takes three
//! steps. Text, numbers and box lines never go through here: they stay
//! readable characters, as in the original look.

/// Light to dark, with the blank first (the original's ramp `" ·•●"`).
pub const DOTS: [char; 4] = [' ', '·', '•', '●'];

/// The dot for an ink level in `0..=1`. Zero (or less, or NaN) is blank; any
/// ink at all gets at least the smallest dot, "like a halftone screen", as
/// the original says.
pub fn dot(v: f64) -> char {
    DOTS[level(v)]
}

/// Index into `DOTS` for an ink level: 0 blank, 1–3 the dots.
pub fn level(v: f64) -> usize {
    if v.is_nan() || v <= 0.0 {
        return 0;
    }
    let n = DOTS.len() - 1;
    1 + ((v.min(1.0) * n as f64) as usize).min(n - 1)
}

/// The dots of a filled column `h` cells tall (fractional), from the bottom
/// up: full cells are `●`, the top cell's dot is the fraction it is filled.
pub fn column(h: f64) -> impl Iterator<Item = char> {
    let h = if h.is_nan() { 0.0 } else { h.max(0.0) };
    let full = h as usize;
    let top = h - full as f64;
    (0..full)
        .map(|_| DOTS[DOTS.len() - 1])
        .chain((top > 0.0).then(|| dot(top)))
}

/// A filled column lit from above, bottom-up: the crest carries the
/// biggest dots and they shrink toward the floor, as light on a printed
/// halftone. A short column is all crest. The top cell's ink is also scaled
/// by how much of it is filled.
pub fn column_lit(h: f64) -> impl Iterator<Item = char> {
    let h = if h.is_nan() { 0.0 } else { h.max(0.0) };
    let n = h.ceil() as usize;
    (0..n).map(move |i| {
        let fill = (h - i as f64).min(1.0);
        let depth = ((h - (i + 1) as f64).max(0.0) / h.max(1.0)).min(1.0);
        dot(fill * (1.0 - 0.75 * depth))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ramp_is_blank_then_three_dots() {
        assert_eq!(dot(0.0), ' ');
        assert_eq!(dot(-1.0), ' ');
        assert_eq!(dot(f64::NAN), ' ');
        assert_eq!(dot(0.001), '·');
        assert_eq!(dot(0.33), '·');
        assert_eq!(dot(0.34), '•');
        assert_eq!(dot(0.67), '●');
        assert_eq!(dot(1.0), '●');
        assert_eq!(dot(7.0), '●');
    }

    #[test]
    fn a_lit_column_fades_toward_the_floor() {
        let c: String = column_lit(12.0).collect();
        assert_eq!(c.chars().count(), 12);
        assert_eq!(
            c.chars().next(),
            Some('·'),
            "the floor is the smallest dot: {c}"
        );
        assert_eq!(c.chars().last(), Some('●'), "the crest the biggest: {c}");
        assert!(c.contains('•'), "{c}");
        assert_eq!(column_lit(1.0).collect::<String>(), "●");
        assert_eq!(column_lit(0.0).collect::<String>(), "");
    }

    #[test]
    fn a_column_is_full_dots_under_a_partial_top() {
        assert_eq!(column(0.0).collect::<String>(), "");
        assert_eq!(column(2.5).collect::<String>(), "●●•");
        assert_eq!(column(3.0).collect::<String>(), "●●●");
        assert_eq!(column(0.1).collect::<String>(), "·");
    }
}
