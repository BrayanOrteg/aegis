//! The character grid and the Braille dot layer the oscilloscope draws into.
//!
//! Ported from `lib/kit.js` (`Grid`) and the `plot` closure of
//! `pieces/phosphor-scope-xy.js` in ascii-magic-art — Copyright (c) 2026 ASCII
//! Magic (ascii-magic.com), MIT License; see `vendor/phosphor-scope/LICENSE`.
//! Only what the scope uses is ported. Verified frame by frame against the
//! original (`tests/scope_golden.rs`).

/// A palette key: index into the scope palette (`super::palette`). The
/// original's keys are the characters `0`–`9`, `a`–`f`; `NONE` is its space,
/// "default ink".
pub type Key = u8;
pub const NONE: Key = u8::MAX;

/// One character and one palette key per cell, like kit.js `Grid`.
#[derive(Clone)]
pub struct Grid {
    pub w: usize,
    pub h: usize,
    pub ch: Vec<char>,
    pub co: Vec<Key>,
}

impl Grid {
    pub fn new(w: usize, h: usize) -> Self {
        Grid {
            w,
            h,
            ch: vec![' '; w * h],
            co: vec![NONE; w * h],
        }
    }

    fn index(&self, x: i64, y: i64) -> Option<usize> {
        (x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h)
            .then(|| x as usize + y as usize * self.w)
    }

    /// `set(x, y, ch, co)`; `co = None` keeps the cell's key, as kit.js does
    /// when `co` is undefined.
    pub fn set(&mut self, x: i64, y: i64, ch: char, co: Option<Key>) {
        if let Some(i) = self.index(x, y) {
            self.ch[i] = ch;
            if let Some(c) = co {
                self.co[i] = c;
            }
        }
    }

    pub fn get(&self, x: i64, y: i64) -> char {
        self.index(x, y).map_or(' ', |i| self.ch[i])
    }

    pub fn key(&self, x: i64, y: i64) -> Key {
        self.index(x, y).map_or(NONE, |i| self.co[i])
    }

    /// Left to right, one cell per char. Returns the columns written.
    pub fn text(&mut self, x: i64, y: i64, s: &str, co: Key) -> i64 {
        let mut n = 0;
        for c in s.chars() {
            self.set(x + n, y, c, Some(co));
            n += 1;
        }
        n
    }

    pub fn fill(&mut self, x: i64, y: i64, w: i64, h: i64, ch: char, co: Option<Key>) {
        for j in 0..h {
            for i in 0..w {
                self.set(x + i, y + j, ch, co);
            }
        }
    }

    /// kit.js `box(x, y, w, h, "heavy", co)`.
    pub fn heavy_box(&mut self, x: i64, y: i64, w: i64, h: i64, co: Key) {
        for i in x + 1..=x + w - 2 {
            self.set(i, y, '━', Some(co));
            self.set(i, y + h - 1, '━', Some(co));
        }
        for j in y + 1..=y + h - 2 {
            self.set(x, j, '┃', Some(co));
            self.set(x + w - 1, j, '┃', Some(co));
        }
        self.set(x, y, '┏', Some(co));
        self.set(x + w - 1, y, '┓', Some(co));
        self.set(x, y + h - 1, '┗', Some(co));
        self.set(x + w - 1, y + h - 1, '┛', Some(co));
    }

    /// Rows joined by `\n`: the original's `frame().text`.
    pub fn text_rows(&self) -> String {
        self.rows(|i| self.ch[i])
    }

    /// The original's `frame().color`, keys back to their characters.
    pub fn color_rows(&self) -> String {
        self.rows(|i| key_char(self.co[i]))
    }

    fn rows(&self, f: impl Fn(usize) -> char) -> String {
        let mut s = String::with_capacity(self.w * self.h * 3);
        for y in 0..self.h {
            if y > 0 {
                s.push('\n');
            }
            s.extend((0..self.w).map(|x| f(x + y * self.w)));
        }
        s
    }
}

/// `0`–`9`, `a`–`z` as kit.js `KEYS`; `NONE` is a space.
pub fn key_char(k: Key) -> char {
    match k {
        NONE => ' ',
        0..=9 => (b'0' + k) as char,
        _ => (b'a' + k - 10) as char,
    }
}

/// JS `Math.round`: halves go toward +∞ (`-2.5` → `-2`), unlike `f64::round`.
pub fn js_round(x: f64) -> f64 {
    if !x.is_finite() || x == x.trunc() {
        return x;
    }
    let floor = x.floor();
    if x - floor >= 0.5 { floor + 1.0 } else { floor }
}

/// Braille dot bits for (row within the cell, column within the cell).
const BIT: [[u8; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];

/// The beam's layer: 2×4 dots per cell, and per cell the brightest level
/// (1 = oldest afterglow … 4 = the beam) that touched it.
pub struct Dots {
    w: usize,
    h: usize,
    pub bits: Vec<u8>,
    pub lev: Vec<u8>,
}

impl Dots {
    pub fn new(w: usize, h: usize) -> Self {
        Dots {
            w,
            h,
            bits: vec![0; w * h],
            lev: vec![0; w * h],
        }
    }

    /// The original's `plot(px, py, l)`, in dot coordinates.
    pub fn plot(&mut self, px: f64, py: f64, l: u8) {
        let (x, y) = (js_round(px), js_round(py));
        if !(x >= 0.0 && y >= 0.0 && x < (self.w * 2) as f64 && y < (self.h * 4) as f64) {
            return;
        }
        let (x, y) = (x as usize, y as usize);
        let i = (x >> 1) + (y >> 2) * self.w;
        self.bits[i] |= BIT[y & 3][x & 1];
        if l > self.lev[i] {
            self.lev[i] = l;
        }
    }

    /// A straight stroke between two dot positions, one dot per step along
    /// the longer axis, so a steep edge stays continuous.
    pub fn line(&mut self, (x0, y0): (f64, f64), (x1, y1): (f64, f64), l: u8) {
        let m = (x1 - x0).abs().max((y1 - y0).abs());
        // ceil without the libm call
        let n = ((m as usize) + usize::from(m.fract() > 0.0)).max(1);
        let (dx, dy) = ((x1 - x0) / n as f64, (y1 - y0) / n as f64);
        let (w, h) = ((self.w * 2) as f64, (self.h * 4) as f64);
        for i in 0..=n {
            // `js_round` is `floor(v + 0.5)`, and for v ≥ 0 floor is the
            // truncating cast: no libm call in the beam's hot path
            let x = x0 + dx * i as f64 + 0.5;
            let y = y0 + dy * i as f64 + 0.5;
            if x >= 0.0 && y >= 0.0 && x < w && y < h {
                let (x, y) = (x as usize, y as usize);
                let c = (x >> 1) + (y >> 2) * self.w;
                self.bits[c] |= BIT[y & 3][x & 1];
                self.lev[c] = self.lev[c].max(l);
            }
        }
    }

    /// Writes every lit cell into `g` where `keep(x, y)`: a Braille glyph
    /// colored by its level through `keys` (level 1 → `keys[0]`).
    pub fn stamp(&self, g: &mut Grid, keys: [Key; 4], keep: impl Fn(usize, usize) -> bool) {
        for i in 0..self.w * self.h {
            if self.bits[i] == 0 {
                continue;
            }
            let (x, y) = (i % self.w, i / self.w);
            if !keep(x, y) {
                continue;
            }
            g.set(
                x as i64,
                y as i64,
                char::from_u32(0x2800 + u32::from(self.bits[i])).unwrap_or(' '),
                Some(keys[usize::from(self.lev[i].clamp(1, 4)) - 1]),
            );
        }
    }
}
