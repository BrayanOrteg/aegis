//! A small yes/no box: a title, some lines and two buttons. Keys and clicks
//! return an [`Answer`]; drawing records where the buttons landed.

use crate::theme::{Role, Roles};
use crate::ui::kit::{Canvas, Line, fit};
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use std::cell::Cell;

/// What a key or a click did to the dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Still open.
    Open,
    No,
    Yes,
}

/// It takes every key and click while it is open.
#[derive(Debug)]
pub struct Dialog {
    title: String,
    lines: Vec<(String, Role)>,
    yes: String,
    on_yes: bool,
    /// Where the last frame put the box, "No" and the other button.
    hits: Cell<Option<(Rect, Rect, Rect)>>,
}

impl Dialog {
    /// Opens with "No" marked.
    pub fn new(title: String, lines: Vec<(String, Role)>, yes: &str) -> Dialog {
        Dialog {
            title,
            lines,
            yes: yes.to_string(),
            on_yes: false,
            hits: Cell::new(None),
        }
    }

    pub fn on_key(&mut self, k: KeyEvent) -> Answer {
        match k.code {
            KeyCode::Left | KeyCode::Right | KeyCode::Tab | KeyCode::BackTab => {
                self.on_yes = !self.on_yes;
                Answer::Open
            }
            KeyCode::Enter if self.on_yes => Answer::Yes,
            KeyCode::Enter | KeyCode::Esc | KeyCode::Backspace => Answer::No,
            _ => Answer::Open,
        }
    }

    pub fn on_click(&mut self, col: u16, row: u16) -> Answer {
        let Some((b, no, yes)) = self.hits.get() else {
            return Answer::Open;
        };
        let at = Position::new(col, row);
        if yes.contains(at) {
            Answer::Yes
        } else if b.contains(at) && !no.contains(at) {
            Answer::Open
        } else {
            Answer::No
        }
    }

    /// In the middle of `area`. Lines that do not fit are left out, the last
    /// ones first; the buttons always show.
    pub fn draw(&self, buf: &mut Buffer, area: Rect, roles: Roles) {
        self.hits.set(None);
        let len = |s: &str| s.chars().count() as u16;
        let title = format!(" {} ", self.title);
        let (no_w, yes_w) = (len("No") + 4, len(&self.yes) + 4);
        let longest = self.lines.iter().map(|l| len(&l.0)).max().unwrap_or(0);
        let buttons = no_w + 2 + yes_w;
        let w = longest.max(len(&title)).max(buttons).max(30) + 6;
        let w = w.min(area.width.saturating_sub(4));
        let n = (self.lines.len() as u16).min(area.height.saturating_sub(5));
        let h = n + 5;
        if w < buttons + 6 || h > area.height {
            return;
        }
        let rect = Rect {
            x: area.x + (area.width - w) / 2,
            y: area.y + (area.height - h) / 2,
            width: w,
            height: h,
        };
        // A style adds to what a cell had: nothing under the box may stay.
        for at in rect.intersection(buf.area).positions() {
            buf[at].reset();
        }

        let st = |r: Role| Style::default().fg(roles.get(r)).bg(roles.get(Role::Bg));
        let bold = |r: Role| st(r).add_modifier(Modifier::BOLD);
        let mut c = Canvas::new(buf, rect);
        let (iw, ih) = (i32::from(w), i32::from(h));
        c.fill(0, 0, iw, ih, ' ', st(Role::Fg));
        c.boxed(0, 0, iw, ih, Line::Round, st(Role::Warn));
        c.text(2, 0, &fit(&title, usize::from(w) - 4), bold(Role::Warn));
        for (y, (text, role)) in (2..).zip(self.lines.iter().take(usize::from(n))) {
            c.text(3, y, &fit(text, usize::from(w) - 6), st(*role));
        }
        let yes_x = w - 3 - yes_w;
        let no_x = yes_x - 2 - no_w;
        for (x, label, on) in [(no_x, "No", !self.on_yes), (yes_x, &self.yes, self.on_yes)] {
            let style = if on {
                bold(Role::Accent)
            } else {
                st(Role::Dim)
            };
            c.text(i32::from(x), ih - 2, &button(label, on), style);
        }
        let hit = |x: u16, w: u16| Rect::new(rect.x + x, rect.y + h - 2, w, 1);
        self.hits
            .set(Some((rect, hit(no_x, no_w), hit(yes_x, yes_w))));
    }
}

