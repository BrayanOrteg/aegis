//! An oscilloscope's trace: a continuous line of braille dots, two of them
//! per cell across, over a faint grid. The ground under the line may be tinted.
//!
//! The window joins the dots of a `TRACE`, a modifier that a terminal does not
//! show on them, and starts the tint at the line instead of at its cell.

use super::dots::BITS;
use super::kit::Canvas;
use ratatui::style::{Color, Modifier, Style};

pub const TRACE: Modifier = Modifier::ITALIC;

/// How a trace looks beyond its own colours.
#[derive(Clone, Copy, Debug)]
pub struct Look {
    pub grid: Color,
    /// The ground under the line, if not the same as over it.
    pub under: Option<Color>,
    /// A level worth a line of its own (a limit), and its colour.
    pub limit: Option<(f64, Color)>,
}

/// `points`, two per cell and oldest first, in `w`×`h` cells from `(x, y)` at
/// the top left. `None` is a gap: the line stops and goes on after it.
pub fn draw(
    c: &mut Canvas,
    (x, y, w, h): (i32, i32, i32, i32),
    points: &[Option<(f64, Color)>],
    look: Look,
) {
    if w <= 0 || h <= 0 {
        return;
    }
    let deep = h * 4 - 1;
    let row = |v: f64| ((1.0 - v.clamp(0.0, 1.0)) * f64::from(deep)).round() as i32;
    let at = |i: i32| {
        usize::try_from(i)
            .ok()
            .and_then(|i| points.get(i).copied()?)
    };
    let grid = Style::default().fg(look.grid);
    let limit = look.limit.map(|(v, color)| (row(v) / 4, color));
    for cx in 0..w {
        for cy in (0..h).filter(|cy| cy % 2 == 0 && cx % 4 == 0) {
            c.set(x + cx, y + cy, '·', grid);
        }
        if let Some((cy, color)) = limit {
            c.set(x + cx, y + cy, '┄', Style::default().fg(color));
        }
        // the line's dots in this column of cells
        let mut line = vec![0u32; h as usize];
        let mut color = None;
        for i in 0..2 {
            let Some((v, ink)) = at(cx * 2 + i) else {
                continue;
            };
            color = Some(ink);
            let to = row(v);
            // up to the one before, so that the line is not broken
            let from = at(cx * 2 + i - 1).map_or(to, |p| row(p.0));
            let from = from + (to - from).signum();
            for d in from.min(to)..=from.max(to) {
                line[(d / 4) as usize] |= BITS[(d % 4) as usize][i as usize];
            }
        }
        let Some(ink) = color else { continue };
        let mut below = false;
        for (cy, bits) in (0..).zip(line) {
            below |= bits > 0;
            if let Some(under) = look.under.filter(|_| below) {
                let st = Style::default().bg(under).add_modifier(TRACE);
                c.set(x + cx, y + cy, ' ', st);
            }
            if let Some(ch) = char::from_u32(0x2800 + bits).filter(|_| bits > 0) {
                let st = Style::default().fg(ink).add_modifier(TRACE);
                c.set(x + cx, y + cy, ch, st);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Role;
    use crate::theme::palette::FIXED;
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;

    fn drawn(points: &[Option<f64>], under: Option<Color>) -> Buffer {
        let area = Rect::new(0, 0, 4, 2);
        let mut buf = Buffer::empty(area);
        let ink = FIXED.get(Role::Ok);
        let look = Look {
            grid: Color::Reset,
            under,
            limit: None,
        };
        let points: Vec<_> = points.iter().map(|p| p.map(|v| (v, ink))).collect();
        draw(
            &mut Canvas::new(&mut buf, area),
            (0, 0, 4, 2),
            &points,
            look,
        );
        buf
    }

    #[test]
    fn the_line_is_not_broken_by_a_jump_and_stops_at_a_gap() {
        let up = [Some(0.0), Some(1.0), Some(1.0), None, None, None, Some(0.0)];
        let buf = drawn(&up, None);
        let row = |y| (0..4).map(|x| buf[(x, y)].symbol()).collect::<String>();
        assert_eq!([row(0), row(1)], ["⢸⠁  ", "⡸  ⡀"]);
    }

    #[test]
    fn the_ground_is_tinted_under_the_line_only() {
        let under = FIXED.get(Role::Off);
        let buf = drawn(&[Some(0.4), Some(0.4)], Some(under));
        assert_eq!(buf[(0, 1)].bg, under);
        assert_eq!(buf[(0, 0)].bg, Color::Reset);
        assert_eq!(buf[(1, 1)].bg, Color::Reset, "nothing measured");
    }
}
