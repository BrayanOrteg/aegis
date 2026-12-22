//! The `fixed` palette: aegis's purple neon on near-black, with the semantic
//! map of the ascii-magic pieces (green on, orange high, red critical, cyan
//! data, yellow lit). Order matches `Role::ALL`.

use super::Roles;
use ratatui::style::Color;

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::Rgb(r, g, b)
}

pub const FIXED: Roles = Roles::new([
    rgb(0x0b, 0x04, 0x10), // bg
    rgb(0xe8, 0xdd, 0xff), // fg
    rgb(0x7a, 0x6e, 0x9e), // dim
    rgb(0xc0, 0x30, 0xff), // accent (purple neon)
    rgb(0x3d, 0xff, 0x8a), // ok (green neon)
    rgb(0xff, 0x8a, 0x1f), // warn (orange)
    rgb(0xff, 0x2e, 0x63), // critical
    rgb(0x8a, 0x2b, 0xe2), // chart_fill
    rgb(0x38, 0xe8, 0xff), // info (cyan)
    rgb(0xff, 0xe1, 0x4d), // highlight (yellow)
    rgb(0x3b, 0x2f, 0x52), // border
    rgb(0x54, 0x47, 0x6e), // off
]);

/// A color's red, green and blue. One of the terminal's own has none: white.
pub fn channels(c: Color) -> (u8, u8, u8) {
    match c {
        Color::Rgb(r, g, b) => (r, g, b),
        _ => (0xff, 0xff, 0xff),
    }
}

/// The window's edge on Windows: the accent, dimmed.
pub const EDGE: Color = rgb(0x5a, 0x1c, 0x7a);

/// The calendar's cat: neon orange, the same in both modes. Not a role,
/// because it says nothing about the data.
pub const CAT_FUR: Color = rgb(0xff, 0xa0, 0x3a);
pub const CAT_COAT: Color = rgb(0xff, 0x6a, 0x00);

/// Home's eye: the Geass sigil and the ring of its iris, the same in both
/// modes. A red of its own: the critical role's red means something, this
/// one does not. To be tuned with the author.
pub const GEASS: Color = rgb(0xff, 0x14, 0x3c);
pub const GEASS_GLOW: Color = rgb(0xa8, 0x10, 0x30);
pub const GEASS_DEEP: Color = rgb(0x6a, 0x0c, 0x34);
/// The light that runs through the iris when the Geass wakes, and its sparks.
pub const GEASS_LIGHT: Color = rgb(0xff, 0xd6, 0xe0);
/// The rest of the eye: the fixed palette's accent and dim, kept when the
/// desktop's colours are on.
pub const EYE_LID: Color = rgb(0xc0, 0x30, 0xff);
pub const EYE_WHITE: Color = rgb(0x7a, 0x6e, 0x9e);
/// The shadow over the eye's lid.
pub const GEASS_SHADE: Color = rgb(0x5a, 0x34, 0x86);
