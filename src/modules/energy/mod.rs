pub mod calendar;
pub mod history;
pub mod live;
pub mod panel;
pub mod stats;

use crate::theme::{Role, Theme};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

/// Shared app header: `aegis · energy · <theme mode>`. The mode is on screen
/// so `c` gives immediate feedback.
pub fn header(f: &mut Frame, area: Rect, theme: &Theme) {
    let roles = theme.roles();
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(
                " aegis",
                Style::default()
                    .fg(roles.get(Role::Accent))
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(" · energy · {} ", theme.mode().label()),
                Style::default().fg(roles.get(Role::Dim)),
            ),
        ])),
        area,
    );
}
