//! The window's pixels: ratatui's cells, painted by the CPU, only where they
//! changed. No GPU renderer: aegis must not raise the power it measures.
//!
//! The screens draw a box around themselves. In a window that box is the
//! window: its first row becomes the title bar, next to the buttons, and its
//! sides and bottom are not drawn.
//!
//! Pixels are premultiplied `0xAARRGGBB`. The background is translucent, for
//! the blur behind it; text and lines are solid.

use crate::theme::Role;
use crate::theme::palette::{self, channels};
use crate::ui::{panel, scope};
use fontdue::{Font, FontSettings};
use ratatui::backend::{Backend, ClearType, WindowSize};
use ratatui::buffer::Cell;
use ratatui::layout::{Position, Size};
use ratatui::style::{Color, Modifier};
use std::collections::HashMap;
use std::io;

const REGULAR: &[u8] = include_bytes!("../../assets/font/JetBrainsMono-Regular.ttf");
const BOLD: &[u8] = include_bytes!("../../assets/font/JetBrainsMono-Bold.ttf");

/// At 100 % scale, in pixels.
const FONT: f32 = 15.0;
const CELL: (f32, f32) = (9.0, 20.0);
const TITLE: f32 = 38.0;
const BUTTON: f32 = 46.0;
const MINI_PAD: f32 = 10.0;
/// The corners' radius: a section's, as much as the half cell of its edge
/// allows, and the one of a line or a tab with its own ground.
const ROUND: f32 = 10.0;
const ROUND_LINE: f32 = 6.0;
/// A rim's width.
const RIM: f32 = 4.0;

/// The mini window's grid.
pub const MINI: (usize, usize) = (30, 4);
/// The smallest grid every screen accepts.
pub const MIN: (usize, usize) = (60, 21);
pub const DEFAULT: (usize, usize) = (112, 35);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Mini,
    Minimize,
    Maximize,
    Close,
}

impl Button {
    /// Left to right.
    #[cfg(windows)]
    const ALL: &[Button] = &[
        Button::Mini,
        Button::Minimize,
        Button::Maximize,
        Button::Close,
    ];
    /// Closing hides it by the clock, and niri cannot minimize.
    #[cfg(not(windows))]
    const ALL: &[Button] = &[Button::Mini, Button::Maximize, Button::Close];
}

type Rgb = (u8, u8, u8);

fn role(r: Role) -> Rgb {
    channels(palette::FIXED.get(r))
}

#[derive(Clone, Copy, PartialEq)]
struct Ink {
    ch: char,
    fg: Rgb,
    /// `None`: the screen's own ground.
    bg: Option<Rgb>,
    bold: bool,
    /// The edge of a section (`ui::panel`); a rim when bold.
    edge: bool,
    /// Dots that touch, as a line (`ui::scope`).
    trace: bool,
}

const BLANK: Ink = Ink {
    ch: ' ',
    fg: (0, 0, 0),
    bg: None,
    bold: false,
    edge: false,
    trace: false,
};

/// Left, top, right, bottom; the last two are exclusive.
pub type Area = (usize, usize, usize, usize);

struct Raster {
    x: i32,
    y: i32,
    w: usize,
    alpha: Vec<u8>,
}

pub struct Surface {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u32>,
    cols: usize,
    rows: usize,
    cells: Vec<Ink>,
    scale: f32,
    cw: usize,
    ch: usize,
    /// Left and top of the grid (under the title bar, when there is one).
    ox: usize,
    oy: usize,
    mini: bool,
    /// The mouse is over it.
    pub hover: Option<Button>,
    pub maximized: bool,
    back: u32,
    /// Of the ground, 0–1.
    opacity: f32,
    /// The ground as the screens name it: the one of their first corner.
    ground: Option<Color>,
    /// Cells to paint, by index.
    stale: Vec<usize>,
    fonts: [Font; 2],
    cache: HashMap<(char, bool), Raster>,
    dirty: Option<Area>,
}

impl Surface {
    /// `opacity` of the background, 0–1.
    pub fn new(opacity: f32) -> Surface {
        let font = |data| Font::from_bytes(data, FontSettings::default()).expect("bundled font");
        let mut s = Surface {
            w: 0,
            h: 0,
            px: Vec::new(),
            cols: 1,
            rows: 1,
            cells: vec![BLANK],
            scale: 0.0,
            cw: 1,
            ch: 1,
            ox: 0,
            oy: 0,
            mini: false,
            hover: None,
            maximized: false,
            back: premultiplied(role(Role::Bg), opacity),
            opacity,
            ground: None,
            stale: Vec::new(),
            fonts: [font(REGULAR), font(BOLD)],
            cache: HashMap::new(),
            dirty: None,
        };
        s.layout(1, 1, 1.0, false);
        s
    }

    /// For a system without the blur.
    pub fn make_solid(&mut self) {
        self.back = premultiplied(role(Role::Bg), 1.0);
        self.opacity = 1.0;
    }

    /// Pixels that `(cols, rows)` need at `scale`.
    pub fn size_for((cols, rows): (usize, usize), scale: f32, mini: bool) -> (i32, i32) {
        let (cw, ch) = cell(scale);
        if mini {
            let pad = 2 * px(MINI_PAD, scale);
            return ((cols * cw + pad) as i32, (rows * ch + pad) as i32);
        }
        // the first row is the title bar
        let h = px(TITLE, scale) + (rows - 1) * ch;
        ((cols * cw) as i32, h as i32)
    }

