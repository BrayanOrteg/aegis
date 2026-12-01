//! v1 modules. `energy` is the first implementer of R7 (see `live.rs`).

pub mod energy;

use crate::theme::{Role, Theme};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Flex, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Paragraph};

/// The one refusal screen. It lives here (not in a module) because the minimum
/// size is a property of the terminal, not of whichever screen is showing.
pub fn refuse(f: &mut Frame, area: Rect, theme: &Theme) {
    let roles = theme.roles();
    let style = |r: Role| Style::default().fg(roles.get(r));
    f.render_widget(Block::default(), area);
    let text = Text::from(vec![
        Line::from(Span::styled(
            format!(
                "aegis needs at least 60×16 (now {}×{})",
                area.width, area.height
            ),
            style(Role::Critical),
        )),
        Line::from(Span::styled("q quits", style(Role::Dim))),
    ]);
    let rows = Layout::vertical([Constraint::Length(2)])
        .flex(Flex::Center)
        .split(area);
    f.render_widget(Paragraph::new(text).alignment(Alignment::Center), rows[0]);
}
