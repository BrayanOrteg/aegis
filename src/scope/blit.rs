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
    let area = area.intersection(buf.area);
    let bw = usize::from(buf.area.width);
    for y in 0..g.h.min(usize::from(area.height)) {
        // one row at a time, straight into the buffer's cells: this runs
        // for every cell of every animation frame
        let row = (usize::from(area.y - buf.area.y) + y) * bw + usize::from(area.x - buf.area.x);
        let n = g.w.min(usize::from(area.width));
        let cells = &mut buf.content[row..row + n];
        for (x, cell) in cells.iter_mut().enumerate() {
            let i = x + y * g.w;
            let k = g.co[i];
            let fg = if k == NONE { ink } else { p[usize::from(k)] };
            cell.set_char(g.ch[i]).set_fg(fg).set_bg(bg);
        }
    }
}
