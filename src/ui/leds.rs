//! Bars as an equaliser's: columns of small lamps, three in each cell; and a
//! field of lamps for what is part of a whole.
//!
//! A terminal gets a bar that is cut at every cell. The window draws the lamps
//! of a cell marked `FINE`, with the colour of the dark ones where a terminal
//! would have the one of an underline.

use super::kit::Canvas;
use super::scope::FINE;
use crate::theme::color::mix;
use ratatui::style::{Color, Modifier, Style};

const LAMP: char = '■';
/// A cell with none of its lamps lit, one, two and three. Not the half blocks:
/// those are the edge of a section.
pub const LIT: [char; 4] = ['▁', '▂', '▅', '▇'];

/// How the columns look beyond their own colours.
#[derive(Clone, Copy, Debug)]
pub struct Look {
    pub ground: Color,
    /// A lamp that is not lit.
    pub off: Color,
    /// Drawn by the window (`scope::in_window`).
    pub fine: bool,
}

/// `values` as columns of lamps, one per cell and `h` tall, from `(x, y)` at
/// the top left: brighter the higher, and most the last one lit.
pub fn columns(
    c: &mut Canvas,
    (x, y, h): (i32, i32, i32),
    values: &[Option<(f64, Color)>],
    look: Look,
) {
    for (x, v) in (x..).zip(values) {
        // a measured zero is still a lamp
        let lit = v.map_or(0, |(v, _)| {
            ((v.clamp(0.0, 1.0) * f64::from(3 * h)).round() as i32).max(1)
        });
        for row in 0..h {
            let n = (lit - 3 * row).clamp(0, 3);
            let ink = v.filter(|_| n > 0).map_or(look.off, |(_, ink)| {
                // by height, the same in every column
                let up = f64::from(row + 1) / f64::from(h);
                mix(look.ground, ink, 0.55 + 0.45 * up)
            });
            let mut st = Style::default().fg(ink);
            if look.fine {
                st = st.underline_color(look.off).add_modifier(FINE);
            }
            if n > 0 && lit <= 3 * (row + 1) && lit > 1 {
                st = st.add_modifier(Modifier::BOLD);
            }
            c.set(x, y + h - 1 - row, LIT[n as usize], st);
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
    fn a_column_lights_three_lamps_per_cell() {
        let (on, off) = (FIXED.get(Role::Ok), FIXED.get(Role::Off));
        let look = Look {
            ground: FIXED.get(Role::Bg),
            off,
            fine: false,
        };
        let values = [Some((0.67, on)), Some((0.0, on)), None];
        let buf = drawn(|c| columns(c, (0, 0, 2), &values, look));
        let at = |x, y| buf[(x, y)].symbol();
        assert_eq!((at(0, 0), at(0, 1)), ("▂", "▇"), "four of six");
        assert!(buf[(0, 0)].modifier.contains(Modifier::BOLD));
        assert_eq!((at(1, 0), at(1, 1)), ("▁", "▂"), "a zero is one");
        assert_eq!((at(2, 1), buf[(2, 1)].fg), ("▁", off), "nothing measured");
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
