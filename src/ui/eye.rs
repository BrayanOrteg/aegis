//! Home's eye: Lelouch's, with the Geass lit. A heavy upper lid that falls
//! toward the nose, lashes at the outer corner, the fold above it in shadow,
//! and a wide iris the lid cuts, with the sigil around its pupil.
//! Sampled on braille dots (`dots`), like the cat, so it moves by less than
//! a cell.
//!
//! A pure drawing: it knows a size, where it looks and how open it is, and
//! nothing about data or navigation, so its design can be redone alone.
//! `Gaze` moves the look toward a target over time.
//!
//! Lengths are in units of half the eye's width, from its centre, `y` down.

use super::dots;
use super::kit::Canvas;
use super::scope::FINE;
use crate::theme::color::mix;
use crate::theme::palette;
use ratatui::style::{Color, Style};

type Pt = (f64, f64);

/// The sigil's right half: from the notch over the pupil, out to the wing's
/// tip, down to the point below the ring and up to the pupil. The left half
/// mirrors it. In units of half its width, from the pupil's centre.
const SIGIL: [Pt; 13] = [
    (0.13, -0.20),
    (0.20, -0.30),
    (0.44, -0.36),
    (0.72, -0.48),
    (1.00, -0.70),
    (0.80, -0.34),
    (0.60, -0.15),
    (0.37, -0.04),
    (0.41, 0.16),
    (0.32, 0.33),
    (0.13, 0.46),
    (0.00, 0.64),
    (0.00, 0.19),
];
/// The same corners while it is cast: ribbons for wings, as it is light then.
const CAST: [Pt; 13] = [
    (0.14, -0.15),
    (0.19, -0.23),
    (0.42, -0.36),
    (0.70, -0.51),
    (1.00, -0.70),
    (0.75, -0.45),
    (0.55, -0.31),
    (0.33, -0.12),
    (0.33, 0.12),
    (0.26, 0.28),
    (0.12, 0.42),
    (0.00, 0.58),
    (0.00, 0.19),
];
/// Its flight, after the first beat up: the wings spread, come down past the
/// eye, and grow over it into an arch while the point below hardly drops.
/// Each with when, 0–1, and its pupil.
const FLIGHT: [(f64, f64, [Pt; 13]); 4] = [
    (
        0.22,
        0.20,
        [
            (0.13, -0.15),
            (0.20, -0.27),
            (0.50, -0.38),
            (0.88, -0.34),
            (1.35, -0.05),
            (0.88, -0.23),
            (0.55, -0.24),
            (0.34, -0.10),
            (0.33, 0.12),
            (0.26, 0.29),
            (0.12, 0.44),
            (0.00, 0.60),
            (0.00, 0.19),
        ],
    ),
    (
        0.32,
        0.18,
        [
            (0.11, -0.14),
            (0.16, -0.27),
            (0.30, -0.27),
            (0.88, 0.40),
            (1.68, 1.27),
            (0.80, 0.52),
            (0.52, 0.22),
            (0.38, 0.12),
            (0.33, 0.24),
            (0.24, 0.38),
            (0.12, 0.52),
            (0.00, 0.66),
            (0.00, 0.17),
        ],
    ),
    (
        0.46,
        0.18,
        [
            (0.14, -0.18),
            (0.27, -0.52),
            (0.52, -0.76),
            (1.18, 0.00),
            (2.28, 2.07),
            (1.10, 0.18),
            (0.82, -0.14),
            (0.66, 0.00),
            (0.58, 0.16),
            (0.42, 0.34),
            (0.21, 0.56),
            (0.00, 0.79),
            (0.00, 0.17),
        ],
    ),
    (
        0.60,
        0.22,
        [
            (0.18, -0.22),
            (0.34, -1.05),
            (0.85, -1.46),
            (2.30, -0.72),
            (4.40, 2.30),
            (2.55, -0.10),
            (1.30, -0.85),
            (0.90, -0.42),
            (0.80, 0.00),
            (0.58, 0.32),
            (0.29, 0.68),
            (0.00, 1.04),
            (0.00, 0.20),
        ],
    ),
];
/// Then all the window, in halves of it: when, and the same corners.
const FILLS: (f64, [Pt; 13]) = (
    0.82,
    [
        (0.12, -0.22),
        (0.15, -0.68),
        (0.36, -0.94),
        (0.80, -0.62),
        (1.60, 0.90),
        (0.92, -0.22),
        (0.52, -0.62),
        (0.34, -0.36),
        (0.31, 0.00),
        (0.23, 0.28),
        (0.11, 0.48),
        (0.00, 0.68),
        (0.00, 0.25),
    ],
);
/// The pupil: the hole the sigil goes round.
const PUPIL: f64 = 0.20;
/// Half the width of the smallest sigil that still reads as one, in dots.
/// Smaller, the pupil is a red disc.
const SIGIL_MIN: f64 = 9.0;

