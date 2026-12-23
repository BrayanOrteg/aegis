//! Home's ring: the last ten minutes of each screen, bent around the eye. A
//! quarter each, drawn the way its screen draws: dots, a line, lamps and
//! blocks. A small planet by each quarter fills with what it measures now.
//!
//! One function of a point (`Ring::at`) says what is there. A terminal samples
//! it on braille dots; the window, on its own pixels, for the cells that hold
//! `MARK` (`current`).
//!
//! Lengths are in the units it was designed in, 20 to a row at `scale` 1;
//! angles in degrees, clockwise from the right.

use super::kit::Canvas;
use super::scope::{self, FINE};
use super::{dots, scope::smooth};
use crate::theme::color::{from_bits, mix};
use crate::theme::palette::channels;
use ratatui::style::{Color, Modifier, Style};
use std::cell::RefCell;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

/// The glyph of the cells the window samples by itself.
pub const MARK: char = '◌';
/// The cells the red light around the eye falls on, for the window.
pub const GLOW: Modifier = Modifier::SLOW_BLINK;

/// The graphs' foot, their height, and the orbit of the planets.
const FOOT: f64 = 236.0;
const TALL: f64 = 72.0;
const ORBIT: f64 = FOOT + 84.0;
const PLANET: f64 = 11.0;
/// Its whole radius, a chosen planet included.
const REACH: f64 = ORBIT + 17.0;
const UNIT: f64 = 20.0;
/// Where each quarter begins, how wide it is, and its planet's angle.
const FROM: [f64; 4] = [184.0, 274.0, 94.0, 4.0];
const WIDE: f64 = 82.0;
const PLANETS: [f64; 4] = [222.0, 318.0, 138.0, 42.0];
/// Rows of dots and of lamps, and the pieces of a line.
const DOTS: f64 = 7.0;
const LAMPS: f64 = 12.0;
/// The squares behind the line: a quarter of the load by a minute.
const GRID: (f64, f64) = (10.0, 4.0);
const PIECES: usize = 240;

/// Oldest first: a height, 0–1, and its colour.
pub type Values = Vec<Option<(f64, Color)>>;

#[derive(Clone, Debug)]
pub enum Graph {
    Dots(Values),
    Line(Values),
    Lamps(Values),
    /// Shares of the whole, the largest first; the last one is what is free.
    Blocks(Vec<f64>, Color),
}

#[derive(Clone, Debug)]
pub struct Quarter {
    pub graph: Graph,
    /// What the planet holds, 0–1, and its colour.
    pub level: Option<f64>,
    pub ink: Color,
    /// How chosen it is, 0–1: the others are dimmed.
    pub lit: f64,
    /// How much of it has opened, 0–1, and how red it still is.
    pub open: f64,
    pub red: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct Colors {
    pub ground: Color,
    pub off: Color,
    pub orbit: Color,
    pub accent: Color,
    pub red: Color,
}

/// Where a ring is, in cells.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    pub x: f64,
    pub y: f64,
    pub scale: f64,
}

/// How many times taller than wide a cell is.
fn ratio() -> f64 {
    if scope::in_window() { 20.0 / 9.0 } else { 2.0 }
}

impl Place {
    /// The largest that fits in `rows` rows, up to a scale of `most`.
    pub fn fit((x, y): (f64, f64), rows: f64, most: f64) -> Place {
        let scale = (rows / 2.0 * UNIT / REACH).min(most);
        Place { x, y, scale }
    }

    /// Rows from the centre to the graphs' foot.
    pub fn inner(self) -> f64 {
        FOOT * self.scale / UNIT
    }

    /// A width in rows as columns.
    pub fn columns(self, rows: f64) -> f64 {
        rows * ratio()
    }

    /// The centre of a quarter's planet, in cells, and its half width. It is in
    /// the middle of a row, beside its name.
    pub fn planet(self, i: usize) -> ((f64, f64), f64) {
        let (a, r) = (PLANETS[i].to_radians(), ORBIT * self.scale / UNIT);
        let y = (self.y + r * a.sin()).floor() + 0.5;
        let at = (self.x + r * a.cos() * ratio(), y);
        (at, (PLANET + 6.0) * self.scale / UNIT * ratio())
    }

    /// From the centre, in the ring's units.
    fn local(self, x: f64, y: f64) -> (f64, f64) {
        let k = UNIT / self.scale;
        ((x - self.x) / ratio() * k, (y - self.y) * k)
    }

