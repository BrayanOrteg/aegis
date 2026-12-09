//! The order of the keys (design, "Orden de las teclas"): the screen first,
//! then the global keys; `q` asks the host, which decides.

use aegis::app::{App, Host};
use aegis::screen::{Screen, Tab};
use aegis::tariff::Tariff;
use aegis::theme::Theme;
use aegis::ui::wave::Bands;
use aegis::visibility::Seen;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use std::io;
use std::sync::mpsc::channel;
use std::time::Duration;

/// A host that records what the app asked of it.
struct Fake {
    seen: Seen,
    /// What `quit` answers: a terminal ends, a window hides.
    ends: bool,
    quits: usize,
}

impl Fake {
    fn new() -> Fake {
        Fake {
            seen: Seen::Unknown,
            ends: false,
            quits: 0,
        }
    }
}

impl Host for Fake {
    fn poll(&mut self, _: Duration) -> io::Result<Option<Event>> {
        Ok(None)
    }
    fn seen(&self) -> Seen {
        self.seen
    }
    fn quit(&mut self) -> bool {
        self.quits += 1;
        self.ends
    }
}

fn app() -> App {
    let theme = Theme::load("/nonexistent/aegis-test/dms-colors.json");
    let (kick, _) = channel();
    App::new(
        theme,
        Tariff::default(),
        Bands::default(),
        chrono_tz::UTC,
        kick,
    )
}

fn key(c: KeyCode) -> Event {
    Event::Key(KeyEvent::new(c, KeyModifiers::NONE))
}

#[test]
fn q_asks_the_host_and_the_host_decides() {
    let mut a = app();
    let mut window = Fake::new();
    assert!(
        a.on_event(key(KeyCode::Char('q')), &mut window),
        "a window hides"
    );
    assert_eq!(window.quits, 1);

    let mut terminal = Fake {
        ends: true,
        ..Fake::new()
    };
    assert!(!a.on_event(key(KeyCode::Char('q')), &mut terminal));
}

#[test]
fn a_key_the_screen_uses_does_not_reach_the_global_keys() {
    let mut a = app();
    let mut h = Fake::new();
    a.on_event(key(KeyCode::Char('t')), &mut h);
    assert_eq!(
        (a.nav.tab(), a.nav.current()),
        (Tab::Energy, Screen::Calendar)
    );
    let money = a.calendar.money;
    a.on_event(key(KeyCode::Char('x')), &mut h);
    assert_ne!(a.calendar.money, money, "the calendar's x");
    a.on_event(key(KeyCode::Esc), &mut h);
    assert_eq!(a.nav.current(), Screen::Live, "Esc, unused, climbs a level");
    assert_eq!(h.quits, 0);
}
