//! Navigation: each tab keeps where it was left, Esc climbs one level at a
//! time and ends at Home, and double clicks are two presses on one cell
//! within 400 ms.

use aegis::screen::{Clicks, DOUBLE_CLICK, Nav, Screen, Tab};
use ratatui::crossterm::event::KeyCode;
use std::time::{Duration, Instant};

#[test]
fn it_starts_at_home_where_esc_does_nothing() {
    let mut n = Nav::new();
    assert_eq!(n.tab(), Tab::Home);
    assert!(!n.back());
    assert_eq!(n.tab(), Tab::Home);
}

#[test]
fn esc_climbs_energy_one_level_at_a_time_and_ends_at_home() {
    let mut n = Nav::new();
    n.open(Screen::Calendar);
    n.open(Screen::Chart);
    assert_eq!((n.tab(), n.current()), (Tab::Energy, Screen::Chart));
    assert!(n.back());
    assert_eq!(n.current(), Screen::Calendar);
    assert!(n.back());
    assert_eq!((n.tab(), n.current()), (Tab::Energy, Screen::Live));
    assert!(n.back());
    assert_eq!(n.tab(), Tab::Home);
    assert!(!n.back());
}

/// CUJ 4: left on the calendar, Energy comes back on the calendar.
#[test]
fn changing_tabs_keeps_energy_where_it_was() {
    let mut n = Nav::new();
    n.open(Screen::Calendar);
    assert!(n.go(Tab::Home));
    assert_eq!(n.current(), Screen::Calendar, "the path survives");
    assert!(n.go(Tab::Energy));
    assert_eq!(n.current(), Screen::Calendar);
    assert!(!n.go(Tab::Energy), "already there");
}

#[test]
fn a_tab_this_build_lacks_does_not_answer() {
    let mut n = Nav::new();
    for t in [Tab::System, Tab::Sensors, Tab::Disk] {
        assert!(!t.available());
        assert!(!n.go(t));
        assert_eq!(n.tab(), Tab::Home);
    }
}

#[test]
fn digits_name_the_tabs() {
    let keys: Vec<_> = Tab::ALL.iter().map(|t| t.key()).collect();
    assert_eq!(keys, ['0', '1', '2', '3', '4']);
    assert_eq!(Tab::from_key(KeyCode::Char('1')), Some(Tab::Energy));
    assert_eq!(Tab::from_key(KeyCode::Char('5')), None);
    assert_eq!(Tab::from_key(KeyCode::Enter), None);
}

#[test]
fn opening_a_screen_already_on_the_path_goes_back_to_it() {
    let mut n = Nav::new();
    n.open(Screen::Calendar);
    n.open(Screen::Calendar);
    assert!(n.back());
    assert_eq!(n.current(), Screen::Live);
    assert_eq!(n.path(), [Screen::Live], "no duplicate level left behind");
    n.open(Screen::Calendar);
    n.open(Screen::Live);
    assert_eq!(n.path(), [Screen::Live]);
}

#[test]
fn l_returns_to_the_panel() {
    let mut n = Nav::new();
    n.open(Screen::Calendar);
    n.home();
    assert_eq!((n.tab(), n.path()), (Tab::Energy, &[Screen::Live][..]));
}

#[test]
fn a_double_click_is_two_quick_presses_on_one_cell() {
    let t0 = Instant::now();
    let ms = |m| t0 + Duration::from_millis(m);
    let mut c = Clicks::default();
    assert!(!c.press(t0, 5, 5));
    assert!(c.press(ms(200), 5, 5));
    assert!(!c.press(ms(300), 5, 5), "a third press starts over");
    assert!(
        c.press(ms(300) + DOUBLE_CLICK, 5, 5),
        "the limit is inclusive"
    );

    let mut c = Clicks::default();
    assert!(!c.press(t0, 5, 5));
    assert!(!c.press(ms(100), 6, 5), "another cell");
    assert!(!c.press(ms(1000), 6, 5), "too slow");
}
