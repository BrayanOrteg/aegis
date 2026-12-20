//! A context menu: a short list of what can be done with something, opened
//! where it was clicked. An item that cannot be done now shows why, dimmed.
//! The screen decides what each item means: here it is only a value.

use crate::theme::{Role, Roles};
use crate::ui::kit::{Canvas, Line, fit};
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use std::cell::RefCell;

/// One thing to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item<T> {
    pub label: String,
    pub value: T,
    /// Why it cannot be done now; `None` when it can.
    pub off: Option<String>,
}

impl<T> Item<T> {
    pub fn new(label: &str, value: T) -> Item<T> {
        Item {
            label: label.into(),
            value,
            off: None,
        }
    }

    /// Shown, dimmed with its reason, and not chosen.
    pub fn off(self, why: String) -> Item<T> {
        Item {
            off: Some(why),
            ..self
        }
    }
}

/// What a key or a click did to the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick<T> {
    /// Still open.
    Open,
    /// Closed without choosing.
    Gone,
    Chose(T),
}

/// It takes every key and click while it is open.
#[derive(Debug)]
pub struct Menu<T> {
    items: Vec<Item<T>>,
    /// Where it was opened, in the buffer.
    at: Position,
    marked: Option<usize>,
    /// Where the last frame put the menu, and each item.
    hits: RefCell<Option<(Rect, Vec<Rect>)>>,
}

impl<T: Copy> Menu<T> {
    /// Opens at `at` with the first item that can be done marked.
    pub fn new(items: Vec<Item<T>>, at: Position) -> Menu<T> {
        let marked = items.iter().position(|i| i.off.is_none());
        Menu {
            items,
            at,
            marked,
            hits: RefCell::new(None),
        }
    }

    pub fn on_key(&mut self, k: KeyEvent) -> Pick<T> {
        match k.code {
            KeyCode::Up | KeyCode::BackTab => self.step(false),
            KeyCode::Down | KeyCode::Tab => self.step(true),
            KeyCode::Enter => return self.choose(self.marked),
            KeyCode::Esc | KeyCode::Backspace => return Pick::Gone,
            _ => {}
        }
        Pick::Open
    }

    /// The next item that can be done, round.
    fn step(&mut self, down: bool) {
        let n = self.items.len();
        let Some(at) = self.marked else { return };
        let order = (1..n).map(|i| if down { (at + i) % n } else { (at + n - i) % n });
        let mut next = order.filter(|&i| self.items[i].off.is_none());
        if let Some(i) = next.next() {
            self.marked = Some(i);
        }
    }

    fn choose(&self, i: Option<usize>) -> Pick<T> {
        match i.map(|i| &self.items[i]) {
            Some(item) if item.off.is_none() => Pick::Chose(item.value),
            _ => Pick::Open,
        }
    }

    /// On an item, chooses it; out of the menu, closes it.
    pub fn on_click(&mut self, col: u16, row: u16) -> Pick<T> {
        let at = Position::new(col, row);
        let hits = self.hits.borrow();
        let Some((rect, items)) = hits.as_ref() else {
            return Pick::Gone;
        };
        if !rect.contains(at) {
            return Pick::Gone;
        }
        let i = items.iter().position(|r| r.contains(at));
        drop(hits);
        self.choose(i)
    }