    /// Whether the eye's red light reaches a cell.
    pub fn lights(self, x: i32, y: i32) -> bool {
        let (x, y) = self.local(f64::from(x) + 0.5, f64::from(y) + 0.5);
        glow(x, y) > 0.004
    }

    /// The quarter at a point, if it is on the ring.
    pub fn hit(self, x: f64, y: f64) -> Option<usize> {
        let (x, y) = self.local(x, y);
        let on = (FOOT - 17.0..=REACH).contains(&x.hypot(y));
        on.then(|| quarter(x, y))
    }
}

fn quarter(x: f64, y: f64) -> usize {
    usize::from(x >= 0.0) + 2 * usize::from(y >= 0.0)
}

type Paint = [f32; 3];

fn paint(c: Color) -> Paint {
    let (r, g, b) = channels(c);
    [r, g, b].map(f32::from)
}

/// What is at a point: a colour, and how much of the point it covers.
#[derive(Clone, Copy, Default)]
struct Spot {
    c: Paint,
    a: f32,
}

impl Spot {
    /// A colour over what there is.
    fn put(&mut self, a: f64, c: impl FnOnce() -> Color) {
        let a = a.clamp(0.0, 1.0) as f32;
        if a <= 0.0 {
            return;
        }
        let all = a + self.a * (1.0 - a);
        let new = paint(c());
        for (old, new) in self.c.iter_mut().zip(new) {
            *old = (new * a + *old * self.a * (1.0 - a)) / all;
        }
        self.a = all;
    }
}

/// A ring ready to be asked about any of its points.
#[derive(Debug)]
pub struct Ring {
    place: Place,
    quarters: [Quarter; 4],
    colors: Colors,
    /// The line's heights at its `PIECES` ends.
    line: Vec<Option<f64>>,
    /// The planets, from the centre.
    planets: [(f64, f64); 4],
    /// Changes with what each quarter shows, and with how it looks whatever
    /// it shows.
    marks: [u64; 4],
    looks: [u64; 4],
    /// The cells, once worked out: most frames only move the eye.
    cells: Vec<(i32, i32, char, Color)>,
    size: (i32, i32),
}

impl Ring {
    pub fn new(place: Place, quarters: [Quarter; 4], colors: Colors) -> Ring {
        let line = quarters.iter().find_map(|q| match &q.graph {
            Graph::Line(v) => Some(curved(v)),
            _ => None,
        });
        let marks =
            std::array::from_fn(|i| hashed(&format!("{place:?}{:?}{colors:?}", quarters[i])));
        let looks = quarters.each_ref().map(|q| {
            let q = (q.lit, q.open, q.red);
            hashed(&format!("{place:?}{q:?}{colors:?}"))
        });
        Ring {
            place,
            quarters,
            colors,
            line: line.unwrap_or_default(),
            planets: std::array::from_fn(|i| {
                let ((x, y), _) = place.planet(i);
                place.local(x, y)
            }),
            marks,
            looks,
            cells: Vec::new(),
            size: (0, 0),
        }
    }

