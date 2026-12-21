//! The screens. `energy` is the first implementer of R7 (see `live.rs`);
//! `home` is where the tabs lead from, `sensors` shows the hardware,
//! `system` who uses it and `disk` what fills it.

pub mod disk;
pub mod energy;
pub mod home;
pub mod sensors;
pub mod system;

use crate::theme::{Role, Theme};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Flex, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Paragraph};

/// The root fill. `bg` is the *background* role: `fg(bg)` made the screen
/// background the foreground, so any span without an explicit color (the live
/// panel's labels) was drawn in the background color and vanished on a real
/// terminal. Snapshots could not see it; a screenshot did.
pub fn screen(theme: &Theme) -> Style {
    let roles = theme.roles();
    Style::default()
        .fg(roles.get(Role::Fg))
        .bg(roles.get(Role::Bg))
}

/// The one refusal screen. It lives here (not in a module) because the minimum
/// size is a property of the terminal, not of whichever screen is showing.
pub fn refuse(f: &mut Frame, area: Rect, theme: &Theme, (min_w, min_h): (u16, u16)) {
    let roles = theme.roles();
    let style = |r: Role| Style::default().fg(roles.get(r));
    f.render_widget(Block::default().style(screen(theme)), area);
    let text = Text::from(vec![
        Line::from(Span::styled(
            format!("aegis necesita al menos {min_w}×{min_h}"),
            style(Role::Critical),
        )),
        Line::from(Span::styled(
            format!("ahora {}×{} · q para salir", area.width, area.height),
            style(Role::Dim),
        )),
    ]);
    let rows = Layout::vertical([Constraint::Length(2)])
        .flex(Flex::Center)
        .split(area);
    f.render_widget(Paragraph::new(text).alignment(Alignment::Center), rows[0]);
}