/// The lids' edges, from the inner corner to the outer one.
const UPPER: [Pt; 8] = [
    (-1.00, 0.18),
    (-0.85, 0.03),
    (-0.60, -0.15),
    (-0.25, -0.31),
    (0.12, -0.38),
    (0.50, -0.37),
    (0.81, -0.24),
    (1.00, -0.02),
];
const LOWER: [Pt; 8] = [
    (-1.00, 0.18),
    (-0.80, 0.28),
    (-0.50, 0.37),
    (-0.10, 0.42),
    (0.30, 0.40),
    (0.65, 0.31),
    (0.87, 0.18),
    (1.00, -0.02),
];
/// The upper lid's line: thin at the nose, heavy at the outer corner.
const LID: [Pt; 5] = [
    (-1.00, 0.02),
    (-0.60, 0.06),
    (0.00, 0.10),
    (0.60, 0.13),
    (1.00, 0.10),
];
/// The fold's height over the upper lid's edge.
const FOLD: [Pt; 5] = [
    (-0.80, 0.10),
    (-0.40, 0.17),
    (0.10, 0.21),
    (0.60, 0.23),
    (0.95, 0.20),
];
/// Lashes: where each leaves its lid, half its width there, and how far its
/// tip is from that.
const LASHES: [(f64, f64, Pt); 4] = [
    (0.46, 0.12, (0.30, -0.22)),
    (0.68, 0.12, (0.38, -0.25)),
    (0.86, 0.11, (0.36, -0.20)),
    (0.93, 0.10, (0.29, -0.08)),
];
const LOWER_LASHES: [(f64, f64, Pt); 2] = [(0.58, 0.07, (0.18, 0.12)), (0.76, 0.07, (0.20, 0.08))];

/// What the drawing spans: its lashes and fold included.
const SPAN: (Pt, Pt) = ((-1.04, -0.70), (1.22, 0.52));
/// The iris's radius, and the sigil's half width over it.
const IRIS: f64 = 0.50;
const SIGIL_W: f64 = 0.90;
/// The iris's resting place: a little toward the nose, under the lid.
const REST: Pt = (-0.02, -0.01);
/// Fibres around the iris.
const FIBRES: f64 = 26.0;
/// Half the eye's width from which it has lashes, a fold and a shadow, in
/// dots. Under it they are noise.
const DETAIL: f64 = 34.0;
/// Smallest eye drawn, in cells.
pub const MIN: (i32, i32) = (12, 4);

/// Where the eye looks, each axis in `-1..=1` (`y` down), and how open it
/// is, 0 shut to 1 wide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub gaze: Pt,
    pub open: f64,
    pub cast: Cast,
}

/// The Geass as it wakes in the iris. Lengths are over the iris's radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cast {
    /// The sigil is in its place. Without it, an iris like any other.
    pub lit: bool,
    /// A ring of light, this far from the pupil's centre.
    pub ring: Option<f64>,
    /// A slit down the pupil: half its height and half its width.
    pub slit: (f64, f64),
    /// The sigil with its wings in some pose (`posed`).
    pub wings: Option<f64>,
    /// A flash in the pupil, its radius.
    pub flash: f64,
}

impl Default for Cast {
    fn default() -> Self {
        Cast {
            lit: true,
            ring: None,
            slit: (0.0, 0.0),
            wings: None,
            flash: 0.0,
        }
    }
}