    /// A new size: everything is cleared, and the grid is drawn again.
    pub fn layout(&mut self, w: usize, h: usize, scale: f32, mini: bool) {
        if scale != self.scale {
            self.scale = scale;
            self.cache.clear();
        }
        (self.cw, self.ch) = cell(scale);
        self.mini = mini;
        (self.w, self.h) = (w.max(1), h.max(1));
        if mini {
            let pad = px(MINI_PAD, scale);
            (self.cols, self.rows) = MINI;
            (self.ox, self.oy) = (pad, pad);
        } else {
            self.oy = px(TITLE, scale);
            self.cols = (self.w / self.cw).max(1);
            self.rows = 1 + self.h.saturating_sub(self.oy) / self.ch;
            self.ox = (self.w.saturating_sub(self.cols * self.cw)) / 2;
        }
        self.cells = vec![BLANK; self.cols * self.rows];
        self.stale.clear();
        self.px.clear();
        self.px.resize(self.w * self.h, self.back);
        self.hover = None;
        self.paint_title();
        self.touch((0, 0, self.w, self.h));
    }

    /// What changed since the last call.
    pub fn take_dirty(&mut self) -> Option<Area> {
        self.dirty.take()
    }

    fn touch(&mut self, (l, t, r, b): Area) {
        let (r, b) = (r.min(self.w), b.min(self.h));
        if l >= r || t >= b {
            return;
        }
        self.dirty = Some(match self.dirty {
            None => (l, t, r, b),
            Some(d) => (d.0.min(l), d.1.min(t), d.2.max(r), d.3.max(b)),
        });
    }

    pub fn title_height(&self) -> i32 {
        if self.mini { 0 } else { self.oy as i32 }
    }

    pub fn button_at(&self, x: i32, y: i32) -> Option<Button> {
        if y < 0 || y >= self.title_height() {
            return None;
        }
        Button::ALL.iter().copied().find(|&b| {
            let l = self.button_left(b) as i32;
            (l..l + px(BUTTON, self.scale) as i32).contains(&x)
        })
    }

    fn button_left(&self, b: Button) -> usize {
        let at = Button::ALL.iter().position(|&x| x == b).unwrap_or(0);
        let from_right = Button::ALL.len() - at;
        self.w.saturating_sub(from_right * px(BUTTON, self.scale))
    }

    /// The cell under a pixel, as the screens number them.
    pub fn cell_at(&self, x: i32, y: i32) -> Option<(u16, u16)> {
        let col = (x - self.ox as i32).div_euclid(self.cw as i32);
        let row = (y - self.oy as i32).div_euclid(self.ch as i32) + i32::from(!self.mini);
        let inside = y >= self.oy as i32
            && (0..self.cols as i32).contains(&col)
            && (0..self.rows as i32).contains(&row);
        inside.then_some((col as u16, row as u16))
    }

    /// Changes a cell; `settle` paints it.
    fn put(&mut self, x: usize, y: usize, ink: Ink) {
        let i = y * self.cols + x;
        if x >= self.cols || y >= self.rows || self.cells[i] == ink {
            return;
        }
        let old = std::mem::replace(&mut self.cells[i], ink);
        self.stale.push(i);
        // the corners of the cells around may start or end here
        let ground = |i: Ink| (i.bg, i.edge.then_some((i.ch, i.fg, i.bold)));
        if ground(old) != ground(ink) {
            for (nx, ny) in (0..9).map(|k| (x + k % 3, y + k / 3)) {
                if (1..=self.cols).contains(&nx) && (1..=self.rows).contains(&ny) {
                    let i = (ny - 1) * self.cols + nx - 1;
                    if self.cells[i].edge || self.cells[i].bg.is_some() {
                        self.stale.push(i);
                    }
                }
            }
        }
    }

    /// Paints what `put` changed, once all of it is known.
    fn settle(&mut self) {
        let mut stale = std::mem::take(&mut self.stale);
        stale.sort_unstable();
        stale.dedup();
        for i in stale.drain(..) {
            let (x, y) = (i % self.cols, i / self.cols);
            if y > 0 || self.mini {
                self.paint_cell(x, y);
            }
        }
        self.stale = stale; // its room, for the next frame
    }

    /// The cell `dx`, `dy` cells from `(x, y)`, when there is one.
    fn near(&self, x: usize, y: usize, dx: isize, dy: isize) -> Option<Ink> {
        let (x, y) = (x.checked_add_signed(dx)?, y.checked_add_signed(dy)?);
        (x < self.cols && y < self.rows).then(|| self.cells[y * self.cols + x])
    }

    fn paint_cell(&mut self, x: usize, y: usize) {
        let ink = self.cells[y * self.cols + x];
        let row = if self.mini { y } else { y - 1 };
        let (mut l, t) = (self.ox + x * self.cw, self.oy + row * self.ch);
        let (mut r, b) = (l + self.cw, t + self.ch);
        let (left, right) = (x == 0, x + 1 == self.cols);
        let edge = !self.mini && (left || right);
        if edge {
            // the few pixels that no whole cell fits in
            l = if left { 0 } else { l };
            r = if right { self.w } else { r };
        }
        let ground = self.ground(ink.bg);
        self.fill((l, t, r, b), ground);
        self.touch((l, t, r, b));
        if ink.edge {
            self.section((l, t, r, b), (x, y), ink);
            return;
        }
        if ink.trace && ink.bg.is_some() && ink.ch != ' ' {
            self.over_trace((l, t, r, b), (x, y));
        } else if ink.bg.is_some() && !ink.trace {
            self.round_line((l, t, r, b), (x, y), ink.bg);
        }
        let is_box = ('\u{2500}'..='\u{257f}').contains(&ink.ch);
        if !self.mini && is_box && y + 1 == self.rows {
            return; // the window's bottom edge
        }
        if edge && is_box {
            if matches!(ink.ch, '├' | '┤') {
                self.lines((l, t, r, b), [1, 1, 0, 0], ink.fg);
            }
            return; // the window's sides
        }
        self.glyph((l, t, r, b), ink);
    }