    /// The colour at a point, in cells, and how much of it is covered.
    /// `pixel` is the side of what is asked about, in rows.
    ///
    /// The window asks for each pixel: a colour is only worked out where it
    /// covers something.
    pub fn at(&self, x: f64, y: f64, pixel: f64) -> Option<((u8, u8, u8), f32)> {
        let (x, y) = self.place.local(x, y);
        let d = (x * x + y * y).sqrt();
        if !(FOOT - 18.0..=REACH + 1.0).contains(&d) {
            return None;
        }
        let px = pixel * UNIT / self.place.scale;
        let i = quarter(x, y);
        let q = &self.quarters[i];
        let colors = &self.colors;
        let mut spot = Spot::default();
        // how much of the point is inside, from its distance to the edge
        let cover = |inside: f64| inside / px + 0.5;
        let a = y.atan2(x).to_degrees().rem_euclid(360.0);
        let t = (a - FROM[i]) / WIDE;

        // two faint orbits, one inside and one for the planets
        let (dx, dy) = (x - self.planets[i].0, y - self.planets[i].1);
        let far = (dx * dx + dy * dy).sqrt();
        for (r, k) in [(FOOT - 10.0, 0.6), (ORBIT, 0.45)] {
            if (d - r).abs() < 1.0 + px && far > PLANET + 8.0 {
                let along = ((a / 2.0).fract() - 0.5) * 2f64.to_radians() * d;
                let there = cover(1.0 - along.hypot(d - r)) * q.open;
                spot.put(there, || mix(colors.ground, colors.orbit, k));
            }
        }
        if (0.0..q.open.min(1.0)).contains(&t) {
            let h = d - FOOT;
            if (-px..=TALL + 4.0 + px).contains(&h) {
                self.graph(&mut spot, q, (t, h, d), &cover);
            }
            let band = 2.0 - (h + 15.0).abs();
            spot.put(cover(band) * q.lit, || colors.accent);
        }
        if q.open >= 1.0 && far < PLANET + 7.0 {
            spot.put(cover(PLANET - far), || {
                let base = mix(colors.ground, colors.orbit, 0.25);
                mix(base, colors.accent, 0.3 * q.lit)
            });
            // it fills from its foot
            let pitch = 5.0;
            let (cx, cy) = ((dx / pitch).round() * pitch, (dy / pitch).round() * pitch);
            if cx.hypot(cy) < PLANET - 1.0 {
                // three rows of dots
                let rows = (q.level.unwrap_or(0.0) * 3.0).ceil();
                let on = cy / pitch > 1.5 - rows;
                let r = if on { 1.9 } else { 0.9 };
                spot.put(cover(r - (dx - cx).hypot(dy - cy)), || match on {
                    true => mix(q.ink, colors.red, q.red),
                    false => colors.off,
                });
            }
            let rim = 1.0 - (far - PLANET - 4.0).abs();
            spot.put(cover(rim) * q.lit, || colors.accent);
        }
        (spot.a > 0.004).then(|| {
            let [r, g, b] = spot.c.map(|v| v.round() as u8);
            ((r, g, b), spot.a)
        })
    }

    /// A quarter's colour, `k` of it over the ground: dimmed unless it is the
    /// chosen one, and red while it wakes.
    fn shade(&self, q: &Quarter, c: Color, k: f64) -> Color {
        let c = mix(self.colors.ground, c, k * (0.5 + 0.5 * q.lit));
        mix(c, self.colors.red, q.red)
    }

    fn off(&self, k: f64) -> Color {
        mix(self.colors.ground, self.colors.off, k)
    }

    /// A quarter's graph at `t` of its width, `h` over its foot and `d` from
    /// the ring's centre.
    fn graph(
        &self,
        spot: &mut Spot,
        q: &Quarter,
        (t, h, d): (f64, f64, f64),
        cover: &impl Fn(f64) -> f64,
    ) {
        let long = WIDE.to_radians() * d;
        // the column a point is in, and how far it is from its middle
        let column = |n: usize| {
            let k = (t * n as f64).floor();
            (k as usize, (t * n as f64 - k - 0.5) * long / n as f64)
        };
        match &q.graph {
            Graph::Dots(v) => {
                let (k, x) = column(v.len());
                let pitch = TALL / DOTS;
                let row = ((h - pitch / 2.0) / pitch).round();
                if !(0.0..DOTS).contains(&row) || k >= v.len() {
                    return;
                }
                let gone = x.hypot(h - pitch * (row + 0.5));
                let (part, c) = v[k].map_or((0.0, q.ink), |(v, c)| (v * DOTS - row, c));
                let part = part.clamp(0.0, 1.0);
                if part > 0.0 {
                    let there = cover(1.0 + 3.0 * part - gone);
                    spot.put(there, || self.shade(q, c, 1.0));
                } else {
                    spot.put(cover(1.0 - gone), || self.off(0.85));
                }
            }
            Graph::Line(_) => {
                self.grid(spot, q, (t, h, long), cover);
                self.trace(spot, q, (t, h, long), cover);
            }
            Graph::Lamps(v) => {
                let (k, x) = column(v.len());
                let pitch = TALL / LAMPS;
                let row = (h / pitch).floor();
                if !(0.0..LAMPS).contains(&row) || k >= v.len() {
                    return;
                }
                let side = long / v.len() as f64 / 2.0 - 1.0 - x.abs();
                let up = pitch / 2.0 - 0.8 - (h - pitch * (row + 0.5)).abs();
                spot.put(cover(side.min(up)), || match v[k] {
                    Some((v, c)) if row < v * LAMPS => {
                        let tip = row + 1.0 >= v * LAMPS;
                        let k = if tip { 1.0 } else { 0.5 + 0.3 * row / LAMPS };
                        self.shade(q, c, k)
                    }
                    _ => self.off(0.22 + 0.13 * q.lit),
                });
            }
            Graph::Blocks(shares, c) => {
                let mut from = 0.0;
                for (k, share) in shares.iter().enumerate() {
                    let to = from + share;
                    if t < to {
                        let side = ((t - from).min(to - t)) * long - 1.6;
                        let there = cover(side.min(h).min(TALL - h));
                        spot.put(there, || match k + 1 == shares.len() {
                            true => self.off(0.3 + 0.3 * q.lit),
                            false => self.shade(q, *c, (0.9 - 0.12 * k as f64).max(0.2)),
                        });
                        break;
                    }
                    from = to;
                }
            }
        }
    }

