//! The round tube: cabinet, bezel, face and graticule, for any size.
//!
//! The drawing is `pieces/phosphor-scope-xy.js` (ascii-magic-art, MIT, see
//! `vendor/phosphor-scope/LICENSE`) with its constants turned into geometry:
//! `Tube::ORIGINAL` is the piece's own 100×34 layout, and `tests/scope_golden.rs`
//! holds that case to the original frame for frame. Every other size is the
//! same code with other numbers.

use super::grid::{Grid, Key, js_round};

/// Palette keys, named by what the original paints with them.
pub mod key {
    use super::Key;
    pub const TRAIL: [Key; 3] = [0, 1, 2];
    pub const BEAM: Key = 3;
    pub const GRATICULE: Key = 5;
    pub const BEZEL_SHADOW: Key = 7;
    pub const CABINET: Key = 8;
    pub const LABEL: Key = 9;
    pub const BEZEL: Key = 10;
    pub const FACE: Key = 12;
    pub const LAMP: Key = 13;
    pub const DISPLAY: Key = 15;
    /// Beyond the original's 16: status colors for the power lamp.
    pub const OK: Key = 16;
    pub const WARN: Key = 17;
    pub const CRITICAL: Key = 18;
}

/// A tube centered in a region, in cell coordinates. Radii are in cells; a
/// round tube has `rx = ry * cell aspect` (cells are taller than wide).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tube {
    pub cx: f64,
    pub cy: f64,
    pub rx: f64,
    pub ry: f64,
    /// The region the bezel is drawn in: `[x0, x0 + w) × [y0, y0 + h)`.
    pub x0: i64,
    pub y0: i64,
    pub w: i64,
    pub h: i64,
}

/// The bezel reaches 1.14 radii; the original leaves 2.5 rows and 5 columns
/// past the face (its 34 rows hold `RY = 14.5`, its 68 columns `RX = 29`).
const ROW_MARGIN: f64 = 2.5;
const COL_MARGIN: f64 = 5.0;
/// The bezel's outer edge, in radii.
const BEZEL_OUT: f64 = 1.14;

impl Tube {
    pub const ORIGINAL: Tube = Tube {
        cx: 34.0,
        cy: 16.5,
        rx: 29.0,
        ry: 14.5,
        x0: 0,
        y0: 0,
        w: 68,
        h: 34,
    };

    /// The largest round tube that fits the region. `aspect` = cell height /
    /// cell width in pixels (2.0 for most fonts). `None` when nothing
    /// readable fits.
    pub fn fit(x0: i64, y0: i64, w: i64, h: i64, aspect: f64) -> Option<Tube> {
        // The original's margins, but never so thin that the bezel's outer
        // ring (1.14 radii) leaves the region: that bound only bites on tall
        // or wide regions, and gives the original's own numbers back at 68×34.
        let (hw, hh) = (w as f64 / 2.0, h as f64 / 2.0);
        let ry = (hh - ROW_MARGIN)
            .min(hh / BEZEL_OUT)
            .min((hw - COL_MARGIN).min(hw / BEZEL_OUT) / aspect);
        (ry >= 3.0).then(|| Tube {
            cx: x0 as f64 + w as f64 / 2.0,
            cy: y0 as f64 + h as f64 / 2.0 - 0.5,
            rx: ry * aspect,
            ry,
            x0,
            y0,
            w,
            h,
        })
    }

    /// Distance from the center in radii, at a cell (the original's `+ 0.5`
    /// samples the cell's center).
    pub fn r(&self, x: f64, y: f64) -> f64 {
        ((x - self.cx + 0.5) / self.rx).hypot((y - self.cy + 0.5) / self.ry)
    }

    pub fn on_face(&self, x: usize, y: usize) -> bool {
        self.r(x as f64, y as f64) < 1.0
    }

    /// Columns and rows between graticule lines (5.5 and 3.5 in the original).
    pub fn div(&self) -> (f64, f64) {
        (5.5 * (self.rx / 29.0), 3.5 * (self.ry / 14.5))
    }

    pub fn bezel(&self, g: &mut Grid) {
        for y in self.y0..self.y0 + self.h {
            for x in self.x0..self.x0 + self.w {
                let r = self.r(x as f64, y as f64);
                if r < 1.0 {
                    g.set(x, y, ' ', Some(key::FACE));
                } else if r < 1.07 {
                    g.set(x, y, '█', Some(key::BEZEL));
                } else if r < 1.14 {
                    g.set(x, y, '▓', Some(key::BEZEL_SHADOW));
                }
            }
        }
    }

    /// Crosses every division and a dotted center line each way.
    pub fn graticule(&self, g: &mut Grid) {
        let (sx, sy) = self.div();
        for gx in -4..=4 {
            for gy in -3..=3 {
                let x = js_round(self.cx + f64::from(gx) * sx);
                let y = js_round(self.cy + f64::from(gy) * sy);
                if self.r(x, y) < 0.95 {
                    g.set(x as i64, y as i64, '+', Some(key::GRATICULE));
                }
            }
        }
        let row = js_round(self.cy) as i64;
        let mut x = js_round(self.cx - self.rx * 0.9);
        while x <= self.cx + self.rx * 0.9 {
            if g.get(x as i64, row) == ' ' {
                g.set(x as i64, row, '·', Some(key::GRATICULE));
            }
            x += 1.0;
        }
        let col = self.cx.floor() as i64;
        let mut y = js_round(self.cy - self.ry * 0.9);
        while y <= self.cy + self.ry * 0.9 {
            if g.get(col, y as i64) == ' ' {
                g.set(col, y as i64, '·', Some(key::GRATICULE));
            }
            y += 1.0;
        }
    }
}

/// The instrument's body over the whole grid: texture, a lit top edge and a
/// shadowed bottom edge. `body` is the original's `8`, or the live screen's
/// own body key.
pub fn cabinet(g: &mut Grid, body: Key) {
    for y in 0..g.h as i64 {
        for x in 0..g.w as i64 {
            let c = if (x * 7 + y * 3) % 23 == 0 {
                '▓'
            } else {
                '█'
            };
            g.set(x, y, c, Some(body));
        }
    }
    let bottom = g.h as i64 - 1;
    for x in 0..g.w as i64 {
        g.set(x, 0, '▀', Some(key::LABEL));
        g.set(x, bottom, '▄', Some(key::BEZEL_SHADOW));
    }
}

/// A knob: one of four pointer glyphs, its label under it.
pub fn knob(g: &mut Grid, x: i64, y: i64, label: &str, ang: f64) {
    let i = (((js_round(ang) % 4.0) + 4.0) % 4.0) as usize;
    g.text(x, y, ["(|)", "(/)", "(-)", "(\\)"][i.min(3)], key::LABEL);
    g.text(x - 1, y + 1, label, key::CABINET);
}