    /// A section's ground: it lets through half of what the window does, so
    /// that it stands out over any wallpaper.
    fn wash(&self, c: Rgb) -> u32 {
        premultiplied(c, (1.0 + self.opacity) / 2.0)
    }

    fn ground(&self, bg: Option<Rgb>) -> u32 {
        bg.map_or(self.back, |c| self.wash(c))
    }

    /// A section's edge: the part of its rounded box that is in this cell.
    /// The box goes through the middle of the cells of its edge.
    fn section(&mut self, (l, t, r, b): Area, (x, y): (usize, usize), ink: Ink) {
        let (w, h) = ((r - l) as f32, (b - t) as f32);
        // the middle of this cell, or of the one before or after
        let mid = |from: usize, len: usize, step: f32| (from + len / 2) as f32 + step;
        let corner = |dx, dy, set: &str| {
            let n = self.near(x, y, dx, dy);
            n.is_some_and(|n| n.edge && set.contains(n.ch))
        };
        let far = f32::MAX;
        let (row, col) = (matches!(ink.ch, '▄' | '▀'), matches!(ink.ch, '▐' | '▌'));
        let left = match ink.ch {
            '▐' | '▗' | '▝' => mid(l, r - l, 0.0),
            _ if row && corner(-1, 0, "▗▝") => mid(l, r - l, -w),
            _ => -far,
        };
        let right = match ink.ch {
            '▌' | '▖' | '▘' => mid(l, r - l, 0.0),
            _ if row && corner(1, 0, "▖▘") => mid(l, r - l, w),
            _ => far,
        };
        let top = match ink.ch {
            '▄' | '▗' | '▖' => mid(t, b - t, 0.0),
            _ if col && corner(0, -1, "▗▖") => mid(t, b - t, -h),
            _ => -far,
        };
        let bottom = match ink.ch {
            '▀' | '▝' | '▘' => mid(t, b - t, 0.0),
            _ if col && corner(0, 1, "▝▘") => mid(t, b - t, h),
            _ => far,
        };
        // inside a rim is the ground of the next cell inwards
        let inner = ink.bold.then(|| {
            let step = |low: bool, high: bool| isize::from(low) - isize::from(high);
            let dx = step("▐▗▝".contains(ink.ch), "▌▖▘".contains(ink.ch));
            let dy = step("▄▗▖".contains(ink.ch), "▀▝▘".contains(ink.ch));
            let n = self.near(x, y, dx, dy);
            self.ground(n.and_then(|n| {
                if n.edge && n.bold {
                    Some(ink.fg) // the other side of a box without an inside
                } else {
                    n.bg
                }
            }))
        });
        let (rad, rim) = (ROUND * self.scale, RIM * self.scale);
        let color = self.wash(ink.fg);
        for py in t..b.min(self.h) {
            for px in l..r.min(self.w) {
                let (cx, cy) = (px as f32 + 0.5, py as f32 + 0.5);
                let deep = depth(
                    (cx - left).min(right - cx),
                    (cy - top).min(bottom - cy),
                    rad,
                );
                let p = &mut self.px[py * self.w + px];
                *p = between(*p, color, (deep + 0.5).clamp(0.0, 1.0));
                if let Some(inner) = inner {
                    *p = between(*p, inner, (deep - rim + 0.5).clamp(0.0, 1.0));
                }
            }
        }
    }

    /// The ground of the section that the cell is in: the colour of the edge
    /// over it.
    fn section_ground(&self, x: usize, y: usize) -> Option<Rgb> {
        let mut over = (0..y).rev().map(|y| self.cells[y * self.cols + x]);
        over.find(|n| n.edge).map(|n| n.fg)
    }

    /// The corners of a line, or of a tab, that has a ground of its own.
    fn round_line(&mut self, (l, t, r, b): Area, (x, y): (usize, usize), bg: Option<Rgb>) {
        // the ground of the cell on that side, where it meets this one
        let side = |dx: isize, dy: isize| {
            let n = self.near(x, y, dx, dy).filter(|n| !(n.edge && n.bold))?;
            let facing = match (dx, dy) {
                (-1, _) => '▐',
                (1, _) => '▌',
                (_, -1) => '▄',
                _ => '▀',
            };
            let ground = if n.trace {
                self.section_ground(x, y) // it begins at the line, not here
            } else if n.edge && n.ch == facing {
                Some(n.fg)
            } else {
                n.bg
            };
            (ground != bg).then_some(ground)
        };
        let (left, right, up, down) = (side(-1, 0), side(1, 0), side(0, -1), side(0, 1));
        if (left.or(right)).is_none() || (up.or(down)).is_none() {
            return;
        }
        let rad = ROUND_LINE * self.scale;
        let n = rad.ceil() as usize;
        for (across, along, xs, ys) in [
            (left, up, l..l + n, t..t + n),
            (right, up, r - n..r, t..t + n),
            (left, down, l..l + n, b - n..b),
            (right, down, r - n..r, b - n..b),
        ] {
            let (Some(out), Some(_)) = (across, along) else {
                continue;
            };
            let out = self.ground(out);
            for (py, px) in ys.flat_map(|y| xs.clone().map(move |x| (y, x))) {
                if px >= self.w || py >= self.h {
                    continue;
                }
                let (cx, cy) = (px as f32 + 0.5, py as f32 + 0.5);
                let dx = (cx - l as f32).min(r as f32 - cx);
                let dy = (cy - t as f32).min(b as f32 - cy);
                let a = (depth(dx, dy, rad) + 0.5).clamp(0.0, 1.0);
                let p = &mut self.px[py * self.w + px];
                *p = between(out, *p, a);
            }
        }
    }

