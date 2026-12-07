//! What the Windows and the Linux window share: the pixels (`surface`), the
//! settings and the remembered place (`config`). The frames around them are
//! `win` and `wayland`.

pub mod config;
pub mod surface;

use crate::app::Now;
use crate::theme::Role;
use crate::theme::palette;
use ratatui::style::Color;

/// What the icon by the clock shows: digits, their colour, and the tooltip.
pub fn status(now: Option<Now>) -> (String, Color, String) {
    let (text, tip) = match now {
        Some(n) if n.watts < 999.5 => (
            format!("{:.0}", n.watts),
            format!("aegis · {:.0} W · {}", n.watts, n.band.label()),
        ),
        Some(n) => ("999".into(), format!("aegis · {:.0} W", n.watts)),
        None => ("—".into(), "aegis · sin datos".into()),
    };
    let role = now.map_or(Role::Dim, |n| n.band.role());
    (text, palette::FIXED.get(role), tip)
}
