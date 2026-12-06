//! Navigation: Esc climbs one level and never quits; double clicks are two
//! presses on one cell within 400 ms.

use aegis::screen::{Clicks, DOUBLE_CLICK, Nav, Screen};
use std::time::{Duration, Instant};

#[test]
fn esc_climbs_one_level_and_does_nothing_at_the_root() {
    let mut n = Nav::new(Screen::Live);
    assert!(!n.back());
    assert_eq!(n.current(), Screen::Live);
    n.open(Screen::Calendar);
    assert_eq!(n.current(), Screen::Calendar);
    assert!(n.back());
    assert_eq!(n.current(), Screen::Live);
}

#[test]
fn opening_a_screen_already_on_the_path_goes_back_to_it() {
    let mut n = Nav::new(Screen::Live);
    n.open(Screen::Calendar);
    n.open(Screen::Calendar);
    assert!(n.back());
    assert_eq!(n.current(), Screen::Live);
    assert!(!n.back(), "no duplicate level left behind");
    n.open(Screen::Calendar);
    n.open(Screen::Live);
    assert_eq!(n, Nav::new(Screen::Live));
}

#[test]
fn home_returns_to_the_root() {
    let mut n = Nav::new(Screen::Live);
    n.open(Screen::Calendar);
    n.home();
    assert_eq!(n, Nav::new(Screen::Live));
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