    fn glyph(&mut self, at: Area, ink: Ink) {
        let (l, t, r, b) = at;
        let (w, h) = ((r - l) as f32, (b - t) as f32);
        let (cx, cy) = (l as f32 + w / 2.0, t as f32 + h / 2.0);
        match ink.ch {
            ' ' => {}
            '●' => self.disc(at, (cx, cy), w * 0.43, ink.fg),
            '•' => self.disc(at, (cx, cy), w * 0.27, ink.fg),
            '·' => self.disc(at, (cx, cy), w * 0.14, ink.fg),
            '▀' => {
                let c = premultiplied(ink.fg, 1.0);
                self.fill((l, t, r, t + (b - t) / 2), c);
            }
            // solid to the cell's sides, so that two in a row touch
            '▁'..='█' => {
                let n = ink.ch as usize - '▁' as usize + 1;
                let c = premultiplied(ink.fg, 1.0);
                self.fill((l, b - (b - t) * n / 8, r, b), c);
            }
            '■' => {
                let (p, q) = (w * 0.10, h * 0.24);
                self.shape(at, ink.fg, |x, y| {
                    let (dx, dy) = ((x - cx).abs(), (y - cy).abs());
                    (w / 2.0 - p - dx).min(h / 2.0 - q - dy)
                });
            }
            '╲' => {
                let half = self.thin() as f32 / 2.0;
                let (p, q) = ((l as f32, t as f32), (r as f32, b as f32));
                self.shape(at, ink.fg, |x, y| half - segment((x, y), p, q));
            }
            '┄' => {
                let t1 = self.thin();
                let (y, c) = (t + (b - t - t1) / 2, premultiplied(ink.fg, 1.0));
                for k in 0..3 {
                    let x = l + k * (r - l) / 3;
                    self.fill((x, y, x + ((r - l) / 6).max(1), y + t1), c);
                }
            }
            '⠀'..='⣿' => self.braille(at, ink),
            '╭' => self.corner(at, 1.0, 1.0, ink.fg),
            '╮' => self.corner(at, -1.0, 1.0, ink.fg),
            '╰' => self.corner(at, 1.0, -1.0, ink.fg),
            '╯' => self.corner(at, -1.0, -1.0, ink.fg),
            ch => match arms(ch) {
                Some(a) => self.lines(at, a, ink.fg),
                None => self.letter(l, t, ink),
            },
        }
    }

