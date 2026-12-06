//! Grid → ratatui buffer: each cell's character, its key's color, the face
//! color behind it (the original's page background).

use super::grid::{Grid, NONE};
use super::palette::Palette;
use super::tube::key;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

pub fn blit(g: &Grid, p: &Palette, area: Rect, buf: &mut Buffer) {
    let bg = p[usize::from(key::FACE)];
    let ink = p[usize::from(key::DISPLAY)];
    for y in 0..g.h.min(usize::from(area.height)) {
        for x in 0..g.w.min(usize::from(area.width)) {
            let i = x + y * g.w;
            let k = g.co[i];
            let fg = if k == NONE { ink } else { p[usize::from(k)] };
            if let Some(cell) = buf.cell_mut((area.x + x as u16, area.y + y as u16)) {
                cell.set_char(g.ch[i]).set_fg(fg).set_bg(bg);
            }
        }
    }
}
