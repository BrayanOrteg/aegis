//! A one-line text field: the text typed so far and the keys that edit it.
//! It has no cursor and no drawing; the screen draws `text()` somewhere.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// Longest text it takes, in characters.
pub const MAX: usize = 64;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Input {
    text: String,
}

impl Input {
    /// The text as entered.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// True when it holds no text.
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Drops all the text.
    pub fn clear(&mut self) {
        self.text.clear();
    }

    /// Applies one key press. True when the text changed.
    pub fn on_key(&mut self, k: KeyEvent) -> bool {
        match k.code {
            KeyCode::Char(c) => self.push(c, k.modifiers),
            KeyCode::Backspace => self.pop(),
            _ => false,
        }
    }

    /// Appends `c` when it is printable, the key is not a Ctrl or Alt shortcut,
    /// and there is room left. Ctrl together with Alt is AltGr, so it types.
    fn push(&mut self, c: char, mods: KeyModifiers) -> bool {
        let altgr = mods.contains(KeyModifiers::CONTROL | KeyModifiers::ALT);
        let shortcut = mods.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) && !altgr;
        if c.is_control() || shortcut || self.text.chars().count() >= MAX {
            return false;
        }
        self.text.push(c);
        true
    }

    /// Removes the last character, whole.
    fn pop(&mut self) -> bool {
        self.text.pop().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode, mods: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, mods)
    }

    fn typed(s: &str) -> Input {
        let mut input = Input::default();
        for c in s.chars() {
            input.on_key(key(KeyCode::Char(c), KeyModifiers::NONE));
        }
        input
    }

    #[test]
    fn letters_and_digits_are_text() {
        assert_eq!(typed("python3").text(), "python3");
    }

    #[test]
    fn backspace_removes_an_accented_char_whole() {
        let mut input = typed("mañ");
        assert!(input.on_key(key(KeyCode::Backspace, KeyModifiers::NONE)));
        assert_eq!(input.text(), "ma");
    }

    #[test]
    fn backspace_on_empty_does_nothing() {
        let mut input = Input::default();
        assert!(!input.on_key(key(KeyCode::Backspace, KeyModifiers::NONE)));
        assert!(input.is_empty());
    }

    #[test]
    fn the_65th_char_is_refused() {
        let mut input = typed(&"a".repeat(MAX));
        assert!(!input.on_key(key(KeyCode::Char('b'), KeyModifiers::NONE)));
        assert_eq!(input.text().chars().count(), MAX);
    }

    #[test]
    fn ctrl_c_adds_nothing() {
        let mut input = Input::default();
        assert!(!input.on_key(key(KeyCode::Char('c'), KeyModifiers::CONTROL)));
        assert!(input.is_empty());
    }

    #[test]
    fn altgr_adds_its_char() {
        let mut input = Input::default();
        let altgr = KeyModifiers::CONTROL | KeyModifiers::ALT;
        assert!(input.on_key(key(KeyCode::Char('@'), altgr)));
        assert_eq!(input.text(), "@");
    }

    #[test]
    fn enter_does_nothing() {
        let mut input = typed("ok");
        assert!(!input.on_key(key(KeyCode::Enter, KeyModifiers::NONE)));
        assert_eq!(input.text(), "ok");
    }

    #[test]
    fn clear_drops_the_text() {
        let mut input = typed("hi");
        input.clear();
        assert!(input.is_empty());
    }
}
