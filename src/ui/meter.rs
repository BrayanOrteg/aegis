//! A channel's vertical meter, as on a tracker: a column of dots as tall as
//! the value, and a mark at the highest it has been. It stands beside the
//! curve of the same value, on the same scale.

use super::halftone;
use super::kit::Canvas;
use ratatui::style::Style;

/// Its width in cells.
pub const W: i32 = 2;

/// Both from 0 to 1; `None` is not known.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Level {
    pub now: Option<f64>,
    pub peak: Option<f64>,
}

#[derive(Clone, Copy, Debug)]
pub struct Ink {
    pub lit: Style,
    pub off: Style,
    pub mark: Style,
}

/// `h` rows tall, from `(x, y)` at the bottom left.
pub fn draw(c: &mut Canvas, (x, y): (i32, i32), h: i32, level: Level, ink: Ink) {
    let tall = |v: f64| v.clamp(0.0, 1.0) * f64::from(h);
    let across = |c: &mut Canvas, row: i32, ch, st| c.hline(x, x + W - 1, y - row, ch, st);
    for row in 0..h {
        across(c, row, '·', ink.off);
    }
    // a measured zero is still a dot, in the colour of what is measured
    let now = level.now.map_or(0.0, |v| tall(v).max(0.3));
    let mut top = 0;
    for ch in halftone::column(now) {
        across(c, top, ch, ink.lit);
        top += 1;
    }
    let peak = level.peak.map(|v| tall(v).ceil() as i32 - 1);
    if let Some(row) = peak.filter(|&row| row >= top) {
        across(c, row, '━', ink.mark);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;

    fn column(now: Option<f64>, peak: Option<f64>) -> String {
        let area = Rect::new(0, 0, 2, 4);
        let mut buf = Buffer::empty(area);
        let st = Style::default();
        let ink = Ink {
            lit: st,
            off: st,
            mark: st,
        };
        let mut c = Canvas::new(&mut buf, area);
        draw(&mut c, (0, 3), 4, Level { now, peak }, ink);
        (0..4).rev().map(|y| buf[(1, y)].symbol()).collect()
    }

    #[test]
    fn it_fills_from_the_floor_and_marks_the_highest() {
        assert_eq!(column(Some(0.5), Some(1.0)), "●●·━");
        assert_eq!(column(Some(1.0), Some(1.0)), "●●●●", "it is the highest");
        assert_eq!(column(Some(0.0), Some(0.3)), "·━··");
        assert_eq!(column(None, None), "····");
        assert_eq!(column(Some(7.0), Some(9.0)), "●●●●");
    }
}
