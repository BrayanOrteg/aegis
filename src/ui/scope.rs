//! An oscilloscope's trace: a line over ground that fades down from it, on a
//! faint grid.
//!
//! A terminal gets it in braille dots, two per cell across. The window draws
//! finer: each cell of the trace, marked `FINE`, carries the exact height of
//! its two points where a terminal would have the colour of an underline, and
//! the window joins them with a smooth line.

use super::dots::BITS;
use super::kit::Canvas;
use crate::theme::color::{from_bits, mix};
use ratatui::style::{Color, Modifier, Style};
use std::sync::atomic::{AtomicBool, Ordering};

/// A cell that the window draws finer than its glyph. A terminal does not show
/// this modifier on the glyphs used here.
pub const FINE: Modifier = Modifier::ITALIC;

/// How many heights there are in a cell, and the one of its top.
const STEPS: f64 = 32.0;
const TOP: i32 = 2048;
/// The room for the line's own width at both ends of the scale, in cells.
const MARGIN: f64 = 0.08;

static WINDOW: AtomicBool = AtomicBool::new(false);

/// From now on what is drawn goes to a window and not to a terminal.
pub fn for_window() {
    WINDOW.store(true, Ordering::Relaxed);
}

pub fn in_window() -> bool {
    WINDOW.load(Ordering::Relaxed)
}

/// Two heights in cells, down from a cell's top, as a colour.
pub(super) fn pack(points: [Option<f64>; 2]) -> Color {
    let [a, b] = points.map(|p| p.map_or(0, |y| ((y * STEPS).round() as i32 + TOP).clamp(1, 4095)));
    from_bits((a << 12 | b) as u32)
}

/// The heights that `pack` put in a colour.
pub fn unpack((r, g, b): (u8, u8, u8)) -> [Option<f32>; 2] {
    let (r, g, b) = (i32::from(r), i32::from(g), i32::from(b));
    [r << 4 | g >> 4, (g & 15) << 8 | b].map(|n| (n > 0).then(|| (n - TOP) as f32 / STEPS as f32))
}

/// How a trace looks beyond its own colours.
#[derive(Clone, Copy, Debug)]
pub struct Look {
    pub grid: Color,
    pub ground: Color,
    /// What the ground fades to under the line, brightest at the top.
    pub fill: Option<Color>,
    /// A level worth a line of its own (a limit), and its colour.
    pub limit: Option<(f64, Color)>,
    /// Drawn by the window (`in_window`).
    pub fine: bool,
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
    // the ground under the line, by row
    let under = |cy: i32| {
        let k = 0.4 * (1.0 - f64::from(cy) / f64::from(h));
        look.fill.map(|ink| mix(look.ground, ink, k))
    };
    let newest = points.len() as i32 - 1;
    for cx in 0..w {
        for cy in [0, h / 2].into_iter().filter(|_| h > 5) {
            c.set(x + cx, y + cy, '┄', grid);
        }
        if let Some((cy, color)) = limit {
            c.set(x + cx, y + cy, '┄', Style::default().fg(color));
        }
        if look.fine {
            let deep = |v: f64| MARGIN + (1.0 - v.clamp(0.0, 1.0)) * (f64::from(h) - 2.0 * MARGIN);
            let pair = [at(cx * 2), at(cx * 2 + 1)];
            let now = cx * 2 + 1 == newest && pair[1].is_some();
            for cy in 0..h {
                // far from the line every height is the same, so that the cell
                // is not painted again when the line moves
                let around = || (-2..=3).filter_map(|i| at(cx * 2 + i)).map(|p| deep(p.0));
                let far = if around().all(|y| y - f64::from(cy) < -1.0) {
                    Some(-1.5)
                } else if around().all(|y| y - f64::from(cy) > 2.0) {
                    Some(2.5)
                } else {
                    None
                };
                let ys = pair.map(|p| p.map(|(v, _)| far.unwrap_or(deep(v) - f64::from(cy))));
                // the line comes from the cell before and goes on into the next
                let touched = (-1..=2).filter_map(|i| at(cx * 2 + i));
                let touched = touched.map(|p| deep(p.0) - f64::from(cy));
                let (low, high) =
                    touched.fold((f64::MAX, f64::MIN), |(l, h), y| (l.min(y), h.max(y)));
                if let Some((_, ink)) = pair[1].or(pair[0]).filter(|_| low < 1.3 && high > -0.3) {
                    c.set(x + cx, y + cy, ' ', Style::default().fg(ink));
                }
                let mut st = Style::default()
                    .underline_color(pack(ys))
                    .add_modifier(FINE);
                st.bg = under(cy);
                if now {
                    st = st.add_modifier(Modifier::BOLD);
                }
                c.patch(x + cx, y + cy, st);
            }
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
            if let Some(under) = under(cy).filter(|_| below && !look.fine) {
                c.set(x + cx, y + cy, ' ', Style::default().bg(under));
            }
            if let Some(ch) = char::from_u32(0x2800 + bits).filter(|_| bits > 0) {
                c.set(x + cx, y + cy, ch, Style::default().fg(ink));
            }
        }
    }
}

