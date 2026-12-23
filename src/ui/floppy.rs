//! A floppy being read, after ascii-magic's `floppy-drive-read`: the disk
//! turns, the head goes from its edge to its hub, and beside it a map of its
//! tracks fills in. Both say one thing, how much is done; a track is a share
//! of the whole, not a place on the disk.

use super::dots;
use super::kit::Canvas;
use crate::theme::{Role, Roles};
use ratatui::style::Style;
use std::f64::consts::TAU;

/// Smallest one drawn, in cells.
pub const MIN: (i32, i32) = (30, 12);
/// Turns a second.
const SPEED: f64 = 0.45;
/// A dot's height over its width.
const TALL: f64 = 1.1;
const SECTORS: i32 = 7;
/// The disk's radii, over its edge's.
const HUB: f64 = 0.16;
const INNER: f64 = 0.32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// Not read yet.
    Dark,
    Read,
    Hub,
    /// The sector that passes under the light.
    Glint,
    Head,
}

impl Part {
    const ALL: [Part; 5] = [Part::Dark, Part::Read, Part::Hub, Part::Glint, Part::Head];

    fn role(self) -> Role {
        match self {
            Part::Dark => Role::Border,
            Part::Read => Role::Info,
            Part::Hub => Role::Dim,
            Part::Glint => Role::Fg,
            Part::Head => Role::Highlight,
        }
    }
}

/// The disk's part at `(x, y)` dots from its centre, `r` dots its radius.
fn disk(x: f64, y: f64, r: f64, done: f64, turn: f64) -> Option<Part> {
    let d = x.hypot(y) / r;
    let track = 1.0 - done * (1.0 - INNER);
    // the head's arm, from the left edge to its track
    if x < 0.0 && d >= track - 0.02 && d <= 1.12 && y.abs() < 4.0 {
        // apart from the tracks: a cell has one colour
        return (y.abs() < 2.2).then_some(Part::Head);
    }
    if d > 1.0 || d < HUB {
        return None;
    }
    let angle = (y.atan2(x) / TAU - turn).rem_euclid(1.0);
    if d < INNER {
        // the hub's notch tells that it turns
        let notch = angle < 0.10 && d > HUB + 0.05;
        return (d > INNER - 0.05 || d < HUB + 0.05 || notch).then_some(Part::Hub);
    }
    // grooves: two dots lit, one dark
    if ((1.0 - d) * r) as i32 % 3 == 2 {
        return None;
    }
    let read = d >= track;
    Some(match () {
        _ if read && angle < 0.07 => Part::Glint,
        _ if read => Part::Read,
        _ => Part::Dark,
    })
}

/// Draws it in the `w`×`h` box at `(x, y)`: `done` of it read (0–1, `None`
/// when nobody knows), at clock time `t`. False when it does not fit.
pub fn draw(
    c: &mut Canvas,
    (x, y, w, h): (i32, i32, i32, i32),
    roles: Roles,
    done: Option<f64>,
    t: f64,
) -> bool {
    if w < MIN.0 || h < MIN.1 {
        return false;
    }
    let done = done.unwrap_or(0.0).clamp(0.0, 1.0);
    // the map beside the disk, or under it
    let beside = w >= 64;
    let rows = if beside {
        SECTORS
    } else {
        SECTORS.min(h - 9).min(4)
    };
    let dh = if beside { h } else { h - rows - 1 }.min(26);
    let dw = (dh * 2).min(w);
    let gap = 4;
    let tracks = if beside { w - dw - gap - 2 } else { w - 4 }.min(40);
    let (dx, dy, mx, my) = if beside {
        let left = x + (w - dw - gap - tracks) / 2;
        let top = y + (h - dh) / 2;
        (left, top, left + dw + gap, y + (h - rows) / 2)
    } else {
        let top = y + (h - dh - 1 - rows) / 2;
        (x + (w - dw) / 2, top, x + (w - tracks) / 2, top + dh + 1)
    };

    let st = |r: Role| Style::default().fg(roles.get(r));
    let (cx, cy) = (f64::from(dw), f64::from(dh * 2));
    let r = (cx / 1.12).min(cy * TALL) - 0.5;
    let turn = (t * SPEED).fract();
    for (i, j) in (0..dh).flat_map(|j| (0..dw).map(move |i| (i, j))) {
        let cell = dots::cell(i, j, &Part::ALL, |px, py| {
            // a dot is a little taller than wide in the window's font
            let (px, py) = (f64::from(px) + 0.5 - cx, f64::from(py) + 0.5 - cy);
            let py = py * TALL;
            disk(px, py, r, done, turn)
        });
        if let Some((glyph, part)) = cell {
            c.set(dx + i, dy + j, glyph, st(part.role()));
        }
    }

    // track by track, each from its first sector to its last
    let at = (done * f64::from(tracks * rows)) as i32;
    for (k, s) in (0..tracks).flat_map(|k| (0..rows).map(move |s| (k, s))) {
        let n = k * rows + s;
        let (ch, role) = match () {
            _ if n < at => ('●', Role::Info),
            _ if n == at => ('•', Role::Highlight),
            _ => ('·', Role::Off),
        };
        c.set(mx + k, my + s, ch, st(role));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::palette::FIXED;
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;

    fn shot(w: u16, h: u16, done: Option<f64>, t: f64) -> (bool, Buffer) {
        let area = Rect::new(0, 0, w, h);
        let mut buf = Buffer::empty(area);
        let all = (0, 0, i32::from(w), i32::from(h));
        let drawn = draw(&mut Canvas::new(&mut buf, area), all, FIXED, done, t);
        (drawn, buf)
    }

    fn read(buf: &Buffer) -> usize {
        let dots = buf.content().iter().filter(|c| c.symbol() == "●");
        dots.count()
    }

    #[test]
    fn the_map_fills_with_what_is_done() {
        for (w, h) in [(46, 16), (30, 12), (120, 40)] {
            let all = read(&shot(w, h, Some(1.0), 0.0).1);
            let half = read(&shot(w, h, Some(0.5), 0.0).1);
            assert!(all > 60 && half.abs_diff(all / 2) <= 1, "{all} {half}");
            assert_eq!(read(&shot(w, h, None, 0.0).1), 0);
        }
    }

    #[test]
    fn it_turns() {
        let at = |t| shot(46, 16, Some(0.5), t).1;
        assert_eq!(at(1.0), at(1.0));
        assert_ne!(at(1.0), at(1.1));
    }

    #[test]
    fn too_small_draws_nothing() {
        let (drawn, buf) = shot(29, 20, Some(0.5), 0.0);
        assert!(!drawn);
        assert_eq!(buf, Buffer::empty(buf.area));
    }
}
