//! A figure some times larger than the text around it, for the window: each
//! of its cells holds the letter and says which part of it is there. A
//! terminal has one size of letter and gets a bold one.

use super::kit::Canvas;
use super::scope::{self, FINE};
use crate::theme::color::from_bits;
use ratatui::style::{Color, Modifier, Style};

/// Whether a fine cell with this glyph is a part of a large letter.
pub fn is_letter(ch: char) -> bool {
    ch.is_ascii_graphic() || matches!(ch, '°' | '—')
}

/// The size, and how many cells from the letter's first corner.
pub fn unpack((size, dx, dy): (u8, u8, u8)) -> (usize, usize, usize) {
    (size.into(), dx.into(), dy.into())
}

/// Cells across of `s` at `size`.
pub fn width(s: &str, size: i32) -> i32 {
    let size = if scope::in_window() { size } else { 1 };
    s.chars().count() as i32 * size
}

/// `s`, `size` times as large, from `(x, y)`; in a terminal, on the middle one
/// of its rows.
pub fn text(c: &mut Canvas, (x, y): (i32, i32), s: &str, size: i32, ink: Color) {
    let st = Style::default().fg(ink).add_modifier(Modifier::BOLD);
    if !scope::in_window() {
        c.text(x, y + size / 2, s, st);
        return;
    }
    for (i, ch) in (0..).zip(s.chars()).filter(|(_, ch)| is_letter(*ch)) {
        for (dx, dy) in (0..size * size).map(|k| (k % size, k / size)) {
            let part = from_bits((size << 16 | dx << 8 | dy) as u32);
            let st = st.underline_color(part).add_modifier(FINE);
            c.set(x + i * size + dx, y + dy, ch, st);
        }
    }
}
