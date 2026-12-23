//! Tiny drawing toolbox over a [`Buffer`], the Rust twin of `Grid` in
//! `vendor/ascii-magic/lib/kit.js`.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;

/// Box-drawing style: glyphs in kit.js order `tl, tr, bl, br, horizontal, vertical`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Light,
    Heavy,
    Double,
    Round,
}

impl Line {
    /// Corners and edges in kit.js order: tl, tr, bl, br, horizontal, vertical.
    pub fn glyphs(self) -> [char; 6] {
        match self {
            Line::Light => ['┌', '┐', '└', '┘', '─', '│'],
            Line::Heavy => ['┏', '┓', '┗', '┛', '━', '┃'],
            Line::Double => ['╔', '╗', '╚', '╝', '═', '║'],
            Line::Round => ['╭', '╮', '╰', '╯', '─', '│'],
        }
    }
}

/// `text` in `n` cells, with `…` when it is cut.
pub fn fit(text: &str, n: usize) -> String {
    if text.chars().count() <= n {
        return text.to_string();
    }
    let cut: String = text.chars().take(n.saturating_sub(1)).collect();
    cut + "…"
}

/// Clipped drawing surface over a region of a [`Buffer`].
///
/// Coordinates are `i32` relative to the top-left of `area`; anything outside
/// the area (or outside the buffer) is silently ignored, negative values included.
pub struct Canvas<'a> {
    buf: &'a mut Buffer,
    area: Rect,
}

impl<'a> Canvas<'a> {
    /// Wrap `area` of `buf`, clipped to the buffer's own area.
    pub fn new(buf: &'a mut Buffer, area: Rect) -> Self {
        Self {
            area: area.intersection(buf.area),
            buf,
        }
    }

    /// Usable width in cells.
    pub fn width(&self) -> i32 {
        i32::from(self.area.width)
    }

    /// Usable height in cells.
    pub fn height(&self) -> i32 {
        i32::from(self.area.height)
    }

    /// Put one cell at `(x, y)`, ignoring out-of-area coordinates.
    pub fn set(&mut self, x: i32, y: i32, ch: char, style: Style) {
        if x < 0 || y < 0 || x >= self.width() || y >= self.height() {
            return;
        }
        let ax = self.area.x + x as u16;
        let ay = self.area.y + y as u16;
        if let Some(cell) = self.buf.cell_mut((ax, ay)) {
            cell.set_char(ch).set_style(style);
        }
    }

    /// Adds `style` to a cell and keeps its glyph.
    pub fn patch(&mut self, x: i32, y: i32, style: Style) {
        if x < 0 || y < 0 || x >= self.width() || y >= self.height() {
            return;
        }
        let at = (self.area.x + x as u16, self.area.y + y as u16);
        if let Some(cell) = self.buf.cell_mut(at) {
            cell.set_style(style);
        }
    }

    /// Write `s` left to right, one cell per char; clipped char by char, so text
    /// starting at `x < 0` shows its visible tail.
    pub fn text(&mut self, x: i32, y: i32, s: &str, style: Style) {
        for (i, ch) in s.chars().enumerate() {
            self.set(x + i as i32, y, ch, style);
        }
    }

    /// Horizontal run from `x0` to `x1`, inclusive and in either order.
    pub fn hline(&mut self, x0: i32, x1: i32, y: i32, ch: char, style: Style) {
        // clamped first, so a far-off range costs nothing
        for x in x0.min(x1).max(0)..=x0.max(x1).min(self.width() - 1) {
            self.set(x, y, ch, style);
        }
    }

    /// Vertical run from `y0` to `y1`, inclusive and in either order.
    pub fn vline(&mut self, x: i32, y0: i32, y1: i32, ch: char, style: Style) {
        for y in y0.min(y1).max(0)..=y0.max(y1).min(self.height() - 1) {
            self.set(x, y, ch, style);
        }
    }

    /// Box with outer size `w` by `h`; `w < 2` or `h < 2` draws nothing.
    pub fn boxed(&mut self, x: i32, y: i32, w: i32, h: i32, line: Line, style: Style) {
        if w < 2 || h < 2 {
            return;
        }
        let g = line.glyphs();
        self.hline(x + 1, x + w - 2, y, g[4], style);
        self.hline(x + 1, x + w - 2, y + h - 1, g[4], style);
        self.vline(x, y + 1, y + h - 2, g[5], style);
        self.vline(x + w - 1, y + 1, y + h - 2, g[5], style);
        self.set(x, y, g[0], style);
        self.set(x + w - 1, y, g[1], style);
        self.set(x, y + h - 1, g[2], style);
        self.set(x + w - 1, y + h - 1, g[3], style);
    }

    /// Fill a `w` by `h` rectangle with `ch`, clipped.
    pub fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, ch: char, style: Style) {
        for yy in y.max(0)..(y + h).min(self.height()) {
            for xx in x.max(0)..(x + w).min(self.width()) {
                self.set(xx, yy, ch, style);
            }
        }
    }
}
