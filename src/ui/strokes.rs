//! Two series that share an axis, as a sound wave: a stroke per cell that goes
//! up from the middle by one and down by the other.
//!
//! A terminal gets it in steps of half a cell. The window draws the exact ends,
//! which come in each cell as in `ui::scope`.

use super::kit::Canvas;
use super::scope::{FINE, pack};
use ratatui::style::{Color, Style};

/// What a cell of a stroke may have: its lower half, its upper one, both, or
/// almost nothing.
pub const PARTS: [char; 4] = ['╻', '╹', '┃', '·'];

/// The least of a measured value, in cells.
const LEAST: f64 = 0.1;

/// `values`, one per cell and oldest first, each with how far it goes up and
/// down (0–1), in `h` rows from `(x, y)` at the top left. `fine`: drawn by the
/// window (`scope::in_window`).
pub fn draw(
    c: &mut Canvas,
    (x, y, h): (i32, i32, i32),
    values: &[Option<(f64, f64)>],
    ink: Color,
    fine: bool,
) {
    let middle = f64::from(h) / 2.0;
    let long = |v: f64| (v.clamp(0.0, 1.0) * middle).max(LEAST);
    for (x, v) in (x..).zip(values) {
        let Some((up, down)) = *v else { continue };
        let (top, end) = (middle - long(up), middle + long(down));
        for row in 0..h {
            let (a, b) = (top - f64::from(row), end - f64::from(row));
            if b <= 0.0 || a >= 1.0 {
                continue;
            }
            let has = |at: f64| a <= at && at <= b;
            let part = match (has(0.25), has(0.75)) {
                (false, true) => PARTS[0],
                (true, false) => PARTS[1],
                (true, true) => PARTS[2],
                _ => PARTS[3],
            };
            let mut st = Style::default().fg(ink);
            if fine {
                let ends = pack([Some(a), Some(b)]);
                st = st.underline_color(ends).add_modifier(FINE);
            }
            c.set(x, y + row, part, st);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;

    #[test]
    fn one_goes_up_and_the_other_down() {
        let area = Rect::new(0, 0, 4, 4);
        let mut buf = Buffer::empty(area);
        let values = [Some((1.0, 0.0)), Some((0.0, 0.75)), Some((0.0, 0.0)), None];
        let mut c = Canvas::new(&mut buf, area);
        draw(&mut c, (0, 0, 4), &values, Color::Reset, false);
        let column = |x| (0..4).map(|y| buf[(x, y)].symbol()).collect::<String>();
        assert_eq!(column(0), "┃┃· ");
        assert_eq!(column(1), " ·┃╹");
        assert_eq!(column(2), " ·· ");
        assert_eq!(column(3), "    ");
    }
}
