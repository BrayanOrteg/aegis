//! A cat asleep on a cushion, for the calendar's spare corner. Drawn from
//! shapes (ellipses, triangles, a thick curve) sampled on braille dots, eight
//! to a cell, so it scales with the room and moves by less than a cell.
//!
//! It breathes, flicks an ear and the tip of its tail now and then, and lets
//! out a `z` as it goes. `t` is the only input: the same second, the same cat.

use super::kit::Canvas;
use crate::theme::{Role, Roles, palette};
use ratatui::style::{Color, Style};

/// The drawing's own space, in dots at scale 1 (40×14 cells).
const W: f64 = 80.0;
const H: f64 = 55.0;
/// Where the cat meets the cushion: a cell's edge at every scale, so the two
/// colours never share a cell.
const FLOOR: f64 = 48.0;
/// Scales on offer, largest first; smaller than the last the face is lost.
const SCALES: [f64; 4] = [1.5, 1.25, 1.0, 0.75];
/// Frames a second it needs: it is asleep.
pub const FPS: u32 = 8;

type Pt = (f64, f64);

/// What a dot belongs to. The cat is an orange cat under every theme; only
/// the cushion (and the `z`s) take the theme's colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// Head and tail.
    Fur,
    /// The body behind them, a deeper orange.
    Coat,
    Cushion,
}

impl Part {
    const ALL: [Part; 3] = [Part::Fur, Part::Coat, Part::Cushion];

    fn color(self, roles: Roles) -> Color {
        match self {
            Part::Fur => palette::CAT_FUR,
            Part::Coat => palette::CAT_COAT,
            Part::Cushion => roles.get(Role::Info),
        }
    }
}

/// Cells taken at `scale`.
fn cells(scale: f64) -> (i32, i32) {
    (
        (W * scale / 2.0).ceil() as i32,
        (H * scale / 4.0).ceil() as i32,
    )
}

/// The largest cat that fits in `w`×`h` cells.
pub fn fit(w: i32, h: i32) -> Option<f64> {
    SCALES.into_iter().find(|&s| {
        let (cw, ch) = cells(s);
        cw <= w && ch <= h
    })
}

/// Draw it centred on the floor of the `w`×`h` box at `(x, y)`. False, and
/// nothing drawn, when there is no room.
pub fn draw(c: &mut Canvas, (x, y, w, h): (i32, i32, i32, i32), t: f64, roles: Roles) -> bool {
    let Some(scale) = fit(w, h) else {
        return false;
    };
    let (cw, ch) = cells(scale);
    let (x, y) = (x + (w - cw) / 2, y + h - ch);
    let st = |r: Role| Style::default().fg(roles.get(r));
    let pose = Pose::at(t, scale);
    for cy in 0..ch {
        for cx in 0..cw {
            if let Some((glyph, part)) = pose.cell(cx, cy, scale) {
                c.set(
                    x + cx,
                    y + cy,
                    glyph,
                    Style::default().fg(part.color(roles)),
                );
            }
        }
    }
    for (p, glyph, role) in snores(t) {
        let (zx, zy) = (p.0 * scale / 2.0, p.1 * scale / 4.0);
        c.set(x + zx as i32, y + zy as i32, glyph, st(role));
    }
    true
}

/// Three `z`s, evenly spaced, drifting up from the head and fading.
fn snores(t: f64) -> impl Iterator<Item = (Pt, char, Role)> {
    const LIFE: f64 = 6.0;
    (0..3).map(move |i| {
        let k = (t / LIFE + f64::from(i) / 3.0).rem_euclid(1.0);
        let sway = (k * 9.0 + f64::from(i)).sin() * 1.6;
        let at = (33.0 + 13.0 * k + sway, 19.0 * (1.0 - k));
        let (glyph, role) = match k {
            k if k < 0.35 => ('z', Role::Info),
            k if k < 0.75 => ('Z', Role::Info),
            _ => ('Z', Role::Off),
        };
        (at, glyph, role)
    })
}

/// A short twitch every `period` seconds: 0 at rest, up to 1.
fn twitch(t: f64, period: f64, len: f64) -> f64 {
    let k = (t.rem_euclid(period) - (period - len)) / len;
    if k <= 0.0 {
        0.0
    } else {
        (k * std::f64::consts::TAU).sin().abs()
    }
}

#[derive(Clone, Copy)]
struct Pose {
    /// 0 breathed out, 1 breathed in.
    breath: f64,
    ear: f64,
    tail: f64,
    /// Half the width of a drawn line, never thinner than a dot.
    line: f64,
}

