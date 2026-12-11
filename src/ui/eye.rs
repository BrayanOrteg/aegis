//! Home's eye: lids, an iris and, in place of the pupil, the Geass sigil.
//! Sampled on braille dots (`dots`), like the cat, so it moves by less than
//! a cell.
//!
//! A pure drawing: it knows a size, where it looks and how open it is, and
//! nothing about data or navigation, so its design can be redone alone.
//! `Gaze` moves the look toward a target over time.

use super::dots;
use super::kit::Canvas;
use crate::theme::{Role, Roles, palette};
use ratatui::style::{Color, Style};

type Pt = (f64, f64);

/// The sigil's outline, in pixels of the author's picture (794×447, `y`
/// down). It is centred and scaled by one factor on both axes, so it is
/// never squashed.
const SIGIL: [Pt; 18] = [
    (118.0, 80.0),
    (230.0, 160.0),
    (345.0, 212.0),
    (358.0, 228.0),
    (348.0, 283.0),
    (397.0, 323.0),
    (446.0, 283.0),
    (437.0, 228.0),
    (450.0, 212.0),
    (570.0, 155.0),
    (687.0, 75.0),
    (600.0, 165.0),
    (483.0, 237.0),
    (492.0, 293.0),
    (397.0, 368.0),
    (302.0, 293.0),
    (313.0, 237.0),
    (200.0, 165.0),
];
/// The sigil's bounding box in those pixels.
const SIGIL_BOX: (Pt, Pt) = ((118.0, 75.0), (687.0, 368.0));
/// Smallest sigil that still reads as one, in dots (18×5 cells, tried on
/// braille). Smaller, the pupil is a red disc.
const SIGIL_MIN: Pt = (36.0, 20.0);

/// The eye's height over its width.
const ASPECT: f64 = 0.5;
/// The iris's radius over the eye's half height.
const IRIS: f64 = 0.86;
/// The sigil's width over the iris's radius: its wing tips reach the ring.
const SIGIL_W: f64 = 1.85;
/// Smallest eye drawn, in cells.
pub const MIN: (i32, i32) = (12, 4);

/// Where the eye looks, each axis in `-1..=1` (`y` down), and how open it
/// is, 0 shut to 1 wide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub gaze: Pt,
    pub open: f64,
}

impl Default for Look {
    fn default() -> Self {
        Look {
            gaze: (0.0, 0.0),
            open: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Lid,
    Iris,
    Sigil,
}

impl Part {
    /// Later wins a tie: the sigil over the ring, the ring over the lid.
    const ALL: [Part; 3] = [Part::Lid, Part::Iris, Part::Sigil];

    fn color(self, roles: Roles) -> Color {
        match self {
            Part::Lid => roles.get(Role::Accent),
            Part::Iris => palette::GEASS_GLOW,
            Part::Sigil => palette::GEASS,
        }
    }
}

/// The eye's shape for a box of `w`×`h` cells, in dots from the box's
/// corner.
struct Shape {
    c: Pt,
    rx: f64,
    ry: f64,
    /// Half the width of the lid's line.
    line: f64,
    iris: Pt,
    ri: f64,
    /// Dots per picture pixel, or `None` for a plain pupil.
    sigil: Option<f64>,
    open: f64,
}

impl Shape {
    fn new(w: i32, h: i32, look: Look) -> Option<Shape> {
        if w < MIN.0 || h < MIN.1 {
            return None;
        }
        let (dw, dh) = (f64::from(w * 2), f64::from(h * 4));
        let rx = (dw / 2.0 - 1.0).min((dh / 2.0 - 1.0) / ASPECT);
        let ry = rx * ASPECT;
        let ri = ry * IRIS;
        let (gx, gy) = (look.gaze.0.clamp(-1.0, 1.0), look.gaze.1.clamp(-1.0, 1.0));
        let c = (dw / 2.0, dh / 2.0);
        // on a dot's centre, so the iris is the same dots wherever it looks
        let iris = (
            (c.0 + gx * (rx - ri) * 0.8).floor() + 0.5,
            (c.1 + gy * ry * 0.3).floor() + 0.5,
        );
        let ((x0, y0), (x1, y1)) = SIGIL_BOX;
        let k = ri * SIGIL_W / (x1 - x0);
        let fits = (x1 - x0) * k >= SIGIL_MIN.0 && (y1 - y0) * k >= SIGIL_MIN.1;
        Some(Shape {
            c,
            rx,
            ry,
            line: (rx / 45.0).max(0.7),
            iris,
            ri,
            sigil: fits.then_some(k),
            open: look.open.clamp(0.0, 1.0),
        })
    }

    /// How far the lids are from the middle line at `x`: a lens.
    fn lid(&self, x: f64) -> Option<f64> {
        let u = (x - self.c.0) / self.rx;
        (u.abs() <= 1.0).then_some(self.ry * self.open * (1.0 - u * u))
    }

    fn lens(&self, p: Pt) -> Lens {
        let Some(half) = self.lid(p.0) else {
            return Lens::Out;
        };
        let dy = (p.1 - self.c.1).abs();
        // the lids, and a closed eye's single line
        if (dy - half).abs() <= self.line {
            Lens::Line
        } else if dy > half {
            Lens::Out
        } else {
            Lens::In
        }
    }

    /// The iris at `(ix, iy)` dots from its centre.
    fn iris_ink(&self, ix: f64, iy: f64) -> Option<Part> {
        let r = (ix * ix + iy * iy).sqrt();
        if r > self.ri {
            return None;
        }
        let ring = (self.ri * 0.16).max(1.2);
        if r >= self.ri - ring {
            return Some(Part::Iris);
        }
        match self.sigil {
            Some(k) => {
                let ((x0, y0), (x1, y1)) = SIGIL_BOX;
                let px = (x0 + x1) / 2.0 + ix / k;
                let py = (y0 + y1) / 2.0 + iy / k;
                inside(&SIGIL, (px, py)).then_some(Part::Sigil)
            }
            None => (r <= self.ri * 0.42).then_some(Part::Sigil),
        }
    }
}

/// What the lids leave at a dot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lens {
    Out,
    Line,
    In,
}

/// The parts of a frame that only change with the size: the lids at every
/// dot, and the iris around its centre. A moving eye then costs lookups, not
/// a polygon test per dot (2.3 % of a core at 281×64 before).
struct Cache {
    key: (i32, i32, u32),
    /// Width in dots.
    dw: i32,
    lens: Vec<Lens>,
    /// The iris's half side in dots, and its square of parts.
    r: i32,
    iris: Vec<Option<Part>>,
}

impl Cache {
    fn new(shape: &Shape, key: (i32, i32, u32)) -> Cache {
        let (dw, dh) = (key.0 * 2, key.1 * 4);
        let lens = (0..dh)
            .flat_map(|y| (0..dw).map(move |x| (x, y)))
            .map(|(x, y)| shape.lens((f64::from(x) + 0.5, f64::from(y) + 0.5)))
            .collect();
        let r = shape.ri.ceil() as i32;
        let iris = (-r..=r)
            .flat_map(|y| (-r..=r).map(move |x| (x, y)))
            .map(|(x, y)| shape.iris_ink(f64::from(x), f64::from(y)))
            .collect();
        Cache {
            key,
            dw,
            lens,
            r,
            iris,
        }
    }

