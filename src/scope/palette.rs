//! Scope palettes: the original's 16 colors, or the dynamic theme mapped by role.
//!
//! Keys 0–15 are the piece's own (`meta.palette`); 16 and up are aegis's
//! additions (status lamp, cabinet body, accent). In `fixed` mode the scope is
//! exactly the original's colors; in `dynamic` mode every key is derived from
//! the DMS roles, so `c` switches both screens at once.

use super::tube::key;
use crate::theme::{Mode, Role, Roles, Theme};
use ratatui::style::Color;

pub const LEN: usize = 21;
/// The cabinet's body. The original paints body and labels with one key
/// (`8`); a dynamic palette needs them apart (a light label on a dark body).
pub const BODY: u8 = 19;
/// The one number to read first (TOTAL).
pub const ACCENT: u8 = 20;

pub type Palette = [Color; LEN];

const fn hex(v: u32) -> Color {
    Color::Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// `meta.palette` of phosphor-scope-xy, then aegis's five.
pub const ORIGINAL: Palette = [
    hex(0x3a3a10), // 0 afterglow, oldest
    hex(0x7a7a20), // 1 afterglow
    hex(0xc8c84a), // 2 afterglow, newest
    hex(0xbfe8ff), // 3 beam
    hex(0xffffff), // 4
    hex(0x1a3a2a), // 5 graticule
    hex(0x2e5a44), // 6
    hex(0x5a5a50), // 7 bezel shadow, panel frame
    hex(0x8a8678), // 8 cabinet, labels
    hex(0xc8c2b0), // 9 knobs, lit edge
    hex(0x2a2a28), // a bezel
    hex(0x3c3c38), // b
    hex(0x121410), // c face
    hex(0xff5a3a), // d lamp
    hex(0x5a1a10), // e
    hex(0xe6e0cc), // f displays
    hex(0x38e8ff), // 16 ok      (aegis fixed theme)
    hex(0xffb020), // 17 warn
    hex(0xff2e63), // 18 critical
    hex(0x8a8678), // 19 body = the original's 8
    hex(0xbfe8ff), // 20 accent = the beam
];

/// `a` mixed toward `b` by `k` (0 = a, 1 = b). Non-RGB colors pass through.
fn mix(a: Color, b: Color, k: f64) -> Color {
    match (a, b) {
        (Color::Rgb(r1, g1, b1), Color::Rgb(r2, g2, b2)) => {
            let m = |x: u8, y: u8| (f64::from(x) + (f64::from(y) - f64::from(x)) * k).round() as u8;
            Color::Rgb(m(r1, r2), m(g1, g2), m(b1, b2))
        }
        _ => a,
    }
}

/// Beam = accent (primary), afterglow = tertiary fading into the face,
/// graticule = dim role faded, frame = chart_fill (primary_container),
/// text = fg, accent = ok (secondary), face = bg.
pub fn from_roles(r: Roles) -> Palette {
    let (bg, fg, dim, beam) = (
        r.get(Role::Bg),
        r.get(Role::Fg),
        r.get(Role::Dim),
        r.get(Role::Accent),
    );
    let frame = r.get(Role::ChartFill);
    let mut p = ORIGINAL;
    // The original's afterglow is another hue than its beam (yellow behind
    // blue-white); tertiary plays that part here.
    let glow = r.get(Role::Warn);
    p[usize::from(key::TRAIL[0])] = mix(glow, bg, 0.72);
    p[usize::from(key::TRAIL[1])] = mix(glow, bg, 0.48);
    p[usize::from(key::TRAIL[2])] = mix(glow, bg, 0.2);
    p[usize::from(key::BEAM)] = beam;
    p[4] = fg;
    p[usize::from(key::GRATICULE)] = mix(dim, bg, 0.62);
    p[6] = mix(dim, bg, 0.45);
    p[usize::from(key::BEZEL_SHADOW)] = frame;
    p[usize::from(key::CABINET)] = mix(dim, bg, 0.25);
    p[usize::from(key::LABEL)] = dim;
    p[usize::from(key::BEZEL)] = mix(frame, bg, 0.55);
    p[11] = mix(frame, bg, 0.35);
    p[usize::from(key::FACE)] = bg;
    p[usize::from(key::LAMP)] = r.get(Role::Critical);
    p[14] = mix(r.get(Role::Critical), bg, 0.6);
    p[usize::from(key::DISPLAY)] = fg;
    p[usize::from(key::OK)] = r.get(Role::Ok);
    p[usize::from(key::WARN)] = r.get(Role::Warn);
    p[usize::from(key::CRITICAL)] = r.get(Role::Critical);
    p[usize::from(BODY)] = mix(dim, bg, 0.78);
    p[usize::from(ACCENT)] = r.get(Role::Ok);
    p
}

/// What `c` selects: the original's colors, or the theme's.
pub fn for_theme(theme: &Theme) -> Palette {
    match theme.mode() {
        Mode::Fixed => ORIGINAL,
        Mode::Dynamic => from_roles(theme.roles()),
    }
}