    /// The scope's grid behind the line: all the room it may take, as the
    /// other graphs show theirs.
    fn grid(
        &self,
        spot: &mut Spot,
        q: &Quarter,
        (t, h, long): (f64, f64, f64),
        cover: &impl Fn(f64) -> f64,
    ) {
        let inside = (h.min(TALL - h)).min(t.min(1.0 - t) * long);
        // under a terminal's line it would only make it fat
        if scope::in_window() {
            let there = 0.3 * cover(inside + 0.5).clamp(0.0, 1.0);
            spot.put(there, || self.off(0.4 + 0.3 * q.lit));
        }
        let (wide, tall) = (long / GRID.0, TALL / GRID.1);
        let (x, y) = (t * long / wide, h / tall);
        let gone = ((x - x.round()).abs() * wide).min((y - y.round()).abs() * tall);
        let there = cover((0.5 - gone).min(inside + 0.5));
        spot.put(there, || self.off(0.45 + 0.25 * q.lit));
    }

    /// The line, the ground under it and the dot where it is now. `long` is
    /// the quarter's width at this height.
    fn trace(
        &self,
        spot: &mut Spot,
        q: &Quarter,
        (t, h, long): (f64, f64, f64),
        cover: &impl Fn(f64) -> f64,
    ) {
        let at = |i: i32| {
            let i = usize::try_from(i).ok()?;
            self.line.get(i).copied().flatten().map(|v| v * TALL)
        };
        let ink = || self.shade(q, q.ink, 1.0);
        let place = t * PIECES as f64;
        let (i, f) = (place.floor() as i32, place.fract());
        if let (Some(a), Some(b)) = (at(i), at(i + 1)) {
            let top = a + (b - a) * f;
            if h >= 0.0 && top > 0.5 {
                let k = 0.05 + 0.35 * (h / top).min(1.0);
                spot.put(k * cover(top - h).min(1.0), ink);
            }
        }
        // the pieces beside this one, if the line comes near
        let around = (i - 4..=i + 5).filter_map(at);
        let (low, high) = around.fold((f64::MAX, f64::MIN), |(l, m), y| (l.min(y), m.max(y)));
        if (low - 3.0..=high + 3.0).contains(&h) {
            let step = long / PIECES as f64;
            let near = (i - 4..=i + 4).filter_map(|k| {
                let (a, b) = (at(k)?, at(k + 1)?);
                let x = (place - f64::from(k)) * step;
                let all = step * step + (b - a) * (b - a);
                let s = ((x * step + (h - a) * (b - a)) / all).clamp(0.0, 1.0);
                let (gx, gy) = (x - s * step, h - a - s * (b - a));
                Some(gx * gx + gy * gy)
            });
            let gone = near.fold(f64::MAX, f64::min).sqrt();
            spot.put(cover(1.1 - gone), ink);
        }
        if let Some(end) = at(PIECES as i32).filter(|_| t > 0.9) {
            let gone = ((1.0 - t) * long - 4.0).hypot(h - end);
            spot.put(cover(3.6 - gone), ink);
        }
    }

    /// Whether any of a cell may be on the ring.
    fn touches(&self, x: i32, y: i32) -> bool {
        let (x, y) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
        let (x, y) = self.place.local(x, y);
        let cell = 0.6 * UNIT / self.place.scale;
        (FOOT - 17.0 - cell..=REACH + cell).contains(&x.hypot(y))
    }

