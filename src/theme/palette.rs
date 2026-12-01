//! The `fixed` palette: purple-neon on near-black. Order matches `Role::ALL`.

use super::Roles;
use ratatui::style::Color;

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::Rgb(r, g, b)
}

pub const FIXED: Roles = Roles::new([
    rgb(0x0b, 0x04, 0x10), // bg
    rgb(0xe8, 0xdd, 0xff), // fg
    rgb(0x7a, 0x6e, 0x9e), // dim
    rgb(0xc0, 0x30, 0xff), // accent
    rgb(0x38, 0xe8, 0xff), // ok (cyan)
    rgb(0xff, 0xb0, 0x20), // warn
    rgb(0xff, 0x2e, 0x63), // critical
    rgb(0x8a, 0x2b, 0xe2), // chart_fill
]);
