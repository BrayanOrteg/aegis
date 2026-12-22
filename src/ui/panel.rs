//! Sections told apart by their ground and not by lines: a panel is a patch
//! a little lighter than what is under it, with half a cell of margin. One
//! inside another is lighter again (`Roles::layer`).
//!
//! Its edge is made of half blocks, each with the two colours it needs, so a
//! terminal shows the same as the window (which also rounds the corners).

use super::kit::Canvas;
use ratatui::style::{Color, Style};

/// A panel of ground `inner`, over `outer`, with its edge in the outermost
/// cells of the box. It covers what was there.
pub fn draw(c: &mut Canvas, (x, y, w, h): (i32, i32, i32, i32), inner: Color, outer: Color) {
    if w < 2 || h < 2 {
        return;
    }
    let (right, bottom) = (x + w - 1, y + h - 1);
    let st = Style::default().fg(inner).bg(outer);
    // no `▀`: the window paints that one solid, as a mark
    let turned = Style::default().fg(outer).bg(inner);
    c.fill(x + 1, y + 1, w - 2, h - 2, ' ', Style::default().bg(inner));
    c.hline(x + 1, right - 1, y, '▄', st);
    c.hline(x + 1, right - 1, bottom, '▄', turned);
    if h > 2 {
        c.vline(x, y + 1, bottom - 1, '▐', st);
        c.vline(right, y + 1, bottom - 1, '▌', st);
    }
    c.set(x, y, '▗', st);
    c.set(right, y, '▖', st);
    c.set(x, bottom, '▝', st);
    c.set(right, bottom, '▘', st);
}

/// A panel with a rim of its own colour, as thick on every side as half a
/// cell is tall. Its content has the same room as in one without it.
pub fn rimmed(
    c: &mut Canvas,
    (x, y, w, h): (i32, i32, i32, i32),
    (rim, inner): (Color, Color),
    outer: Color,
) {
    if w < 2 || h < 2 {
        return;
    }
    let (right, bottom) = (x + w - 1, y + h - 1);
    let side = Style::default().bg(rim);
    c.fill(x + 1, y + 1, w - 2, h - 2, ' ', Style::default().bg(inner));
    c.hline(x, right, y, '▄', Style::default().fg(rim).bg(outer));
    c.hline(x, right, bottom, '▄', Style::default().fg(outer).bg(rim));
    if h > 2 {
        c.vline(x, y + 1, bottom - 1, ' ', side);
        c.vline(right, y + 1, bottom - 1, ' ', side);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Role;
    use crate::theme::palette::{FIXED, channels};
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;

    #[test]
    fn text_over_a_panel_keeps_its_ground() {
        let area = Rect::new(0, 0, 8, 4);
        let mut buf = Buffer::empty(area);
        let mut c = Canvas::new(&mut buf, area);
        let (ground, lit) = (FIXED.layer(0), FIXED.layer(1));
        draw(&mut c, (0, 0, 8, 4), lit, ground);
        c.text(2, 1, "hi", Style::default().fg(FIXED.get(Role::Fg)));
        assert_eq!(buf[(2, 1)].bg, lit);
        let top: String = (0..8).map(|x| buf[(x, 0)].symbol()).collect();
        assert_eq!(top, "▗▄▄▄▄▄▄▖");
        // the lower half of its last row is what is under it
        assert_eq!((buf[(3, 3)].fg, buf[(3, 3)].bg), (ground, lit));
    }

    #[test]
    fn each_layer_is_lighter_than_the_one_under_it() {
        let light = |n| {
            let (r, g, b) = channels(FIXED.layer(n));
            u32::from(r) + u32::from(g) + u32::from(b)
        };
        assert_eq!(FIXED.layer(0), FIXED.get(Role::Bg));
        assert!((0..5).all(|n| light(n) < light(n + 1)));
    }
}