    /// Draws it, and leaves it where the window finds it.
    pub fn draw(mut self, c: &mut Canvas) {
        let (w, h) = (c.width(), c.height());
        let all = (1..h - 1).flat_map(|y| (0..w).map(move |x| (x, y)));
        let on: Vec<(i32, i32)> = all.filter(|&(x, y)| self.touches(x, y)).collect();
        let same = current().filter(|r| r.marks == self.marks && r.size == (w, h));
        let ring = same.unwrap_or_else(|| {
            let cell = |&at: &(i32, i32)| match scope::in_window() {
                true => Some((at.0, at.1, MARK, self.mark(at))),
                false => self.cell(at),
            };
            self.cells = on.iter().filter_map(cell).collect();
            self.size = (w, h);
            Rc::new(self)
        });
        for &(x, y, glyph, ink) in &ring.cells {
            let st = match glyph {
                MARK => Style::default().underline_color(ink).add_modifier(FINE),
                _ => Style::default().fg(ink),
            };
            c.set(x, y, glyph, st);
        }
        CURRENT.set(Some(ring));
    }

    /// Changes with what a cell shows, so that the window paints only the end
    /// of a graph when only that is new.
    fn mark(&self, (x, y): (i32, i32)) -> Color {
        // more than a cell, in the ring's units and in widths of a quarter
        const AROUND: f64 = 30.0;
        let (x, y) = self.place.local(f64::from(x) + 0.5, f64::from(y) + 0.5);
        let i = quarter(x, y);
        let q = &self.quarters[i];
        let mut h = DefaultHasher::new();
        self.looks[i].hash(&mut h);
        let planet = self.planets[i];
        if (x - planet.0).hypot(y - planet.1) < PLANET + AROUND {
            q.level.map(f64::to_bits).hash(&mut h);
            q.ink.hash(&mut h);
        }
        let t = (y.atan2(x).to_degrees().rem_euclid(360.0) - FROM[i]) / WIDE;
        let wide = AROUND / x.hypot(y) / WIDE.to_radians();
        match &q.graph {
            Graph::Dots(v) | Graph::Line(v) | Graph::Lamps(v) => {
                // the slope of a line comes from three columns away
                let n = v.len() as f64;
                let first = ((t - wide) * n - 3.0).clamp(0.0, n) as usize;
                let last = ((t + wide) * n + 4.0).clamp(0.0, n) as usize;
                for p in &v[first..last.max(first)] {
                    p.map(|(v, c)| (v.to_bits(), c)).hash(&mut h);
                }
                q.ink.hash(&mut h);
            }
            Graph::Blocks(v, c) => {
                v.iter().for_each(|v| v.to_bits().hash(&mut h));
                c.hash(&mut h);
            }
        }
        from_bits((h.finish() & 0xff_ffff) as u32 | 1)
    }

    /// A terminal's cell. It has one colour: the one that covers most.
    fn cell(&self, (x, y): (i32, i32)) -> Option<(i32, i32, char, Color)> {
        const ENOUGH: f32 = 0.35;
        let mut most = (ENOUGH, (0, 0, 0));
        let (glyph, ()) = dots::cell(x, y, &[()], |dx, dy| {
            let at = (f64::from(dx) + 0.5, f64::from(dy) + 0.5);
            let (c, a) = self.at(at.0 / 2.0, at.1 / 4.0, 0.16)?;
            if a > most.0 {
                most = (a, c);
            }
            (a > ENOUGH).then_some(())
        })?;
        let (r, g, b) = most.1;
        let bits = u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b);
        Some((x, y, glyph, from_bits(bits)))
    }

    /// How much of the eye's red light falls on a point, 0–1.
    pub fn glow(&self, x: f64, y: f64) -> f32 {
        let (x, y) = self.place.local(x, y);
        glow(x, y)
    }
}

fn glow(x: f64, y: f64) -> f32 {
    let far = (x * x + y * y * 1.4) / (300.0 * 300.0);
    let k = (1.0 - far).max(0.0) as f32;
    0.13 * k * k
}

thread_local! {
    static CURRENT: RefCell<Option<Rc<Ring>>> = const { RefCell::new(None) };
}

/// The last ring drawn, for the window that paints its cells.
pub fn current() -> Option<Rc<Ring>> {
    CURRENT.with_borrow(Clone::clone)
}