impl Default for Look {
    fn default() -> Self {
        Look {
            gaze: (0.0, 0.0),
            open: 1.0,
            cast: Cast::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// The shadow between the lid and its fold.
    Shade,
    White,
    /// The iris's dark fibres, and its lit ones and ring.
    Deep,
    Iris,
    Lid,
    Sigil,
    Light,
}

impl Part {
    const ALL: [Part; 7] = [
        Part::Shade,
        Part::White,
        Part::Deep,
        Part::Iris,
        Part::Lid,
        Part::Sigil,
        Part::Light,
    ];

    /// Its own colours, not the theme's: the eye is the same in both modes.
    fn color(self) -> Color {
        match self {
            Part::Shade => palette::GEASS_SHADE,
            Part::White => palette::EYE_WHITE,
            Part::Deep => palette::GEASS_DEEP,
            Part::Iris => palette::GEASS_GLOW,
            Part::Lid => palette::EYE_LID,
            Part::Sigil => palette::GEASS,
            Part::Light => palette::GEASS_LIGHT,
        }
    }
}

/// The curve through `pts` at `x`, smooth.
fn curve(pts: &[Pt], x: f64) -> f64 {
    let n = pts.len();
    let x = x.clamp(pts[0].0, pts[n - 1].0);
    let i = pts[1..n - 1].iter().take_while(|p| p.0 <= x).count();
    let slope = |k: usize| {
        let (a, b) = (pts[k.saturating_sub(1)], pts[(k + 1).min(n - 1)]);
        (b.1 - a.1) / (b.0 - a.0)
    };
    let (p, q) = (pts[i], pts[i + 1]);
    let d = q.0 - p.0;
    let t = (x - p.0) / d;
    let (t2, t3) = (t * t, t * t * t);
    (2.0 * t3 - 3.0 * t2 + 1.0) * p.1
        + (t3 - 2.0 * t2 + t) * d * slope(i)
        + (3.0 * t2 - 2.0 * t3) * q.1
        + (t3 - t2) * d * slope(i + 1)
}

/// Whether a dot of a tone `level` (0–1) is lit: an ordered dither.
fn dither(x: i32, y: i32, level: f64) -> bool {
    const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
    let t = BAYER[y.rem_euclid(4) as usize][x.rem_euclid(4) as usize];
    level > (f64::from(t) + 0.5) / 16.0
}

/// The eye's shape for a box of `w`×`h` cells.
struct Shape {
    /// The eye's centre, in dots from the box's corner.
    c: Pt,
    /// Dots per unit: half the eye's width.
    k: f64,
    /// The dot the iris is centred on.
    iris: (i32, i32),
    /// The iris's radius, in dots.
    ri: f64,
    /// Half the sigil's width in dots, or `None` for a plain pupil.
    sigil: Option<f64>,
    lit: bool,
    open: f64,
    lashes: Vec<[Pt; 3]>,
}

impl Shape {
    fn new(w: i32, h: i32, look: Look) -> Option<Shape> {
        if w < MIN.0 || h < MIN.1 {
            return None;
        }
        let (dw, dh) = (f64::from(w * 2), f64::from(h * 4));
        let ((x0, y0), (x1, y1)) = SPAN;
        let k = (dw / (x1 - x0)).min(dh / (y1 - y0));
        let c = (
            dw / 2.0 - k * (x0 + x1) / 2.0,
            dh / 2.0 - k * (y0 + y1) / 2.0,
        );
        let ri = k * IRIS;
        let (gx, gy) = (look.gaze.0.clamp(-1.0, 1.0), look.gaze.1.clamp(-1.0, 1.0));
        // on a whole dot, so the iris is the same dots wherever it looks
        let iris = (
            (c.0 + k * (REST.0 + gx * 0.30)).floor() as i32,
            (c.1 + k * (REST.1 + gy * 0.11)).floor() as i32,
        );
        let sigil = ri * SIGIL_W;
        let mut shape = Shape {
            c,
            k,
            iris,
            ri,
            sigil: (sigil >= SIGIL_MIN).then_some(sigil),
            lit: look.cast.lit,
            open: look.open.clamp(0.0, 1.0),
            lashes: Vec::new(),
        };
        if k >= DETAIL {
            let upper = LASHES.iter().map(|l| (l, shape.upper(l.0) - 0.02));
            let lower = LOWER_LASHES.iter().map(|l| (l, curve(&LOWER, l.0)));
            shape.lashes = upper
                .chain(lower)
                .map(|(&(x, half, tip), y)| [(x - half, y), (x + half, y), (x + tip.0, y + tip.1)])
                .collect();
        }
        Some(shape)
    }

    /// The upper lid's edge: it falls onto the lower one as the eye shuts.
    fn upper(&self, x: f64) -> f64 {
        let low = curve(&LOWER, x);
        low + (curve(&UPPER, x) - low) * self.open
    }

    /// The lids, the lashes, the shadow and the white at dot `(dx, dy)`.
    fn lens(&self, dx: i32, dy: i32) -> Lens {
        let x = (f64::from(dx) + 0.5 - self.c.0) / self.k;
        let y = (f64::from(dy) + 0.5 - self.c.1) / self.k;
        let dot = 1.0 / self.k;
        if self.lashes.iter().any(|l| inside(l, (x, y))) {
            return Lens::Ink(Part::Lid);
        }
        if !(-1.0..=1.0).contains(&x) {
            return Lens::Out;
        }
        let (up, low) = (self.upper(x), curve(&LOWER, x));
        if y <= up && y >= up - curve(&LID, x).max(1.2 * dot) {
            return Lens::Ink(Part::Lid);
        }
        if y > up && y < low {
            // the lid's shadow falls on the white under it
            let under = ((y - up) / 0.22).min(1.0);
            let edge = ((1.0 - x.abs()) / 0.25).min(1.0);
            let lit = dither(dx, dy, 0.15 + 0.75 * under * edge);
            // one dark dot between the white and the lids
            let apart = y - up > dot && low - y > dot;
            return Lens::In(lit && apart);
        }
        if y >= low && y <= low + (0.018f64).max(1.1 * dot) {
            return Lens::Ink(Part::Lid);
        }
        if self.k >= DETAIL && (FOLD[0].0..=FOLD[4].0).contains(&x) && y < up {
            let fold = curve(&UPPER, x) - curve(&FOLD, x);
            if (y - fold).abs() <= 0.7 * dot {
                return Lens::Ink(Part::Shade);
            }
            if y > fold && dither(dx, dy, 0.20 + 0.60 * (y - fold) / (up - fold)) {
                return Lens::Ink(Part::Shade);
            }
        }
        Lens::Out
    }

    /// The iris at `(ix, iy)` dots from its centre.
    fn iris_ink(&self, ix: i32, iy: i32) -> Iris {
        let (x, y) = (f64::from(ix), f64::from(iy));
        let r = x.hypot(y) / self.ri;
        if r > 1.0 {
            return Iris::Out;
        }
        let gap = 1.5 / self.ri;
        let ring = (0.07f64).max(1.2 / self.ri);
        if r > 1.0 - gap {
            return Iris::In(None); // the white does not touch it
        }
        if r > 1.0 - gap - ring {
            return Iris::In(Some(Part::Iris));
        }
        if self.lit {
            let Some(half) = self.sigil else {
                return Iris::In((r <= 0.45).then_some(Part::Sigil));
            };
            let p = (x.abs() / half, y / half);
            if in_sigil(p) {
                return Iris::In(Some(Part::Sigil));
            }
            // dark in the pupil and round the sigil, so it is what shines
            if p.0.hypot(p.1) < PUPIL || distance(&SIGIL, p) * half < 2.0 {
                return Iris::In(None);
            }
        } else if r < 1.3 * PUPIL {
            return Iris::In(None);
        }
        // fibres from the ring toward the pupil, each its own length; the
        // lower ones catch the light
        let turn = (y.atan2(x) / std::f64::consts::TAU + 0.5) * FIBRES;
        let long = (turn.floor() * 2.4).sin().abs();
        let on = self.k >= DETAIL && (turn.fract() - 0.5).abs() < 0.27 && r > 0.40 + 0.35 * long;
        let lit = on && y > 0.0 && r > 0.72;
        let part = if lit { Part::Iris } else { Part::Deep };
        Iris::In(dither(ix, iy, if on { 1.0 } else { 0.2 }).then_some(part))
    }
}

/// What is at a dot, the iris aside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lens {
    Out,
    Ink(Part),
    /// Between the lids: the iris, or the white, lit or not.
    In(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Iris {
    Out,
    In(Option<Part>),
}

/// The parts of a frame that only change with the size: the lids at every
/// dot, and the iris around its centre. A moving eye then costs lookups, not
/// a polygon test per dot (2.3 % of a core at 281×64 before).
struct Cache {
    key: Key,
    /// Width in dots.
    dw: i32,
    lens: Vec<Lens>,
    /// The iris's half side in dots, and its square of parts.
    r: i32,
    iris: Vec<Iris>,
}

/// Its size in cells, how open it is and whether it has the sigil.
type Key = (i32, i32, u32, bool);

impl Cache {
    fn new(shape: &Shape, key: Key) -> Cache {
        let (dw, dh) = (key.0 * 2, key.1 * 4);
        let lens = (0..dh)
            .flat_map(|y| (0..dw).map(move |x| (x, y)))
            .map(|(x, y)| shape.lens(x, y))
            .collect();
        let r = shape.ri.ceil() as i32;
        let iris = (-r..=r)
            .flat_map(|y| (-r..=r).map(move |x| (x, y)))
            .map(|(x, y)| shape.iris_ink(x, y))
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
        let white = match self.lens[(y * self.dw + x) as usize] {
            Lens::Out => return None,
            Lens::Ink(part) => return Some(part),
            Lens::In(lit) => lit.then_some(Part::White),
        };
        let (ox, oy) = (x - ix, y - iy);
        if ox.abs() > self.r || oy.abs() > self.r {
            return white;
        }
        let side = 2 * self.r + 1;
        match self.iris[((oy + self.r) * side + ox + self.r) as usize] {
            Iris::Out => white,
            Iris::In(part) => part,
        }
    }
}

thread_local! {
    /// The one eye on screen.
    static CACHE: std::cell::RefCell<Option<std::rc::Rc<Cache>>> =
        const { std::cell::RefCell::new(None) };
}

fn cached(shape: &Shape, w: i32, h: i32) -> std::rc::Rc<Cache> {
    let key = (w, h, (shape.open * 1000.0) as u32, shape.lit);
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
pub fn draw(c: &mut Canvas, (x, y, w, h): (i32, i32, i32, i32), look: Look) -> bool {
    let Some(shape) = Shape::new(w, h, look) else {
        return false;
    };
    let cache = cached(&shape, w, h);
    let spell = Spell::new(&look.cast, &shape);
    for cy in 0..h {
        for cx in 0..w {
            // A cell has one colour: where the sigil or a lid is, the rest is
            // left out, so their edges stay
            // sharp. The lid is in front.
            let all = |dx: i32, dy: i32| {
                let over = spell.as_ref().and_then(|s| s.ink(&cache, dx, dy));
                over.or_else(|| cache.ink(dx, dy, shape.iris))
            };
            let has = |part| (0..8).any(|i| all(cx * 2 + i % 2, cy * 4 + i / 2) == Some(part));
            let front = [Part::Lid, Part::Light, Part::Sigil];
            let only = front.into_iter().find(|&p| has(p));
            let cell = dots::cell(cx, cy, &Part::ALL, |dx, dy| {
                all(dx, dy).filter(|&p| only.is_none_or(|o| o == p))
            });
            if let Some((glyph, part)) = cell {
                let st = Style::default().fg(part.color());
                c.set(x + cx, y + cy, glyph, st);
            }
        }
    }
    true
}

/// A right half with its sides curved between its corners: near, straight
/// ones would show.
fn curved(corners: &[Pt; 13]) -> Vec<Pt> {
    /// The notch, the wing's tip, where the wing meets the ring, the point
    /// below and the pupil.
    const CORNERS: [usize; 5] = [0, 4, 7, 11, 12];
    const STEPS: usize = 5;
    let mut out = Vec::new();
    for ends in CORNERS.windows(2) {
        let side = &corners[ends[0]..=ends[1]];
        let last = side.len() - 1;
        for i in 0..last {
            // Catmull–Rom, which goes through every point
            let (a, d) = (side[i.saturating_sub(1)], side[(i + 2).min(last)]);
            let (b, c) = (side[i], side[i + 1]);
            let at = |t: f64, a: f64, b: f64, c: f64, d: f64| {
                let (t2, t3) = (t * t, t * t * t);
                0.5 * (2.0 * b
                    + (c - a) * t
                    + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2
                    + (3.0 * b - a - 3.0 * c + d) * t3)
            };
            out.extend((0..STEPS).map(|s| {
                let t = s as f64 / STEPS as f64;
                (at(t, a.0, b.0, c.0, d.0), at(t, a.1, b.1, c.1, d.1))
            }));
        }
    }
    out.push(corners[12]);
    out
}

/// The right half with its wings moved: 0 as they are, 1 up and together, -1
/// down past the shoulders. The tips bend more than what is by the ring.
fn posed(wings: f64) -> [Pt; 13] {
    const SHOULDER: Pt = (0.34, -0.14);
    let turn = |p: &Pt| {
        let (x, y) = (p.0 - SHOULDER.0, p.1 - SHOULDER.1);
        if x <= 0.0 || y > 0.12 {
            return *p;
        }
        let far = x.hypot(y) / 0.87;
        let angle = if wings > 0.0 {
            -wings * (0.65 * far + 0.25 * far * far)
        } else {
            -wings * (1.1 * far + 0.9 * far * far)
        };
        let (sin, cos) = angle.sin_cos();
        (
            SHOULDER.0 + x * cos - y * sin,
            SHOULDER.1 + x * sin + y * cos,
        )
    };
    CAST.each_ref().map(turn)
}

/// The right half at `k` of its flight, 0–1, and its pupil. `room`: from its
/// centre to the window's side, top and foot, all in half widths.
fn flying(k: f64, (side, top, foot): (f64, f64, f64)) -> ([Pt; 13], f64) {
    let on = |far: f64| {
        FILLS.1.map(|(x, y)| {
            let tall = if y < 0.0 { top } else { foot };
            (x * side * far, y * tall * far)
        })
    };
    let mut keys = vec![(0.0, PUPIL, posed(0.0)), (0.12, PUPIL, posed(0.7))];
    keys.extend(FLIGHT);
    keys.push((FILLS.0, 0.30 * foot, on(1.0)));
    // it leaves by every side at once, the window in its pupil
    let last = side.hypot(top.max(foot));
    keys.push((1.0, last * 1.05, on(3.2)));
    let i = keys
        .partition_point(|key| key.0 <= k)
        .clamp(1, keys.len() - 1);
    let (a, b) = (keys[i - 1], keys[i]);
    let t = ((k - a.0) / (b.0 - a.0)).clamp(0.0, 1.0);
    let mid = |a: f64, b: f64| a + (b - a) * t;
    let at = |n: usize| (mid(a.2[n].0, b.2[n].0), mid(a.2[n].1, b.2[n].1));
    // on its way out the pupil opens last, or it would cut it to pieces
    let late = if i + 1 == keys.len() { t.powf(1.5) } else { t };
    (std::array::from_fn(at), a.1 + (b.1 - a.1) * late)
}

/// `Cast`, ready to be asked dot by dot. It stays between the lids.
struct Spell {
    cast: Cast,
    sides: Option<Vec<Pt>>,
    iris: (i32, i32),
    ri: f64,
}

impl Spell {
    fn new(cast: &Cast, shape: &Shape) -> Option<Spell> {
        (*cast != Cast::default()).then(|| Spell {
            cast: *cast,
            sides: cast.wings.map(|w| curved(&posed(w))),
            iris: shape.iris,
            ri: shape.ri,
        })
    }

    fn ink(&self, cache: &Cache, dx: i32, dy: i32) -> Option<Part> {
        let (x, y) = (f64::from(dx - self.iris.0), f64::from(dy - self.iris.1));
        let (x, y) = (x / self.ri, y / self.ri);
        let r = x.hypot(y);
        if r > 1.4 || !matches!(cache.lens[(dy * cache.dw + dx) as usize], Lens::In(_)) {
            return None;
        }
        if r < self.cast.flash {
            return Some(Part::Light);
        }
        if let Some(at) = self.cast.ring.filter(|_| r < 1.0) {
            // a thin line, and rays out of it that fade, each its own length
            let turn = (y.atan2(x) / std::f64::consts::TAU + 0.5) * 44.0;
            let ray = 0.15 + 0.85 * (turn.floor() * 2.4).sin().abs();
            let out = (r - at) / ((0.08 + 0.28 * at) * ray);
            let line = (r - at).abs() < 1.1 / self.ri;
            if line || (0.0..1.0).contains(&out) && dither(dx, dy, 1.1 - out) {
                return Some(Part::Light);
            }
        }
        let (tall, wide) = self.cast.slit;
        if y.abs() < tall && x.abs() < (wide * (1.0 - (y / tall).powi(2))).max(0.5 / self.ri) {
            return Some(Part::Sigil);
        }
        let p = (x.abs() / SIGIL_W, y / SIGIL_W);
        let sides = self.sides.as_ref()?;
        (p.0.hypot(p.1) >= PUPIL && inside(sides, p)).then_some(Part::Sigil)
    }
}

/// The sigil alone, at `k` of its flight at whoever looks, over what is drawn:
/// from `at` (in cells), `half` its width in dots, until the canvas is in its
/// pupil. That and all around it are clear. Sparks run through it, others each
/// time `beat` changes.
pub fn geass(c: &mut Canvas, at: Pt, half: f64, k: f64, color: Color, beat: u32) {
    let (cx, cy) = (at.0 * 2.0, at.1 * 4.0);
    // whatever finer drawing was in a cell is covered
    let st = Style::default()
        .fg(color)
        .underline_color(Color::Reset)
        .remove_modifier(FINE);
    let light = st.fg(mix(color, palette::GEASS_LIGHT, 0.32));
    let (w, h) = (f64::from(c.width()) * 2.0, f64::from(c.height()) * 4.0);
    let room = (cx.max(w - cx) / half, cy / half, (h - cy) / half);
    let (corners, pupil) = flying(k, room);
    let sides = curved(&corners);
    let most = |of: fn(&Pt) -> f64| sides.iter().map(of).fold(f64::MIN, f64::max) * half;
    let (wide, up, down) = (most(|p| p.0), most(|p| -p.1), most(|p| p.1));
    // only the cells it can reach
    let reach = |from: f64, to: f64, per: f64, all: i32| {
        let first = (from / per).floor().clamp(0.0, f64::from(all));
        let last = (to / per).ceil().clamp(0.0, f64::from(all));
        first as i32..last as i32
    };
    // not on the first row: in a window it is the title bar
    for y in reach(cy - up, cy + down, 4.0, c.height()).skip_while(|&y| y == 0) {
        for x in reach(cx - wide, cx + wide, 2.0, c.width()) {
            let cell = dots::cell(x, y, &[()], |dx, dy| {
                let p = (f64::from(dx) + 0.5 - cx, f64::from(dy) + 0.5 - cy);
                let (x, y) = (p.0.abs() / half, p.1 / half);
                (x.hypot(y) >= pupil && inside(&sides, (x, y))).then_some(())
            });
            if let Some((glyph, ())) = cell {
                let spark = noise(x, y, beat).is_multiple_of(13);
                c.set(x, y, glyph, if spark { light } else { st });
            }
        }
    }
}

/// A number that looks random, the same for the same cell and beat.
pub fn noise(x: i32, y: i32, beat: u32) -> u32 {
    let mut n = (x as u32).wrapping_mul(0x9e37_79b1)
        ^ (y as u32).wrapping_mul(0x85eb_ca77)
        ^ beat.wrapping_mul(0xc2b2_ae3d);
    n = (n ^ (n >> 15)).wrapping_mul(0x2c1b_3c6d);
    n ^ (n >> 13)
}

/// The sigil in the eye of `w`×`h` cells: its centre in cells from the box's
/// corner, looking ahead, and half its width in dots.
pub fn sigil(w: i32, h: i32) -> Option<(Pt, f64)> {
    let s = Shape::new(w, h, Look::default())?;
    let at = (f64::from(s.iris.0) + 0.5, f64::from(s.iris.1) + 0.5);
    Some(((at.0 / 2.0, at.1 / 4.0), s.ri * SIGIL_W))
}

/// Whether the eye at `w`×`h` cells carries the sigil, not a plain pupil.
pub fn has_sigil(w: i32, h: i32) -> bool {
    Shape::new(w, h, Look::default()).is_some_and(|s| s.sigil.is_some())
}

/// Whether `(x, y)` is in the sigil: a wing, or the ring.
fn in_sigil((x, y): Pt) -> bool {
    x.hypot(y) >= PUPIL && inside(&SIGIL, (x.abs(), y))
}

/// How far `(x, y)` is from the open line `pts`.
fn distance(pts: &[Pt], (x, y): Pt) -> f64 {
    pts.windows(2)
        .map(|s| {
            let ((ax, ay), (bx, by)) = (s[0], s[1]);
            let (dx, dy) = (bx - ax, by - ay);
            let t = ((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy);
            let t = t.clamp(0.0, 1.0);
            (x - ax - t * dx).hypot(y - ay - t * dy)
        })
        .fold(f64::MAX, f64::min)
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
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;

    fn frame(w: u16, h: u16, look: Look) -> (bool, Buffer) {
        let area = Rect::new(0, 0, w, h);
        let mut buf = Buffer::empty(area);
        let drawn = draw(
            &mut Canvas::new(&mut buf, area),
            (0, 0, i32::from(w), i32::from(h)),
            look,
        );
        (drawn, buf)
    }

    fn has(buf: &Buffer, color: Color) -> bool {
        buf.content().iter().any(|c| c.fg == color)
    }

    #[test]
    fn the_sigil_needs_room_and_a_disc_takes_its_place() {
        assert!(has_sigil(60, 16));
        assert!(
            has_sigil(30, 16),
            "between the boxes of the smallest big Home"
        );
        assert!(has_sigil(23, 7) && !has_sigil(22, 7) && !has_sigil(23, 6));
        for (w, h) in [(20, 5), (60, 16)] {
            let (drawn, buf) = frame(w, h, Look::default());
            assert!(drawn);
            assert!(has(&buf, palette::GEASS) && has(&buf, palette::GEASS_GLOW));
        }
    }

    #[test]
    fn a_cell_of_the_sigil_is_only_the_sigil() {
        let shape = Shape::new(60, 16, Look::default()).unwrap();
        let cache = cached(&shape, 60, 16);
        let (_, buf) = frame(60, 16, Look::default());
        for (x, y) in (0..16).flat_map(|y| (0..60).map(move |x| (x, y))) {
            if buf[(x, y)].fg != palette::GEASS {
                continue;
            }
            let (cx, cy) = (i32::from(x), i32::from(y));
            let dots = (0..8)
                .filter(|i| {
                    let at = (cx * 2 + i % 2, cy * 4 + i / 2);
                    cache.ink(at.0, at.1, shape.iris) == Some(Part::Sigil)
                })
                .count() as u32;
            let glyph = buf[(x, y)].symbol().chars().next().unwrap() as u32;
            assert_eq!((glyph - 0x2800).count_ones(), dots);
        }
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
                ..Look::default()
            },
        )
        .1;
        let right = frame(
            60,
            16,
            Look {
                gaze: (1.0, 0.0),
                ..Look::default()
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
        assert!(red_x(&right) - red_x(&left) > 12.0);
        let lids = |b: &Buffer| -> Vec<bool> {
            let lid = palette::EYE_LID;
            b.content().iter().map(|c| c.fg == lid).collect()
        };
        assert_eq!(lids(&left), lids(&right));
    }

    #[test]
    fn a_shut_eye_shows_no_iris_and_no_white() {
        let shut = Look {
            open: 0.0,
            ..Look::default()
        };
        let (drawn, buf) = frame(60, 16, shut);
        assert!(drawn && has(&buf, palette::EYE_LID), "its lids");
        for red in [palette::GEASS, palette::GEASS_GLOW, palette::GEASS_DEEP] {
            assert!(!has(&buf, red));
        }
        assert!(!has(&buf, palette::EYE_WHITE));
    }

    #[test]
    fn the_wings_fold_up_and_beat_down() {
        let tip = |wings| {
            let far = |p: &&Pt| (p.0 - 0.34).hypot(p.1 + 0.14);
            let p = posed(wings);
            *p.iter()
                .filter(|p| p.1 < 0.6)
                .max_by(|a, b| far(a).total_cmp(&far(b)))
                .unwrap()
        };
        let (rest, up, down) = (tip(0.0), tip(1.0), tip(-1.0));
        assert!((rest.0 - 1.0).abs() < 1e-9 && (rest.1 + 0.7).abs() < 1e-9);
        assert!(up.0 < 0.5 && up.1 < rest.1, "together over it: {up:?}");
        assert!(down.1 > 0.4, "under the shoulders: {down:?}");
    }

    /// Its point is seen while its wings already leave the window.
    #[test]
    fn a_flying_geass_fills_the_window_before_it_leaves() {
        for room in [(4.4, 2.6, 3.0), (1.3, 0.9, 1.2), (9.0, 5.0, 5.5)] {
            let (side, top, foot) = room;
            let (sides, _) = flying(FILLS.0, room);
            assert!(sides[4].0 > side, "a wing out by the side");
            assert!(sides[2].1 < -0.9 * top, "its shoulder at the top");
            assert!(sides[11].1 < 0.7 * foot, "its point well inside");
            let (_, pupil) = flying(1.0, room);
            assert!(pupil > side.hypot(top.max(foot)), "all passed");
        }
    }

    #[test]
    fn a_waking_geass_stays_between_the_lids() {
        let dark = Cast {
            lit: false,
            ..Cast::default()
        };
        let look = |cast| Look {
            cast,
            ..Look::default()
        };
        let plain = frame(60, 16, look(dark)).1;
        assert!(!has(&plain, palette::GEASS), "an iris like any other");
        let cast = Cast {
            ring: Some(0.8),
            wings: Some(-1.0),
            ..dark
        };
        let lit = frame(60, 16, look(cast)).1;
        assert!(has(&lit, palette::GEASS) && has(&lit, palette::GEASS_LIGHT));
        let lids = |b: &Buffer| -> Vec<bool> {
            let lid = palette::EYE_LID;
            b.content().iter().map(|c| c.fg == lid).collect()
        };
        assert_eq!(lids(&lit), lids(&plain));
    }

    #[test]
    fn the_sigil_goes_round_the_pupil() {
        assert!(in_sigil((0.0, 0.45)), "the point below");
        assert!(in_sigil((0.80, -0.50)), "a wing");
        assert!(in_sigil((-0.80, -0.50)), "the other");
        assert!(!in_sigil((0.0, -0.30)), "open over the pupil");
        let shape = Shape::new(60, 16, Look::default()).unwrap();
        assert_eq!(shape.iris_ink(0, 0), Iris::In(None), "a dark pupil");
    }

    #[test]
    fn the_lids_meet_at_both_corners() {
        for x in [-1.0, 1.0] {
            assert_eq!(curve(&UPPER, x), curve(&LOWER, x));
        }
        for i in -9..=9 {
            let x = f64::from(i) / 10.0;
            assert!(curve(&UPPER, x) < curve(&LOWER, x), "at {x}");
        }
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