    /// The ground over a trace, in a cell that has the one under it: down to
    /// the highest dot of each of its two columns.
    fn over_trace(&mut self, (l, t, r, b): Area, (x, y): (usize, usize)) {
        // the bits of each column, from the top
        const COLUMNS: [[u32; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];
        let dots = |ink: Ink, column: &[u32; 4]| {
            let bits = (ink.ch as u32).saturating_sub(0x2800);
            column.iter().position(|bit| bits & bit != 0)
        };
        let up = |k: usize| y.checked_sub(k).map(|y| self.cells[y * self.cols + x]);
        let ground = self.ground(self.section_ground(x, y));
        let from = COLUMNS.map(|column| {
            let mut over = (1..).map_while(up).take_while(|n| n.trace);
            match dots(self.cells[y * self.cols + x], &column) {
                Some(k) => t + (b - t) * (2 * k + 1) / 8,
                // the line passes over this cell, or under it
                None if over.any(|n| dots(n, &column).is_some()) => t,
                None => b,
            }
        });
        let mid = l + (r - l) / 2;
        self.fill((l, t, mid, from[0]), ground);
        self.fill((mid, t, r, from[1]), ground);
    }

    /// The cat. Two by four dots, evenly spaced across cells; the bits go down
    /// each column, and the bottom row came later.
    fn braille(&mut self, at: Area, ink: Ink) {
        let (bits, fg) = (ink.ch as u32 - 0x2800, ink.fg);
        let size = if ink.trace { 0.72 } else { 0.36 };
        let (l, t, r, b) = at;
        let (dx, dy) = ((r - l) as f32 / 2.0, (b - t) as f32 / 4.0);
        for (i, bit) in [0, 3, 1, 4, 2, 5, 6, 7].into_iter().enumerate() {
            if bits & (1 << bit) != 0 {
                let x = l as f32 + dx * ((i % 2) as f32 + 0.5);
                let y = t as f32 + dy * ((i / 2) as f32 + 0.5);
                self.disc(at, (x, y), dx.min(dy) * size, fg);
            }
        }
    }

    /// A thin line's width.
    fn thin(&self) -> usize {
        (self.scale.round() as usize).max(1)
    }

    /// Box lines from the centre: left, right, up, down; 1 thin, 2 heavy.
    fn lines(&mut self, (l, t, r, b): Area, arms: [u8; 4], fg: Rgb) {
        let thin = self.thin();
        let thick = |a: u8| if a == 2 { thin * 2 } else { thin };
        let widest = thick(arms.into_iter().max().unwrap_or(1));
        let c = premultiplied(fg, 1.0);
        // the edges of a centred line of width `n`
        let mid = |from: usize, to: usize, n: usize| from + (to - from - thin) / 2 + thin - n;
        let (x0, y0) = (mid(l, r, widest), mid(t, b, widest));
        let (x1, y1) = (x0 + widest, y0 + widest);
        for (i, a) in arms.into_iter().enumerate().filter(|(_, a)| *a > 0) {
            let n = thick(a);
            let (x, y) = (mid(l, r, n), mid(t, b, n));
            let area = match i {
                0 => (l, y, x1, y + n),
                1 => (x0, y, r, y + n),
                2 => (x, t, x + n, y1),
                _ => (x, y0, x + n, b),
            };
            self.fill(area, c);
        }
    }

    /// A rounded corner whose lines leave towards `(dx, dy)`.
    fn corner(&mut self, at: Area, dx: f32, dy: f32, fg: Rgb) {
        let (l, t, r, b) = at;
        let thin = self.thin();
        let half = thin as f32 / 2.0;
        // the same centre line as `lines`
        let x0 = (l + (r - l - thin) / 2) as f32 + half;
        let y0 = (t + (b - t - thin) / 2) as f32 + half;
        let rad = (r - l) as f32 / 2.0;
        let (ax, ay) = (x0 + dx * rad, y0 + dy * rad);
        self.shape(at, fg, |x, y| {
            let (past_x, past_y) = ((x - ax) * dx >= 0.0, (y - ay) * dy >= 0.0);
            let d = match (past_x, past_y) {
                (true, true) => f32::MAX,
                (true, false) => (y - y0).abs(),
                (false, true) => (x - x0).abs(),
                (false, false) => ((x - ax).hypot(y - ay) - rad).abs(),
            };
            half - d
        });
    }

    fn disc(&mut self, at: Area, (cx, cy): (f32, f32), rad: f32, fg: Rgb) {
        self.shape(at, fg, |x, y| rad - (x - cx).hypot(y - cy));
    }

    /// Fills where `inside` (the distance to the edge, in pixels) is positive,
    /// with smooth edges.
    fn shape(&mut self, (l, t, r, b): Area, fg: Rgb, inside: impl Fn(f32, f32) -> f32) {
        for y in t..b.min(self.h) {
            for x in l..r.min(self.w) {
                let a = (inside(x as f32 + 0.5, y as f32 + 0.5) + 0.5).clamp(0.0, 1.0);
                if a > 0.0 {
                    let p = &mut self.px[y * self.w + x];
                    *p = over(*p, fg, a);
                }
            }
        }
    }

    fn letter(&mut self, l: usize, t: usize, ink: Ink) {
        let font = &self.fonts[usize::from(ink.bold)];
        let ch = ink.ch;
        let (size, cw, ch_px) = (FONT * self.scale, self.cw as f32, self.ch as f32);
        let g = self.cache.entry((ch, ink.bold)).or_insert_with(|| {
            let (m, alpha) = font.rasterize(ch, size);
            let line = font.horizontal_line_metrics(size).expect("line metrics");
            let base = ((ch_px - (line.ascent - line.descent)) / 2.0 + line.ascent).round();
            let left = ((cw - m.advance_width) / 2.0).round() as i32;
            Raster {
                x: left + m.xmin,
                y: base as i32 - m.ymin - m.height as i32,
                w: m.width.max(1),
                alpha,
            }
        });
        for (i, &a) in g.alpha.iter().enumerate().filter(|(_, a)| **a > 0) {
            let x = l as i32 + g.x + (i % g.w) as i32;
            let y = t as i32 + g.y + (i / g.w) as i32;
            if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
                // light text on dark looks thin without this
                let a = (f32::from(a) / 255.0).powf(0.8);
                let p = &mut self.px[y as usize * self.w + x as usize];
                *p = over(*p, ink.fg, a);
            }
        }
    }

    fn fill(&mut self, (l, t, r, b): Area, c: u32) {
        let (r, b) = (r.min(self.w), b.min(self.h));
        for y in t..b {
            if l < r {
                self.px[y * self.w + l..y * self.w + r].fill(c);
            }
        }
    }

    /// The title bar: the screen's first row without its line, and the
    /// buttons. The text on the right (the clock) moves over to make room.
    pub fn paint_title(&mut self) {
        if self.mini {
            return;
        }
        let bar = (0, 0, self.w, self.oy);
        self.fill(bar, self.back);
        self.touch(bar);
        let top = self.oy.saturating_sub(self.ch) / 2;
        let end = self.button_left(Button::Mini).saturating_sub(self.cw);
        let row: Vec<Ink> = self.cells[..self.cols].to_vec();
        let (left, right) = title_parts(&row);
        let x0 = px(14.0, self.scale);
        self.logo(x0, self.oy / 2);
        let x0 = x0 + px(24.0, self.scale);
        let left_end = x0 + left.len() * self.cw;
        for (i, &ink) in left.iter().enumerate() {
            let x = x0 + i * self.cw;
            if x + self.cw <= end {
                self.glyph((x, top, x + self.cw, top + self.ch), ink);
            }
        }
        let width = right.len() * self.cw;
        if left_end + 2 * self.cw + width <= end {
            for (i, &ink) in right.iter().enumerate() {
                let x = end - width + i * self.cw;
                self.glyph((x, top, x + self.cw, top + self.ch), ink);
            }
        }
        for &b in Button::ALL {
            self.paint_button(b);
        }
    }

    /// Three dots of a rising wave, as in the icon.
    fn logo(&mut self, x: usize, cy: usize) {
        let s = self.scale;
        let dots = [
            (2.0, 4.0, Role::Info),
            (7.5, 0.0, Role::Accent),
            (13.0, -4.0, Role::Critical),
        ];
        for (dx, dy, r) in dots {
            let c = (x as f32 + dx * s, cy as f32 + dy * s);
            let at = (x, 0, x + px(17.0, s), self.oy);
            self.disc(at, c, 2.4 * s, role(r));
        }
    }

