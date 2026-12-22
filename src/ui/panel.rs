//! Sections told apart by their ground and not by lines: a panel is a patch
//! a little lighter than what is under it, with half a cell of margin. One
//! inside another is lighter again (`Roles::layer`).
//!
//! Its edge is made of half blocks, each with the two colours it needs, so a
//! terminal shows nearly the same as the window. The window rounds the corners:
//! it knows an edge by `EDGE`, and a rim by `RIM`, modifiers that a terminal
//! does not show on a block.

use super::kit::Canvas;
use ratatui::style::{Color, Modifier, Style};

pub const EDGE: Modifier = Modifier::ITALIC;
pub const RIM: Modifier = Modifier::BOLD;

/// A panel of ground `inner`, over `outer`, with its edge in the outermost
/// cells of the box. It covers what was there.
pub fn draw(c: &mut Canvas, (x, y, w, h): (i32, i32, i32, i32), inner: Color, outer: Color) {
    let edge = Style::default()
        .fg(inner)
        .bg(outer)
        .add_modifier(EDGE)
        .remove_modifier(RIM);
    outline(c, (x, y, w, h), edge, inner);
}

/// A panel with a rim of its own colour. Its content has the same room as in
/// one without it.
pub fn rimmed(
    c: &mut Canvas,
    at: (i32, i32, i32, i32),
    (rim, inner): (Color, Color),
    outer: Color,
) {
    let edge = Style::default().fg(rim).bg(outer).add_modifier(EDGE | RIM);
    outline(c, at, edge, inner);
}

fn outline(c: &mut Canvas, (x, y, w, h): (i32, i32, i32, i32), edge: Style, inner: Color) {
    if w < 2 || h < 2 {
        return;
    }
    let (right, bottom) = (x + w - 1, y + h - 1);
    // what was there leaves neither its text's colour nor its weight
    let clear = Style::default().bg(inner).remove_modifier(Modifier::all());
    c.fill(x + 1, y + 1, w - 2, h - 2, ' ', clear);
    if w > 2 {
        c.hline(x + 1, right - 1, y, '▄', edge);
        c.hline(x + 1, right - 1, bottom, '▀', edge);
    }
    if h > 2 {
        c.vline(x, y + 1, bottom - 1, '▐', edge);
        c.vline(right, y + 1, bottom - 1, '▌', edge);
    }
    c.set(x, y, '▗', edge);
    c.set(right, y, '▖', edge);
    c.set(x, bottom, '▝', edge);
    c.set(right, bottom, '▘', edge);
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
        assert_eq!((buf[(3, 3)].fg, buf[(3, 3)].bg), (lit, ground));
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