fn button(label: &str, marked: bool) -> String {
    if marked {
        format!("› {label} ‹")
    } else {
        format!("  {label}  ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;
    use ratatui::crossterm::event::KeyModifiers;

    fn roles() -> Roles {
        Theme::load("/nonexistent/aegis-test/dms-colors.json").roles()
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn dialog() -> Dialog {
        Dialog::new(
            "Delete?".to_string(),
            vec![("This cannot be undone.".to_string(), Role::Fg)],
            "Yes",
        )
    }

    fn find(buf: &Buffer, needle: &str) -> (u16, u16) {
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                if buf[(x, y)].symbol() == needle {
                    return (x, y);
                }
            }
        }
        panic!("{needle} not drawn");
    }

    fn find_text(buf: &Buffer, text: &str) -> (u16, u16) {
        let chars: Vec<char> = text.chars().collect();
        for y in 0..buf.area.height {
            for x in 0..=buf.area.width.saturating_sub(chars.len() as u16) {
                let ok = chars
                    .iter()
                    .enumerate()
                    .all(|(i, ch)| buf[(x + i as u16, y)].symbol() == ch.to_string());
                if ok {
                    return (x, y);
                }
            }
        }
        panic!("{text} not drawn");
    }

    fn find_box(buf: &Buffer) -> Rect {
        let mut left = u16::MAX;
        let mut right = 0;
        let mut top = u16::MAX;
        let mut bottom = 0;
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                if buf[(x, y)].symbol() == "╭" {
                    left = left.min(x);
                    top = top.min(y);
                }
                if buf[(x, y)].symbol() == "╯" {
                    right = right.max(x);
                    bottom = bottom.max(y);
                }
            }
        }
        Rect::new(left, top, right - left + 1, bottom - top + 1)
    }

    #[test]
    fn opens_on_no() {
        let mut d = dialog();
        assert_eq!(d.on_key(key(KeyCode::Enter)), Answer::No);
    }

    #[test]
    fn tab_moves_to_yes() {
        let mut d = dialog();
        assert_eq!(d.on_key(key(KeyCode::Tab)), Answer::Open);
        assert_eq!(d.on_key(key(KeyCode::Enter)), Answer::Yes);
    }

    #[test]
    fn left_twice_is_no_again() {
        let mut d = dialog();
        assert_eq!(d.on_key(key(KeyCode::Left)), Answer::Open);
        assert_eq!(d.on_key(key(KeyCode::Left)), Answer::Open);
        assert_eq!(d.on_key(key(KeyCode::Enter)), Answer::No);
    }

    #[test]
    fn q_and_4_do_nothing() {
        let mut d = dialog();
        assert_eq!(d.on_key(key(KeyCode::Char('q'))), Answer::Open);
        assert_eq!(d.on_key(key(KeyCode::Char('4'))), Answer::Open);
        assert_eq!(d.on_key(key(KeyCode::Enter)), Answer::No);
    }

    #[test]
    fn esc_and_backspace_answer_no() {
        let mut d = dialog();
        assert_eq!(d.on_key(key(KeyCode::Esc)), Answer::No);
        assert_eq!(d.on_key(key(KeyCode::Backspace)), Answer::No);
    }

    #[test]
    fn clicks_hit_both_buttons_inside_and_outside() {
        let roles = roles();
        let area = Rect::new(0, 0, 60, 20);
        let mut buf = Buffer::empty(area);
        let mut d = dialog();

        // Before any draw, a click does nothing.
        assert_eq!(d.on_click(10, 10), Answer::Open);

        d.draw(&mut buf, area, roles);
        let (no_x, no_y) = find(&buf, "›");
        assert_eq!(d.on_click(no_x, no_y), Answer::No);
        let (yes_x, yes_y) = find_text(&buf, "Yes");
        assert_eq!(d.on_click(yes_x, yes_y), Answer::Yes);
        let b = find_box(&buf);
        assert_eq!(d.on_click(b.x + 1, b.y + 1), Answer::Open);
        assert_eq!(d.on_click(0, 0), Answer::No);

        assert_eq!(d.on_key(key(KeyCode::Tab)), Answer::Open);
        d.draw(&mut buf, area, roles);
        let (yes_x, yes_y) = find(&buf, "›");
        assert_eq!(d.on_click(yes_x, yes_y), Answer::Yes);
        let (no_x, no_y) = find_text(&buf, "No");
        assert_eq!(d.on_click(no_x, no_y), Answer::No);
    }

    #[test]
    fn a_long_line_is_cut_with_an_ellipsis() {
        let roles = roles();
        let area = Rect::new(0, 0, 60, 20);
        let mut buf = Buffer::empty(area);
        let d = Dialog::new("T".to_string(), vec![("x".repeat(100), Role::Fg)], "Yes");
        d.draw(&mut buf, area, roles);
        let (_, row) = find(&buf, "…");
        let text: String = (0..area.width)
            .map(|x| buf[(x, row)].symbol().to_string())
            .collect();
        assert!(text.contains('…'), "{text}");
        let b = find_box(&buf);
        assert!(b.width <= 56);
    }

    #[test]
    fn tiny_areas_do_not_panic() {
        let roles = roles();
        let d = dialog();
        for (w, h) in [(0, 0), (1, 1), (5, 3), (4, 10), (10, 5), (2, 5), (30, 6)] {
            let area = Rect::new(0, 0, w, h);
            let mut buf = Buffer::empty(area);
            d.draw(&mut buf, area, roles);
        }
    }

    #[test]
    fn what_was_under_the_box_does_not_show() {
        let roles = roles();
        let area = Rect::new(0, 0, 60, 20);
        let mut buf = Buffer::empty(area);
        for y in 0..area.height {
            for x in 0..area.width {
                buf[(x, y)].set_char('X');
                buf[(x, y)].set_style(Style::default().add_modifier(Modifier::BOLD));
            }
        }
        let d = dialog();
        d.draw(&mut buf, area, roles);
        let b = find_box(&buf);
        for y in b.y + 1..b.y + b.height - 1 {
            for x in b.x + 1..b.x + b.width - 1 {
                assert_ne!(buf[(x, y)].symbol(), "X");
            }
        }
        // A blank cell inside has the fill colors and no modifiers.
        let blank = &buf[(b.x + 1, b.y + 1)];
        assert_eq!(blank.symbol(), " ");
        assert_eq!(blank.fg, roles.get(Role::Fg));
        assert_eq!(blank.bg, roles.get(Role::Bg));
        assert!(blank.modifier.is_empty());
    }
}
