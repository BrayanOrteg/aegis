//! The tab bar: `0 Inicio  1 Energía  2 Sistema  3 Sensores  4 Disco`, in the
//! row under a screen's top edge. The screens draw one row lower and the app
//! lifts their edge back to the first row (`raise`), so none of them changes
//! inside. In a window the first row is the title bar, and its clicks move
//! the window: the bar must sit in the second.

use crate::screen::{Nav, Tab};
use crate::theme::{Role, Roles};
use crate::ui::kit::Canvas;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

/// Where each tab was drawn, for clicks.
pub type Hits = Vec<(Rect, Tab)>;

/// Moves the screen's first row (its top edge, title and clock) up to the
/// first row of `area`, and leaves the second row for the bar.
pub fn raise(buf: &mut Buffer, area: Rect) {
    if area.height < 2 {
        return;
    }
    for x in area.left()..area.right() {
        let cell = buf[(x, area.y + 1)].clone();
        buf[(x, area.y)] = cell;
    }
}

/// The bar in the second row of `area`, between the screen's sides. When the
/// names do not fit, only the current tab keeps its name. A tab this build
/// lacks is dimmed and has no hit.
pub fn draw(buf: &mut Buffer, area: Rect, nav: &Nav, roles: Roles) -> Hits {
    let mut hits = Hits::new();
    if area.height < 2 || area.width < 4 {
        return hits;
    }
    let row = Rect::new(area.x, area.y + 1, area.width, 1);
    let mut c = Canvas::new(buf, row);
    let w = c.width();
    let st = |r: Role| Style::default().fg(roles.get(r));
    c.fill(0, 0, w, 1, ' ', st(Role::Fg));
    c.set(0, 0, '│', st(Role::Border));
    c.set(w - 1, 0, '│', st(Role::Border));

    let full = Tab::ALL
        .iter()
        .map(|t| label(*t, true).chars().count())
        .sum::<usize>();
    let named = |t: Tab| full as i32 <= w - 4 || t == nav.tab();
    let mut x = 2;
    for t in Tab::ALL {
        let text = label(t, named(t));
        let n = text.chars().count() as i32;
        if x + n > w - 2 {
            break;
        }
        let style = if t == nav.tab() {
            st(Role::Accent).add_modifier(Modifier::BOLD | Modifier::REVERSED)
        } else if t.available() {
            st(Role::Dim)
        } else {
            st(Role::Off)
        };
        c.text(x, 0, &text, style);
        if t.available() {
            hits.push((Rect::new(row.x + x as u16, row.y, n as u16, 1), t));
        }
        x += n;
    }
    hits
}

/// ` 1 Energía `, or ` 1 ` without its name.
fn label(t: Tab, named: bool) -> String {
    if named {
        format!(" {} {} ", t.key(), t.name())
    } else {
        format!(" {} ", t.key())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::palette::FIXED;

    fn row(buf: &Buffer, y: u16) -> String {
        (0..buf.area.width)
            .map(|x| buf[(x, y)].symbol().to_string())
            .collect()
    }

    #[test]
    fn every_name_fits_from_60_columns() {
        let area = Rect::new(0, 0, 60, 3);
        let mut buf = Buffer::empty(area);
        let mut nav = Nav::new();
        nav.go(Tab::Energy);
        let hits = draw(&mut buf, area, &nav, FIXED);
        let text = row(&buf, 1);
        assert!(text.contains(" 0 Inicio "), "{text}");
        assert!(text.contains(" 4 Disco "), "{text}");
        let tabs: Vec<Tab> = hits.iter().map(|h| h.1).collect();
        let on: Vec<Tab> = Tab::ALL.into_iter().filter(|t| t.available()).collect();
        assert_eq!(tabs, on, "the others do not answer");
    }

    #[test]
    fn narrow_only_the_current_tab_keeps_its_name() {
        let area = Rect::new(0, 0, 40, 3);
        let mut buf = Buffer::empty(area);
        let mut nav = Nav::new();
        nav.go(Tab::Energy);
        draw(&mut buf, area, &nav, FIXED);
        let text = row(&buf, 1);
        assert!(text.contains(" 1 Energía "), "{text}");
        assert!(!text.contains("Inicio"), "{text}");
        assert!(text.contains(" 4 "), "{text}");
    }

    #[test]
    fn raise_lifts_the_top_edge() {
        let area = Rect::new(0, 0, 5, 3);
        let mut buf = Buffer::empty(area);
        buf[(2, 1)].set_char('╭');
        raise(&mut buf, area);
        assert_eq!(buf[(2, 0)].symbol(), "╭");
    }
}
