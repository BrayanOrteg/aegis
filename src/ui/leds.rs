//! Bars as an equaliser's: columns of lamps, or thin solid ones for a small
//! place; and a field of lamps for what is part of a whole.

use super::kit::Canvas;
use crate::theme::color::mix;
use ratatui::style::{Color, Style};

const LAMP: char = '■';
/// Eighths of a cell, from the bottom.
const EIGHTHS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// Bars of lamps that fit in `w` cells: two wide, and a gap.
pub fn bars(w: i32) -> i32 {
    (w + 1) / 3
}

/// Thin bars that fit: one wide, and a gap.
pub fn thin_bars(w: i32) -> i32 {
    (w + 1) / 2
}

/// `values` as columns of lamps, `h` tall, from `(x, y)` at the top left. The
/// highest lamp of each shines as much as its part that is reached.
pub fn columns(
    c: &mut Canvas,
    (x, y, h): (i32, i32, i32),
    values: &[Option<(f64, Color)>],
    off: Color,
) {
    for (x, v) in (0..).map(|k| x + 3 * k).zip(values) {
        for row in 0..h {
            let (level, ink) = v.map_or((0.0, off), |(v, ink)| {
                (v.clamp(0.0, 1.0) * f64::from(h), ink)
            });
            // a measured zero is still a glow
            let floor = if row == 0 && v.is_some() { 0.35 } else { 0.0 };
            let part = (level - f64::from(row)).clamp(floor, 1.0);
            let lamp = Style::default().fg(mix(off, ink, part));
            c.hline(x, x + 1, y + h - 1 - row, LAMP, lamp);
        }
    }
}

/// `values` as thin bars, `h` tall, from `(x, y)` at the top left.
pub fn thin(c: &mut Canvas, (x, y, h): (i32, i32, i32), values: &[Option<(f64, Color)>]) {
    for (x, v) in (0..).map(|k| x + 2 * k).zip(values) {
        let Some((v, ink)) = *v else { continue };
        let all = (v.clamp(0.0, 1.0) * f64::from(h) * 8.0).round().max(1.0) as i32;
        for row in 0..h {
            let n = (all - 8 * row).min(8);
            if n > 0 {
                let ch = EIGHTHS[(n - 1) as usize];
                c.set(x, y + h - 1 - row, ch, Style::default().fg(ink));
            }
        }
    }
}

/// `w`×`h` places of which `share` are taken, left to right and down.
pub fn field(
    c: &mut Canvas,
    (x, y, w, h): (i32, i32, i32, i32),
    share: f64,
    (on, off): ((char, Style), (char, Style)),
) {
    let all = w * h;
    let lit = (share.clamp(0.0, 1.0) * f64::from(all)).round() as i32;
    // anything at all is one
    let lit = lit.clamp(i32::from(share > 0.0), all.max(1));
    for i in 0..all {
        let (ch, st) = if i < lit { on } else { off };
        c.set(x + i % w, y + i / w, ch, st);
    }
}

/// A lamp, as `field` takes it.
pub fn lamp(color: Color) -> (char, Style) {
    (LAMP, Style::default().fg(color))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Role;
    use crate::theme::palette::FIXED;
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;

    fn drawn(f: impl FnOnce(&mut Canvas)) -> Buffer {
        let area = Rect::new(0, 0, 6, 2);
        let mut buf = Buffer::empty(area);
        f(&mut Canvas::new(&mut buf, area));
        buf
    }

    #[test]
    fn the_highest_lamp_glows_by_its_part() {
        let (on, off) = (FIXED.get(Role::Ok), FIXED.get(Role::Off));
        let values = [Some((0.75, on)), None];
        let buf = drawn(|c| columns(c, (0, 0, 2), &values, off));
        assert_eq!(buf[(0, 1)].fg, on);
        assert_eq!(buf[(1, 0)].fg, mix(off, on, 0.5));
        assert_eq!(buf[(3, 1)].fg, off, "nothing measured");
        assert_eq!(buf[(2, 1)].symbol(), " ", "a gap between them");
    }

    #[test]
    fn thin_bars_go_by_eighths() {
        let on = FIXED.get(Role::Ok);
        let values = [Some((0.75, on)), Some((0.0, on)), None];
        let buf = drawn(|c| thin(c, (0, 0, 2), &values));
        let at = |x, y| buf[(x, y)].symbol();
        assert_eq!((at(0, 0), at(0, 1)), ("▄", "█"));
        assert_eq!((at(2, 1), at(4, 1)), ("▁", " "));
    }

    #[test]
    fn a_field_fills_by_its_share() {
        let st = Style::default();
        let count = |share| {
            let buf = drawn(|c| field(c, (0, 0, 6, 2), share, (('x', st), ('.', st))));
            buf.content().iter().filter(|c| c.symbol() == "x").count()
        };
        assert_eq!((count(0.0), count(0.001), count(0.5)), (0, 1, 6));
        assert_eq!(count(2.0), 12);
    }
}