    /// Under and right of where it was opened, or moved in so that it fits in
    /// `area`. Nothing when `area` is too small for it.
    pub fn draw(&self, buf: &mut Buffer, area: Rect, roles: Roles) {
        *self.hits.borrow_mut() = None;
        let len = |s: &str| s.chars().count() as u16;
        let rows = |i: &Item<T>| 1 + u16::from(i.off.is_some());
        let longest = self.items.iter().map(|i| {
            let why = i.off.as_deref().map_or(0, |w| len(w) + 2);
            len(&i.label).max(why)
        });
        let w = (longest.max().unwrap_or(0) + 6).min(area.width);
        let h = self.items.iter().map(rows).sum::<u16>() + 2;
        if w < 10 || h > area.height {
            return;
        }
        let x = (self.at.x + 1).clamp(area.x, area.right() - w);
        let y = (self.at.y + 1).clamp(area.y, area.bottom() - h);
        let rect = Rect::new(x, y, w, h);
        // a style adds to what a cell had: nothing under it may stay
        for at in rect.intersection(buf.area).positions() {
            buf[at].reset();
        }
        let st = |r: Role| Style::default().fg(roles.get(r)).bg(roles.get(Role::Bg));
        let mut c = Canvas::new(buf, rect);
        let (iw, ih) = (i32::from(w), i32::from(h));
        c.fill(0, 0, iw, ih, ' ', st(Role::Fg));
        c.boxed(0, 0, iw, ih, Line::Round, st(Role::Border));
        let mut items = Vec::new();
        let mut row = 1;
        for (i, item) in self.items.iter().enumerate() {
            let on = self.marked == Some(i);
            let (mark, style) = match () {
                _ if item.off.is_some() => (" ", st(Role::Off)),
                _ if on => ("›", st(Role::Accent).add_modifier(Modifier::BOLD)),
                _ => (" ", st(Role::Fg)),
            };
            c.text(1, row, mark, style);
            c.text(3, row, &fit(&item.label, usize::from(w) - 5), style);
            if let Some(why) = &item.off {
                c.text(4, row + 1, &fit(why, usize::from(w) - 6), st(Role::Dim));
            }
            let item_h = rows(item);
            items.push(Rect::new(x + 1, y + row as u16, w - 2, item_h));
            row += i32::from(item_h);
        }
        *self.hits.borrow_mut() = Some((rect, items));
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

    fn menu() -> Menu<char> {
        let items = vec![
            Item::new("Cerrar", 'c'),
            Item::new("Pausar", 'p').off("no se puede ahora".into()),
            Item::new("Copiar", 'y'),
        ];
        Menu::new(items, Position::new(10, 5))
    }

    fn drawn(m: &Menu<char>, w: u16, h: u16) -> Vec<String> {
        let area = Rect::new(0, 0, w, h);
        let mut buf = Buffer::empty(area);
        m.draw(&mut buf, area, roles());
        (0..h)
            .map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect())
            .collect()
    }

    #[test]
    fn the_arrows_skip_what_cannot_be_done() {
        let mut m = menu();
        assert_eq!(m.on_key(key(KeyCode::Down)), Pick::Open);
        assert_eq!(m.on_key(key(KeyCode::Enter)), Pick::Chose('y'));
        m.on_key(key(KeyCode::Down));
        assert_eq!(m.on_key(key(KeyCode::Enter)), Pick::Chose('c'), "round");
        m.on_key(key(KeyCode::Up));
        assert_eq!(m.on_key(key(KeyCode::Enter)), Pick::Chose('y'));
        assert_eq!(m.on_key(key(KeyCode::Char('q'))), Pick::Open);
        assert_eq!(m.on_key(key(KeyCode::Esc)), Pick::Gone);
    }

    #[test]
    fn nothing_to_do_chooses_nothing() {
        let items = vec![Item::new("Cerrar", 'c').off("es de otro usuario".into())];
        let mut m = Menu::new(items, Position::new(0, 0));
        assert_eq!(m.on_key(key(KeyCode::Enter)), Pick::Open);
        let shot = drawn(&m, 40, 10).join("\n");
        assert!(shot.contains("Cerrar") && shot.contains("es de otro usuario"));
        assert!(!shot.contains('›'));
    }

    #[test]
    fn under_the_pointer_and_inside_the_screen() {
        let m = menu();
        let rows = drawn(&m, 60, 20);
        assert_eq!(rows[6].find('╭'), Some(11), "{rows:#?}");
        assert!(rows[7].contains("› Cerrar"));
        assert!(rows[9].contains("no se puede ahora"));

        let corner = Menu::new(m.items.clone(), Position::new(58, 19));
        let rows = drawn(&corner, 60, 20);
        assert!(rows[19].ends_with('╯'), "{rows:#?}");
        assert!(drawn(&corner, 8, 3).iter().all(|r| r.trim().is_empty()));
    }

    #[test]
    fn a_click_on_an_item_or_out_of_it() {
        let mut m = menu();
        assert_eq!(m.on_click(12, 7), Pick::Gone, "before any draw");
        drawn(&m, 60, 20);
        assert_eq!(m.on_click(14, 7), Pick::Chose('c'));
        assert_eq!(m.on_click(14, 9), Pick::Open, "on what cannot be done");
        assert_eq!(m.on_click(14, 10), Pick::Chose('y'));
        assert_eq!(m.on_click(11, 6), Pick::Open, "on its edge");
        assert_eq!(m.on_click(0, 0), Pick::Gone);
    }
}
