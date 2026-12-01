//! Screen routing. Adding a module = one `Screen` variant, one `match` arm in
//! `app`, one R7 struct, one key (README).

use ratatui::crossterm::event::KeyCode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Range {
    Today,
    Week,
    Month,
    All,
}

impl Range {
    pub fn label(self) -> &'static str {
        match self {
            Range::Today => "Today",
            Range::Week => "Week",
            Range::Month => "Month",
            Range::All => "All",
        }
    }

    /// `t w m a` — the four history ranges (CUJ 2, CUJ 3).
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Live,
    /// The range lives in `History`, not here: two copies could disagree with
    /// the header they render.
    History,
}