    /// The part at dot `(x, y)` with the iris centred on dot `(ix, iy)`.
    fn ink(&self, x: i32, y: i32, (ix, iy): (i32, i32)) -> Option<Part> {
        match self.lens[(y * self.dw + x) as usize] {
            Lens::Out => None,
            Lens::Line => Some(Part::Lid),
            Lens::In => {
                let (ox, oy) = (x - ix, y - iy);
                if ox.abs() > self.r || oy.abs() > self.r {
                    return None;
                }
                let side = 2 * self.r + 1;
                self.iris[((oy + self.r) * side + ox + self.r) as usize]
            }
        }
    }
}

thread_local! {
    /// The one eye on screen.
    static CACHE: std::cell::RefCell<Option<std::rc::Rc<Cache>>> =
        const { std::cell::RefCell::new(None) };
}

fn cached(shape: &Shape, w: i32, h: i32) -> std::rc::Rc<Cache> {
    let key = (w, h, (shape.open * 1000.0) as u32);
    CACHE.with(|c| {
        let mut slot = c.borrow_mut();
        match &*slot {
            Some(cache) if cache.key == key => std::rc::Rc::clone(cache),
            _ => std::rc::Rc::clone(slot.insert(std::rc::Rc::new(Cache::new(shape, key)))),
        }
    })
}

/// Draw the eye centred in the `w`×`h` box at `(x, y)`. False, and nothing
/// drawn, when it does not fit.
pub fn draw(c: &mut Canvas, (x, y, w, h): (i32, i32, i32, i32), look: Look, roles: Roles) -> bool {
    let Some(shape) = Shape::new(w, h, look) else {
        return false;
    };
    let cache = cached(&shape, w, h);
    let iris = (shape.iris.0.floor() as i32, shape.iris.1.floor() as i32);
    for cy in 0..h {
        for cx in 0..w {
            let cell = dots::cell(cx, cy, &Part::ALL, |dx, dy| cache.ink(dx, dy, iris));
            if let Some((glyph, part)) = cell {
                let st = Style::default().fg(part.color(roles));
                c.set(x + cx, y + cy, glyph, st);
            }
        }
    }
    true
}

/// Whether the eye at `w`×`h` cells carries the sigil, not a plain pupil.
pub fn has_sigil(w: i32, h: i32) -> bool {
    Shape::new(w, h, Look::default()).is_some_and(|s| s.sigil.is_some())
}

/// Even–odd rule.
fn inside(poly: &[Pt], (x, y): Pt) -> bool {
    let mut odd = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let ((xi, yi), (xj, yj)) = (poly[i], poly[j]);
        if (yi > y) != (yj > y) && x < xi + (y - yi) * (xj - xi) / (yj - yi) {
            odd = !odd;
        }
        j = i;
    }
    odd
}