    fn paint_button(&mut self, b: Button) {
        let (l, bw, s) = (self.button_left(b), px(BUTTON, self.scale), self.scale);
        let at = (l, 0, l + bw, self.oy);
        let hover = self.hover == Some(b);
        if hover {
            let (c, a) = match b {
                Button::Close => (role(Role::Critical), 0.85),
                _ => (role(Role::Accent), 0.25),
            };
            self.shape(at, c, |_, _| a - 0.5);
        }
        let fg = role(if hover { Role::Fg } else { Role::Dim });
        let half = 5.0 * s;
        let (cx, cy) = ((l + bw / 2) as f32, (self.oy / 2) as f32);
        let line = self.thin() as f32 / 2.0;
        // distance to a rectangle's outline
        let frame = move |x: f32, y: f32, l: f32, t: f32, r: f32, b: f32| {
            let (dx, dy) = ((l - x).max(x - r), (t - y).max(y - b));
            let d = if dx > 0.0 && dy > 0.0 {
                dx.hypot(dy)
            } else {
                dx.max(dy).abs()
            };
            line - d
        };
        // centre of a pixel, so one-pixel lines stay sharp
        let snap = |v: f32| v.floor() + 0.5;
        let (x0, y0, x1, y1) = (
            snap(cx - half),
            snap(cy - half),
            snap(cx + half),
            snap(cy + half),
        );
        match b {
            Button::Close => self.shape(at, fg, |x, y| {
                let d = segment((x, y), (x0, y0), (x1, y1));
                line + 0.1 - d.min(segment((x, y), (x0, y1), (x1, y0)))
            }),
            Button::Minimize => {
                let y2 = snap(cy);
                self.shape(at, fg, |x, y| line - segment((x, y), (x0, y2), (x1, y2)));
            }
            Button::Maximize if self.maximized => {
                let d = (2.0 * s).round();
                self.shape(at, fg, |x, y| {
                    let front = frame(x, y, x0, y0 + d, x1 - d, y1);
                    let covered = x > x0 - line && x < x1 - d + line && y > y0 + d - line;
                    let back = frame(x, y, x0 + d, y0, x1, y1 - d);
                    if covered { front } else { back }
                });
            }
            Button::Maximize => self.shape(at, fg, |x, y| frame(x, y, x0, y0, x1, y1)),
            // a screen with a small window in its corner
            Button::Mini => {
                let (w, h) = ((5.0 * s).round(), (3.0 * s).round());
                self.shape(at, fg, |x, y| {
                    let small = x > x1 - w && y > y1 - h && x < x1 && y < y1;
                    if small {
                        1.0
                    } else {
                        frame(x, y, x0 - s, y0 + s, x1 + s, y1 + s)
                    }
                });
            }
        }
    }
}

fn px(v: f32, scale: f32) -> usize {
    (v * scale).round() as usize
}

fn cell(scale: f32) -> (usize, usize) {
    (px(CELL.0, scale).max(1), px(CELL.1, scale).max(1))
}

fn premultiplied((r, g, b): Rgb, a: f32) -> u32 {
    let m = |c: u8| (f32::from(c) * a).round() as u32;
    ((a * 255.0).round() as u32) << 24 | m(r) << 16 | m(g) << 8 | m(b)
}

/// How deep in a box with corners of radius `rad` a point is, `dx` and `dy`
/// from its nearest sides; negative outside.
fn depth(dx: f32, dy: f32, rad: f32) -> f32 {
    if dx < rad && dy < rad {
        rad - (rad - dx).hypot(rad - dy)
    } else {
        dx.min(dy)
    }
}

/// From the pixel `a` to `b`, both premultiplied.
fn between(a: u32, b: u32, k: f32) -> u32 {
    let k = (k * 256.0) as u32;
    let mix = |s: u32| ((((a >> s) & 0xff) * (256 - k) + ((b >> s) & 0xff) * k) >> 8) << s;
    mix(24) | mix(16) | mix(8) | mix(0)
}

/// `fg` with coverage `a` over the pixel `under`.
fn over(under: u32, fg: Rgb, a: f32) -> u32 {
    let a = (a * 256.0) as u32;
    let mix = |shift: u32, c: u32| ((((under >> shift) & 0xff) * (256 - a) + c * a) >> 8) << shift;
    mix(24, 255) | mix(16, fg.0.into()) | mix(8, fg.1.into()) | mix(0, fg.2.into())
}

/// Distance from a point to a segment.
fn segment((x, y): (f32, f32), (ax, ay): (f32, f32), (bx, by): (f32, f32)) -> f32 {
    let (dx, dy) = (bx - ax, by - ay);
    let t = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    (x - ax - t * dx).hypot(y - ay - t * dy)
}

/// Where a box character's lines go: left, right, up, down.
fn arms(ch: char) -> Option<[u8; 4]> {
    Some(match ch {
        '─' | '═' => [1, 1, 0, 0],
        '│' | '║' => [0, 0, 1, 1],
        '┌' | '╔' => [0, 1, 0, 1],
        '┐' | '╗' => [1, 0, 0, 1],
        '└' | '╚' => [0, 1, 1, 0],
        '┘' | '╝' => [1, 0, 1, 0],
        '├' => [0, 1, 1, 1],
        '┤' => [1, 0, 1, 1],
        '┬' => [1, 1, 0, 1],
        '┴' => [1, 1, 1, 0],
        '┼' => [1, 1, 1, 1],
        '━' => [2, 2, 0, 0],
        '┃' => [0, 0, 2, 2],
        '┏' => [0, 2, 0, 2],
        '┓' => [2, 0, 0, 2],
        '┗' => [0, 2, 2, 0],
        '┛' => [2, 0, 2, 0],
        _ => return None,
    })
}

