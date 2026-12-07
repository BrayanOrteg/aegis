//! Screen routing. Adding a module = one `Screen` variant, one `match` arm in
//! `app`, one R7 struct, one key (README).

use ratatui::crossterm::event::KeyCode;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Range {
    Today,
    Week,
    Month,
    All,
}

impl Range {
    /// `t w m a` — day, week, month, everything.
    pub fn from_key(code: KeyCode) -> Option<Range> {
        match code {
            KeyCode::Char('t') => Some(Range::Today),
            KeyCode::Char('w') => Some(Range::Week),
            KeyCode::Char('m') => Some(Range::Month),
            KeyCode::Char('a') => Some(Range::All),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Screen {
    Live,
    /// The month grid (`t w m`, or a click on the panel's Hoy/Semana/Mes).
    Calendar,
    /// The energy adding up over a range (Enter or a double click on the
    /// calendar, `a` from anywhere).
    Chart,
}

/// Where the user is, as a path from the root: panel → calendar → chart.
/// `Esc`/`Backspace` climb one level; only `q` quits. Never empty.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Nav {
    stack: Vec<Screen>,
}

impl Nav {
    pub fn new(root: Screen) -> Nav {
        Nav { stack: vec![root] }
    }

    /// A path read from a file can be anything; ours starts at the panel.
    pub fn is_valid(&self) -> bool {
        self.stack.first() == Some(&Screen::Live)
    }

    pub fn current(&self) -> Screen {
        *self.stack.last().expect("nav stack is never empty")
    }

    /// Go to `s`: back down to it if it is already on the path (no loops of
    /// panel → calendar → panel → …), else one level deeper.
    pub fn open(&mut self, s: Screen) {
        match self.stack.iter().position(|&x| x == s) {
            Some(i) => self.stack.truncate(i + 1),
            None => self.stack.push(s),
        }
    }

    /// One level up. False at the root, where `Esc` does nothing.
    pub fn back(&mut self) -> bool {
        if self.stack.len() > 1 {
            self.stack.pop();
            true
        } else {
            false
        }
    }

    /// Straight to the root (`l`).
    pub fn home(&mut self) {
        self.stack.truncate(1);
    }
}

/// Two clicks on the same cell this close together are a double click.
pub const DOUBLE_CLICK: std::time::Duration = std::time::Duration::from_millis(400);

/// Turns the click-only mouse stream into single and double clicks. The
/// terminal reports presses only (no motion tracking, see `app::MouseGuard`),
/// so a double click is two presses on one cell within `DOUBLE_CLICK`.
#[derive(Clone, Copy, Debug, Default)]
pub struct Clicks {
    last: Option<(std::time::Instant, u16, u16)>,
}

impl Clicks {
    /// Record a press; true when it completes a double click. A third quick
    /// press starts over instead of making a second double.
    pub fn press(&mut self, at: std::time::Instant, col: u16, row: u16) -> bool {
        let double = matches!(self.last, Some((t, c, r))
            if c == col && r == row && at.saturating_duration_since(t) <= DOUBLE_CLICK);
        self.last = if double { None } else { Some((at, col, row)) };
        double
    }
}