fn hashed(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// The heights of a smooth line through the middles of its columns.
fn curved(v: &Values) -> Vec<Option<f64>> {
    let at = |i: i32| {
        let last = v.len() as i32 - 1;
        // flat from the first middle back and from the last one on
        let i = if i == -1 {
            0
        } else if i == last + 1 {
            last
        } else {
            i
        };
        let p = usize::try_from(i).ok().and_then(|i| v.get(i).copied()?);
        p.map(|p| p.0 as f32)
    };
    (0..=PIECES)
        .map(|k| {
            let x = k as f64 / PIECES as f64 * v.len() as f64 - 0.5;
            let i = x.floor() as i32;
            let p: [Option<f32>; 6] = std::array::from_fn(|n| at(i - 2 + n as i32));
            smooth(&p, ((x - f64::from(i)) as f32 + 0.5) / 2.0).map(f64::from)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{Role, palette};

    fn ring(open: f64) -> Ring {
        let c = palette::FIXED.get(Role::Ok);
        let v = |n| vec![Some((0.5, c)); n];
        let quarter = |graph, lit| Quarter {
            graph,
            level: Some(0.5),
            ink: c,
            lit,
            open,
            red: 0.0,
        };
        let colors = Colors {
            ground: palette::FIXED.get(Role::Bg),
            off: palette::FIXED.get(Role::Off),
            orbit: palette::FIXED.get(Role::Dim),
            accent: palette::FIXED.get(Role::Accent),
            red: palette::GEASS,
        };
        let quarters = [
            quarter(Graph::Dots(v(24)), 1.0),
            quarter(Graph::Line(v(60)), 0.0),
            quarter(Graph::Lamps(v(28)), 0.0),
            quarter(Graph::Blocks(vec![0.6, 0.4], c), 0.0),
        ];
        Ring::new(Place::fit((56.0, 17.5), 33.0, 1.2), quarters, colors)
    }

    #[test]
    fn it_fits_in_its_rows_and_leaves_its_middle_to_the_eye() {
        let r = ring(1.0);
        let ink = |x: f64, y: f64| r.at(x, y, 0.05).is_some();
        assert!(!ink(56.0, 17.5));
        for i in 0..1120 {
            let x = f64::from(i) / 10.0;
            assert!(!ink(x, 0.9) && !ink(x, 34.1), "{x}");
        }
    }

    #[test]
    fn each_quarter_is_hit_where_it_is() {
        let p = ring(1.0).place;
        for i in 0..4 {
            let ((x, y), _) = p.planet(i);
            assert_eq!(p.hit(x, y), Some(i));
        }
        assert_eq!(p.hit(p.x, p.y), None);
    }

    #[test]
    fn a_shut_ring_has_nothing() {
        let r = ring(0.0);
        for i in 0..112 {
            for k in 0..35 {
                assert!(r.at(f64::from(i), f64::from(k), 0.05).is_none());
            }
        }
    }

    /// New data at the end of a graph is not all of it painted again.
    #[test]
    fn a_mark_changes_only_where_its_cell_does() {
        let (a, mut b) = (ring(1.0), ring(1.0));
        let Graph::Lamps(v) = &mut b.quarters[2].graph else {
            panic!("the lamps")
        };
        v[27] = Some((0.9, palette::FIXED.get(Role::Warn)));
        let mut changed = 0;
        let all = (1..34).flat_map(|y| (0..112).map(move |x| (x, y)));
        for at in all.filter(|&(x, y)| a.touches(x, y)) {
            if a.mark(at) != b.mark(at) {
                changed += 1;
                continue;
            }
            for (i, k) in (0..9).flat_map(|k| (0..20).map(move |i| (i, k))) {
                let x = f64::from(at.0) + (f64::from(k) + 0.5) / 9.0;
                let y = f64::from(at.1) + (f64::from(i) + 0.5) / 20.0;
                assert_eq!(a.at(x, y, 0.05), b.at(x, y, 0.05), "{at:?}");
            }
        }
        assert!((5..120).contains(&changed), "{changed}");
    }

    #[test]
    fn a_line_keeps_its_gaps_and_its_height() {
        let c = palette::FIXED.get(Role::Ok);
        let mut v: Values = vec![Some((0.5, c)); 60];
        assert!(
            curved(&v)
                .iter()
                .all(|p| p.is_some_and(|p| (p - 0.5).abs() < 1e-6))
        );
        v[20..40].fill(None);
        assert!(curved(&v)[PIECES / 2].is_none());
    }
}