/// `╭─ aegis · gráfica ───── dom 6 dic · 19:56 ─╮` → its two texts.
fn title_parts(row: &[Ink]) -> (&[Ink], &[Ink]) {
    let line = |i: &Ink| matches!(i.ch, '─' | '╭' | '╮');
    let mut texts = row.split(line).filter_map(|run| {
        let a = run.iter().position(|i| i.ch != ' ')?;
        let b = run.iter().rposition(|i| i.ch != ' ')?;
        Some(&run[a..=b])
    });
    let left = texts.next().unwrap_or_default();
    (left, texts.next_back().unwrap_or_default())
}

/// ratatui's side of the surface. `flush` hands over what changed.
pub struct Cells<F: FnMut(&mut Surface)> {
    pub surface: &'static std::sync::Mutex<Surface>,
    pub flush: F,
}

impl<F: FnMut(&mut Surface)> Cells<F> {
    fn lock(&self) -> std::sync::MutexGuard<'static, Surface> {
        self.surface.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl<F: FnMut(&mut Surface)> Backend for Cells<F> {
    type Error = io::Error;

    fn draw<'a, I>(&mut self, content: I) -> io::Result<()>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        let mut s = self.lock();
        let mut title = false;
        for (x, y, c) in content {
            title |= y == 0;
            if (x, y) == (0, 0) {
                s.ground = Some(c.bg);
            }
            let ground = c.bg == Color::Reset || s.ground.is_none_or(|g| g == c.bg);
            let ink = Ink {
                ch: c.symbol().chars().next().unwrap_or(' '),
                fg: channels(c.fg),
                bg: (!ground).then(|| channels(c.bg)),
                bold: c.modifier.contains(Modifier::BOLD),
                edge: c.modifier.contains(panel::EDGE) && "▄▀▐▌▗▖▝▘".contains(c.symbol()),
                trace: c.modifier.contains(scope::TRACE),
            };
            s.put(x.into(), y.into(), ink);
        }
        s.settle();
        if title {
            s.paint_title();
        }
        Ok(())
    }