/// The height of a smooth line at `x`, 0–1 across the cell that the points 2
/// and 3 are in, at a quarter and three quarters of it. It never goes beyond
/// the points it joins; where one is missing there is no line.
pub fn smooth(p: &[Option<f32>; 6], x: f32) -> Option<f32> {
    let u = 2.0 * x + 1.5;
    let (i, f) = (u.floor() as usize, u.fract());
    match (p[i], p[i + 1]) {
        (Some(a), Some(b)) => {
            // the slope at each point: none at a peak, or beside a gap
            let slope = |i: usize| {
                let before = p[i].zip(i.checked_sub(1).and_then(|k| p[k]));
                let after = p.get(i + 1).copied().flatten().zip(p[i]);
                let (Some(d), Some(e)) = (before.map(|(b, a)| b - a), after.map(|(b, a)| b - a))
                else {
                    return 0.0;
                };
                if d * e <= 0.0 {
                    0.0
                } else {
                    2.0 * d * e / (d + e)
                }
            };
            let (f2, f3) = (f * f, f * f * f);
            Some(
                (2.0 * f3 - 3.0 * f2 + 1.0) * a
                    + (f3 - 2.0 * f2 + f) * slope(i)
                    + (3.0 * f2 - 2.0 * f3) * b
                    + (f3 - f2) * slope(i + 1),
            )
        }
        (Some(a), None) if f < 0.5 => Some(a),
        (None, Some(b)) if f >= 0.5 => Some(b),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Role;
    use crate::theme::palette::FIXED;
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;

    fn drawn(points: &[Option<f64>], fine: bool) -> Buffer {
        let area = Rect::new(0, 0, 4, 2);
        let mut buf = Buffer::empty(area);
        let ink = FIXED.get(Role::Ok);
        let look = Look {
            grid: Color::Reset,
            ground: FIXED.get(Role::Bg),
            fill: Some(ink),
            limit: None,
            fine,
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
        let buf = drawn(&up, false);
        let row = |y| (0..4).map(|x| buf[(x, y)].symbol()).collect::<String>();
        assert_eq!([row(0), row(1)], ["⢸⠁  ", "⡸  ⡀"]);
    }

    #[test]
    fn the_ground_is_lit_under_the_line_only() {
        let buf = drawn(&[Some(0.4), Some(0.4)], false);
        assert_ne!(buf[(0, 1)].bg, Color::Reset);
        assert_eq!(buf[(0, 0)].bg, Color::Reset);
        assert_eq!(buf[(1, 1)].bg, Color::Reset, "nothing measured");
        assert_eq!(buf[(0, 1)].underline_color, Color::Reset, "a terminal");
    }

    #[test]
    fn the_window_gets_the_height_of_each_point() {
        let buf = drawn(&[Some(0.5), None], true);
        let at = |x, y| buf[(x, y)].underline_color;
        let (first, second) = ([Some(1.0), None], [Some(0.0), None]);
        assert_eq!(at(0, 0), pack(first), "at the first cell's bottom");
        assert_eq!(at(0, 1), pack(second), "which is the second's top");
        assert_eq!(at(1, 0), pack([None, None]));
        assert_eq!(unpack((0x81, 0x00, 0)), [Some(0.5), None]);
        assert!(buf[(0, 0)].modifier.contains(FINE));
    }
}