/// Where the eye looks, moving toward a target. At most `MAX_FPS` frames a
/// second, and none once it is there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gaze {
    pub at: Pt,
    pub target: Pt,
}

impl Default for Gaze {
    fn default() -> Self {
        Gaze {
            at: (0.0, 0.0),
            target: (0.0, 0.0),
        }
    }
}

impl Gaze {
    pub const MAX_FPS: u32 = 20;
    /// Of the way left, per second: a quick glance that eases in.
    const RATE: f64 = 9.0;
    /// Close enough to be there: under a dot at any size drawn.
    const NEAR: f64 = 0.01;

    pub fn aim(&mut self, target: Pt) {
        self.target = (target.0.clamp(-1.0, 1.0), target.1.clamp(-1.0, 1.0));
    }

    pub fn moving(&self) -> bool {
        self.at != self.target
    }

    /// Advance `dt` seconds; whether it moved.
    pub fn step(&mut self, dt: f64) -> bool {
        if !self.moving() {
            return false;
        }
        let k = 1.0 - (-Self::RATE * dt.max(0.0)).exp();
        let (dx, dy) = (self.target.0 - self.at.0, self.target.1 - self.at.1);
        if (dx * dx + dy * dy).sqrt() * (1.0 - k) < Self::NEAR {
            self.at = self.target;
        } else {
            self.at = (self.at.0 + dx * k, self.at.1 + dy * k);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::palette::FIXED;
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;

    fn frame(w: u16, h: u16, look: Look) -> (bool, Buffer) {
        let area = Rect::new(0, 0, w, h);
        let mut buf = Buffer::empty(area);
        let drawn = draw(
            &mut Canvas::new(&mut buf, area),
            (0, 0, i32::from(w), i32::from(h)),
            look,
            FIXED,
        );
        (drawn, buf)
    }

    fn has(buf: &Buffer, color: Color) -> bool {
        buf.content().iter().any(|c| c.fg == color)
    }

    #[test]
    fn the_sigil_needs_room_and_a_disc_takes_its_place() {
        assert!(has_sigil(60, 16));
        assert!(!has_sigil(30, 8));
        let (drawn, buf) = frame(30, 8, Look::default());
        assert!(drawn);
        assert!(has(&buf, palette::GEASS), "a red pupil");
        let (drawn, buf) = frame(60, 16, Look::default());
        assert!(drawn);
        assert!(has(&buf, palette::GEASS) && has(&buf, palette::GEASS_GLOW));
    }

    #[test]
    fn too_small_draws_nothing() {
        let (drawn, buf) = frame(11, 6, Look::default());
        assert!(!drawn);
        assert_eq!(buf, Buffer::empty(buf.area));
    }

    #[test]
    fn the_look_moves_the_iris_not_the_lids() {
        let left = frame(
            60,
            16,
            Look {
                gaze: (-1.0, 0.0),
                open: 1.0,
            },
        )
        .1;
        let right = frame(
            60,
            16,
            Look {
                gaze: (1.0, 0.0),
                open: 1.0,
            },
        )
        .1;
        assert_ne!(left, right);
        let red_x = |b: &Buffer| {
            let xs: Vec<u16> = (0..60)
                .filter(|&x| (0..16).any(|y| b[(x, y)].fg == palette::GEASS))
                .collect();
            xs.iter().map(|&x| f64::from(x)).sum::<f64>() / xs.len() as f64
        };
        assert!(red_x(&left) < 25.0 && red_x(&right) > 35.0);
    }

    #[test]
    fn a_shut_eye_is_one_line() {
        let (_, buf) = frame(
            60,
            16,
            Look {
                gaze: (0.0, 0.0),
                open: 0.0,
            },
        );
        assert!(!has(&buf, palette::GEASS));
        let rows = (0..16).filter(|&y| (0..60).any(|x| buf[(x, y)].symbol() != " "));
        assert!(rows.count() <= 2);
    }

    #[test]
    fn the_sigil_outline_is_closed_and_hollow_in_the_middle() {
        assert!(inside(&SIGIL, (397.0, 340.0)), "the bottom of the ring");
        assert!(!inside(&SIGIL, (397.0, 280.0)), "its hole");
        assert!(inside(&SIGIL, (160.0, 112.0)), "a wing");
    }

    #[test]
    fn the_gaze_eases_in_and_then_stops() {
        let mut g = Gaze::default();
        assert!(!g.step(0.05), "at rest it asks for nothing");
        g.aim((1.0, -2.0));
        assert_eq!(g.target, (1.0, -1.0), "kept in range");
        let mut frames = 0;
        while g.step(1.0 / f64::from(Gaze::MAX_FPS)) {
            frames += 1;
            assert!(frames < 40, "it arrives");
        }
        assert_eq!(g.at, g.target);
        assert!(frames > 3, "not a jump: {frames}");
    }
}