    fn hide_cursor(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn show_cursor(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn get_cursor_position(&mut self) -> io::Result<Position> {
        Ok(Position::ORIGIN)
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, _: P) -> io::Result<()> {
        Ok(())
    }

    /// ratatui clears before it draws everything again.
    fn clear(&mut self) -> io::Result<()> {
        let mut s = self.lock();
        let (w, h, scale, mini, hover) = (s.w, s.h, s.scale, s.mini, s.hover);
        s.layout(w, h, scale, mini);
        s.hover = hover;
        Ok(())
    }

    fn clear_region(&mut self, _: ClearType) -> io::Result<()> {
        self.clear()
    }

    fn size(&self) -> io::Result<Size> {
        let s = self.lock();
        Ok(Size::new(s.cols as u16, s.rows as u16))
    }

    fn window_size(&mut self) -> io::Result<WindowSize> {
        let s = self.lock();
        Ok(WindowSize {
            columns_rows: Size::new(s.cols as u16, s.rows as u16),
            pixels: Size::new(s.w as u16, s.h as u16),
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut s = self.lock();
        (self.flush)(&mut s);
        Ok(())
    }
}

/// Digits for the icon by the clock, drawn as a seven-segment display: no
/// font is readable that small. Straight (not premultiplied) `0xAARRGGBB`.
pub fn tray_icon(text: &str, color: Color, size: usize) -> Vec<u32> {
    // top, top-left, top-right, middle, bottom-left, bottom-right, bottom
    const SEGMENTS: [u8; 10] = [
        0b1110111, 0b0010010, 0b1011101, 0b1011011, 0b0111010, 0b1101011, 0b1101111, 0b1010010,
        0b1111111, 0b1111011,
    ];
    let (r, g, b) = channels(color);
    let ink = 0xff00_0000 | u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b);
    let mut px = vec![0; size * size];
    let n = text.chars().count().max(1);
    let gap = (size / 14).max(1);
    let w = ((size + gap) / n - gap).min(size / 2 - gap);
    let h = size * 3 / 4;
    let t = (size / if n > 2 { 14 } else { 8 }).max(1);
    let (x0, y0) = ((size + gap - (w + gap) * n) / 2, (size - h) / 2);
    let mid = y0 + (h - t) / 2;
    for (i, c) in text.chars().enumerate() {
        let on = c.to_digit(10).map_or(0b0001000, |d| SEGMENTS[d as usize]);
        let (l, r) = (x0 + i * (w + gap), x0 + i * (w + gap) + w);
        let bars = [
            (l, y0, r, y0 + t),
            (l, y0, l + t, mid + t),
            (r - t, y0, r, mid + t),
            (l, mid, r, mid + t),
            (l, mid, l + t, y0 + h),
            (r - t, mid, r, y0 + h),
            (l, y0 + h - t, r, y0 + h),
        ];
        for (k, (l, t, r, b)) in bars.into_iter().enumerate() {
            if on & (1 << (6 - k)) != 0 {
                for y in t..b {
                    px[y * size + l..y * size + r].fill(ink);
                }
            }
        }
    }
    px
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(s: &str) -> Vec<Ink> {
        s.chars().map(|ch| Ink { ch, ..BLANK }).collect()
    }

    fn text(i: &[Ink]) -> String {
        i.iter().map(|i| i.ch).collect()
    }

    #[test]
    fn the_first_row_becomes_the_title() {
        let r = row("╭─ aegis · gráfica ───── dom 6 dic · 19:56 ─╮");
        let (a, b) = title_parts(&r);
        assert_eq!(text(a), "aegis · gráfica");
        assert_eq!(text(b), "dom 6 dic · 19:56");
        let r = row("╭─ aegis ───╮");
        let (a, b) = title_parts(&r);
        assert_eq!((text(a), text(b)), ("aegis".into(), "".into()));
    }

    /// A section is lighter than the window, and as translucent as a ground
    /// can be; its edge covers half a cell.
    #[test]
    fn sections_have_their_own_ground() {
        use crate::theme::palette::FIXED;
        use crate::ui::kit::Canvas;
        let surface = Box::leak(Box::new(std::sync::Mutex::new(Surface::new(0.8))));
        let (w, h) = Surface::size_for((20, 8), 1.0, false);
        surface
            .lock()
            .unwrap()
            .layout(w as usize, h as usize, 1.0, false);
        let mut term = ratatui::Terminal::new(Cells {
            surface,
            flush: |_: &mut Surface| {},
        })
        .unwrap();
        term.draw(|f| {
            let area = f.area();
            let back = ratatui::style::Style::default().bg(FIXED.layer(0));
            f.buffer_mut().set_style(area, back);
            let mut c = Canvas::new(f.buffer_mut(), area);
            panel::draw(&mut c, (4, 2, 10, 4), FIXED.layer(1), FIXED.layer(0));
        })
        .unwrap();
        let s = surface.lock().unwrap();
        let at = |col: usize, row: usize, dx: usize, dy: usize| {
            s.px[(s.oy + (row - 1) * s.ch + dy) * s.w + s.ox + col * s.cw + dx]
        };
        let lit = s.wash(channels(FIXED.layer(1)));
        assert_ne!(lit, s.back);
        assert_eq!((at(1, 1, 4, 9), at(8, 3, 4, 9)), (s.back, lit));
        // the top edge, the bottom one, and a corner
        assert_eq!((at(8, 2, 4, 1), at(8, 2, 4, 18)), (s.back, lit));
        assert_eq!((at(8, 5, 4, 1), at(8, 5, 4, 18)), (lit, s.back));
        assert_eq!((at(4, 2, 1, 1), at(4, 2, 8, 18)), (s.back, lit));
    }

    /// Corners look at the cells around them: what is painted over another
    /// frame is what would be painted alone, at any scale.
    #[test]
    fn a_section_that_moves_leaves_nothing_behind() {
        use crate::theme::palette::FIXED;
        use crate::ui::kit::Canvas;
        use ratatui::style::Style;
        type At = (i32, i32, i32, i32);
        let shots = |scale: f32, frames: &[(At, bool)]| {
            let surface = Box::leak(Box::new(std::sync::Mutex::new(Surface::new(0.8))));
            let (w, h) = Surface::size_for((24, 12), scale, false);
            let mut s = surface.lock().unwrap();
            s.layout(w as usize, h as usize, scale, false);
            drop(s);
            let flush = |_: &mut Surface| {};
            let mut term = ratatui::Terminal::new(Cells { surface, flush }).unwrap();
            for &(at, rim) in frames {
                term.draw(|f| {
                    let (area, ground) = (f.area(), FIXED.layer(0));
                    f.buffer_mut().set_style(area, Style::default().bg(ground));
                    let mut c = Canvas::new(f.buffer_mut(), area);
                    if rim {
                        panel::rimmed(&mut c, at, FIXED.chosen_box(), ground);
                    } else {
                        panel::draw(&mut c, at, FIXED.layer(1), ground);
                    }
                    let line = Style::default().bg(FIXED.chosen());
                    c.fill(at.0 + 1, at.1 + 2, at.2 - 2, 1, ' ', line);
                })
                .unwrap();
            }
            let s = surface.lock().unwrap();
            s.px.clone()
        };
        let (a, b) = ((2, 2, 12, 6), (3, 3, 14, 7));
        for scale in [1.0, 1.25, 2.0] {
            for (from, to) in [
                ((a, false), (b, false)),
                ((a, true), (b, false)),
                ((a, false), (a, true)),
                ((b, true), (a, true)),
            ] {
                assert!(shots(scale, &[from, to]) == shots(scale, &[to]));
            }
        }
    }

    #[test]
    fn pixels_map_to_cells_under_the_title_bar() {
        let mut s = Surface::new(0.8);
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let (w, h) = Surface::size_for(MIN, scale, false);
            s.layout(w as usize, h as usize, scale, false);
            assert_eq!((s.cols, s.rows), MIN);
            assert_eq!(s.cell_at(5, 5), None, "the title bar is not a cell");
            assert_eq!(s.cell_at(1, s.title_height()), Some((0, 1)));
            let last = ((MIN.0 - 1) as u16, (MIN.1 - 1) as u16);
            assert_eq!(s.cell_at(w - 1, h - 1), Some(last));
            assert_eq!(s.button_at(w - 2, 2), Some(Button::Close));
            assert_eq!(s.button_at(20, 2), None);
        }
        let (w, h) = Surface::size_for(MINI, 1.0, true);
        s.layout(w as usize, h as usize, 1.0, true);
        assert_eq!((s.cols, s.rows), MINI);
        assert_eq!(s.button_at(w - 2, 2), None);
    }

    /// Every glyph the screens use must have a shape or be in the font.
    #[test]
    fn the_font_has_every_letter() {
        let s = Surface::new(1.0);
        for c in "áéíóúñÚ¿×–—…‹›←↑→↓≈⏎▲▼▏$%~@/[]()".chars() {
            for f in &s.fonts {
                assert_ne!(f.lookup_glyph_index(c), 0, "{c}");
            }
        }
    }

    #[test]
    fn tray_digits_fit_at_every_size() {
        for size in [16, 20, 24, 32, 48] {
            for t in ["8", "48", "148", "—"] {
                let px = tray_icon(t, palette::EDGE, size);
                assert!(px.iter().any(|&p| p != 0), "{t} at {size}");
            }
        }
    }
}
