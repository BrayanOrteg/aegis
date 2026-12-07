//! Where the user is in the app, so the floating window comes back as it was.
//!
//! niri cannot minimize, so hiding closes the window (`toggle`) and the next
//! press starts aegis again with `--resume`. The view is written whenever it
//! changes, because closing the terminal kills aegis without a goodbye. It
//! lives in the runtime directory (RAM, gone at logout), and `q` deletes it:
//! quitting starts over, hiding does not.

use crate::modules::energy::calendar::Span;
use crate::screen::Nav;
use crate::tariff::Price;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub nav: Nav,
    /// The calendar's selection.
    pub span: Span,
    pub day: NaiveDate,
    /// The chart's range (`None` = everything), and the time a click asked about.
    pub scope: Option<Span>,
    pub chart_day: NaiveDate,
    pub cursor: Option<i64>,
    pub money: bool,
    pub price: Price,
    /// The desktop's colours instead of aegis's own (`c`).
    pub dynamic: bool,
    /// When the animation clock started (Unix seconds), so the wave and the
    /// cat go on as if they had never stopped.
    pub since: f64,
}

/// `None` without a runtime directory: the window then opens at the panel.
pub fn path() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
    dir.is_absolute().then(|| dir.join("aegis-view.json"))
}

pub fn load(path: &Path) -> Option<View> {
    let v: View = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    v.nav.is_valid().then_some(v)
}

/// Losing this costs a few keys, so a failed write is not worth an error.
pub fn save(path: &Path, view: &View) {
    if let Ok(s) = serde_json::to_string(view) {
        let _ = std::fs::write(path, s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::Screen;

    #[test]
    fn comes_back_as_it_was_and_junk_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("view.json");
        assert_eq!(load(&file), None);

        let mut nav = Nav::new(Screen::Live);
        nav.open(Screen::Calendar);
        nav.open(Screen::Chart);
        let day = NaiveDate::from_ymd_opt(2026, 11, 3).unwrap();
        let view = View {
            nav,
            span: Span::Week,
            day,
            scope: None,
            chart_day: day,
            cursor: Some(1_700_000_000),
            money: true,
            price: Price::Subsistence,
            dynamic: true,
            since: 1_700_000_000.25,
        };
        save(&file, &view);
        assert_eq!(load(&file), Some(view));

        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, &text[..text.len() / 2]).unwrap();
        assert_eq!(load(&file), None);
        // an empty path has no screen to show
        let empty = text.replace(r#"["Live","Calendar","Chart"]"#, "[]");
        assert_ne!(empty, text);
        std::fs::write(&file, empty).unwrap();
        assert_eq!(load(&file), None);
    }
}