impl Pose {
    fn at(t: f64, scale: f64) -> Pose {
        Pose {
            breath: 0.5 - 0.5 * (t * std::f64::consts::TAU / 4.2).cos(),
            ear: twitch(t, 11.0, 0.7),
            tail: twitch(t, 7.0, 1.8),
            line: 0.6 * (1.0 / scale).max(1.0),
        }
    }

    /// One braille cell, in the colour most of its dots ask for.
    fn cell(&self, cx: i32, cy: i32, scale: f64) -> Option<(char, Part)> {
        /// Braille bit of each dot, by row then column.
        const BITS: [[u32; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];
        let mut bits = 0;
        let mut votes = [0u8; 3];
        for (j, row) in BITS.iter().enumerate() {
            for (i, bit) in row.iter().enumerate() {
                let (dx, dy) = (cx * 2 + i as i32, cy * 4 + j as i32);
                let p = ((f64::from(dx) + 0.5) / scale, (f64::from(dy) + 0.5) / scale);
                let Some(part) = self.ink(p, (dx + dy) % 2 == 0) else {
                    continue;
                };
                bits |= bit;
                votes[part as usize] += 1;
            }
        }
        if bits == 0 {
            return None;
        }
        let part = Part::ALL.into_iter().max_by_key(|&p| votes[p as usize])?;
        Some((char::from_u32(0x2800 + bits)?, part))
    }

    /// What is at `p`, front to back. Each part in front keeps a thin empty
    /// rim, which is what tells it apart from the one behind.
    fn ink(&self, p: Pt, checker: bool) -> Option<Part> {
        const RIM: f64 = 1.5;
        if p.1 < 12.0 {
            return None; // only the `z`s get this high
        }
        if p.1 >= FLOOR {
            // The cushion, half the dots, so it reads as soft.
            let on = checker && ellipse(p, (40.0, FLOOR + 2.5), (39.0, 3.4)) <= 0.0;
            return on.then_some(Part::Cushion);
        }
        let tail = if p.1 > 32.0 && p.0 > 34.0 {
            self.tail(p)
        } else {
            f64::MAX
        };
        if tail <= 0.0 {
            return Some(Part::Fur);
        }
        if tail < RIM {
            return None;
        }
        let head = if p.0 < 40.0 { self.head(p) } else { f64::MAX };
        if head <= 0.0 {
            return (!self.face(p)).then_some(Part::Fur);
        }
        if head < RIM {
            return None;
        }
        // (the tail's far end hides the rump under it)
        let under_tail = p.0 > 66.0 && p.1 > 44.0;
        if !under_tail && self.body(p) <= 0.0 {
            return (!self.coat(p)).then_some(Part::Coat);
        }
        None
    }

    fn body(&self, p: Pt) -> f64 {
        let ry = 27.0 + 2.2 * self.breath;
        ellipse(p, (46.0, FLOOR), (29.0, ry))
    }

    /// Lines left out of the coat: the thigh, and stripes down the back.
    fn coat(&self, p: Pt) -> bool {
        let thigh = (dist(p, (61.0, 43.0)) - 11.0).abs() < self.line && p.0 < 62.0 && p.1 < 45.0;
        let (dx, dy) = (
            (p.0 - 46.0) / 29.0,
            (FLOOR - p.1) / (27.0 + 2.2 * self.breath),
        );
        let r = len(dx, dy);
        // Each stripe starts at the spine and thins to a point.
        let stripe = r > 0.78 && {
            let a = dy.atan2(dx);
            [0.92, 1.14, 1.36, 1.58]
                .iter()
                .any(|s| (a - s).abs() < 0.2 * (r - 0.78))
        };
        thigh || stripe
    }

    fn head_at(&self) -> Pt {
        (21.0, 37.6 - 0.7 * self.breath)
    }

    fn head(&self, p: Pt) -> f64 {
        let (hx, hy) = self.head_at();
        let e = self.ear * 3.0;
        ellipse(p, (hx, hy), (13.5, 10.0))
            .min(triangle(
                p,
                [
                    (hx - 12.3, hy - 3.5),
                    (hx - 10.5, hy - 15.5),
                    (hx - 2.0, hy - 8.5),
                ],
            ))
            .min(triangle(
                p,
                [
                    (hx + 2.0, hy - 8.5),
                    (hx + 10.5 + e, hy - 15.5 + e),
                    (hx + 12.3, hy - 3.5),
                ],
            ))
    }

    /// Closed eyes, nose and mouth: gaps in the head.
    fn face(&self, p: Pt) -> bool {
        let (hx, hy) = self.head_at();
        let arc = |c: Pt, r: f64, cut: f64| (dist(p, c) - r).abs() < self.line && p.1 > c.1 + cut;
        let nose =
            (p.0 - hx).abs() < 1.6 - (p.1 - hy - 2.2) * 0.8 && (hy + 2.2..hy + 4.0).contains(&p.1);
        arc((hx - 6.3, hy - 3.6), 4.2, 2.0)
            || arc((hx + 6.3, hy - 3.6), 4.2, 2.0)
            || nose
            // too fine for the smallest size, where it smears the face
            || (self.line < 0.7
                && (arc((hx - 1.9, hy + 4.2), 1.9, 0.3) || arc((hx + 1.9, hy + 4.2), 1.9, 0.3)))
    }

    /// From the rump round the front of the body; only the tip moves.
    fn tail(&self, p: Pt) -> f64 {
        let tip = (40.0, 42.5 - 5.0 * self.tail);
        let pts = [(74.0, 41.0), (70.5, 44.2), (62.0, 45.2), (48.0, 45.0), tip];
        pts.windows(2)
            .map(|s| segment(p, s[0], s[1]))
            .fold(f64::MAX, f64::min)
            - 2.7
    }
}

/// Plain root: `hypot` guards against overflow these sizes cannot reach, and
/// it is several times slower at ten thousand dots a frame.
fn len(x: f64, y: f64) -> f64 {
    (x * x + y * y).sqrt()
}

fn dist(a: Pt, b: Pt) -> f64 {
    len(a.0 - b.0, a.1 - b.1)
}

/// About how far `p` is outside the ellipse (negative inside).
fn ellipse(p: Pt, c: Pt, r: Pt) -> f64 {
    (len((p.0 - c.0) / r.0, (p.1 - c.1) / r.1) - 1.0) * r.0.min(r.1)
}

fn segment(p: Pt, a: Pt, b: Pt) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let k = ((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy).max(1e-9);
    let k = k.clamp(0.0, 1.0);
    dist(p, (a.0 + k * dx, a.1 + k * dy))
}

/// Distance outside the triangle; -1 inside.
fn triangle(p: Pt, v: [Pt; 3]) -> f64 {
    let side = |a: Pt, b: Pt| (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
    let s = [side(v[0], v[1]), side(v[1], v[2]), side(v[2], v[0])];
    if s.iter().all(|&k| k >= 0.0) || s.iter().all(|&k| k <= 0.0) {
        return -1.0;
    }
    segment(p, v[0], v[1])
        .min(segment(p, v[1], v[2]))
        .min(segment(p, v[2], v[0]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::palette::FIXED;
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;

    fn frame(w: u16, h: u16, t: f64) -> (bool, Buffer) {
        let area = Rect::new(0, 0, w, h);
        let mut buf = Buffer::empty(area);
        let drawn = draw(
            &mut Canvas::new(&mut buf, area),
            (0, 0, i32::from(w), i32::from(h)),
            t,
            FIXED,
        );
        (drawn, buf)
    }

    #[test]
    fn it_takes_the_largest_size_that_fits_and_hides_without_room() {
        assert_eq!(fit(146, 40), Some(1.5));
        assert_eq!(fit(44, 14), Some(1.0));
        assert_eq!(fit(30, 11), Some(0.75));
        assert_eq!(fit(29, 40), None);
        assert_eq!(fit(146, 10), None);
        let (drawn, buf) = frame(29, 40, 0.0);
        assert!(!drawn);
        assert_eq!(buf, Buffer::empty(buf.area));
    }

    #[test]
    fn it_breathes_and_the_same_second_is_the_same_cat() {
        assert_eq!(frame(44, 14, 3.0), frame(44, 14, 3.0));
        assert_ne!(
            Pose::at(0.0, 1.0).breath,
            Pose::at(2.1, 1.0).breath,
            "in and out"
        );
        assert_ne!(frame(44, 14, 0.0).1, frame(44, 14, 2.1).1);
    }

    #[test]
    fn the_cat_is_orange_under_any_theme() {
        let mut other = FIXED;
        for r in Role::ALL {
            other.set(r, FIXED.get(Role::Ok));
        }
        assert_eq!(Part::Fur.color(other), palette::CAT_FUR);
        assert_eq!(Part::Coat.color(other), palette::CAT_COAT);
        assert_eq!(Part::Cushion.color(other), FIXED.get(Role::Ok));
    }

    #[test]
    fn twitches_are_rare() {
        assert_eq!(twitch(1.0, 11.0, 0.7), 0.0);
        assert!(twitch(10.5, 11.0, 0.7) > 0.5);
    }
}
