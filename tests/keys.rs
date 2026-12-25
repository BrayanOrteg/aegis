//! The order of the keys (design, "Orden de las teclas"): the screen first,
//! then the global keys; `q` asks the host, which decides.

use aegis::app::{App, Host, ModuleEvent, Threads};
use aegis::disk::run::Ask;
use aegis::hw::close::Order;
use aegis::hw::{self, Request};
use aegis::screen::{Screen, Tab};
use aegis::tariff::Tariff;
use aegis::theme::Theme;
use aegis::ui::wave::Bands;
use aegis::visibility::Seen;
use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use std::io;
use std::sync::mpsc::{Receiver, channel};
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
    app_and_hardware().0
}

/// The app, and what it asks of the hardware thread.
fn app_and_hardware() -> (App, Receiver<Request>) {
    let (app, asked, _) = app_and_threads();
    (app, asked)
}

/// With what it asks of the closing thread too: nothing closes in a test.
fn app_and_threads() -> (App, Receiver<Request>, Receiver<Order>) {
    let (app, asked, orders, _) = app_and_disk();
    (app, asked, orders)
}

/// And of the disk's.
fn app_and_disk() -> (App, Receiver<Request>, Receiver<Order>, Receiver<Ask>) {
    let (kick, _) = channel();
    let (ask, asked) = channel();
    let (close, orders) = channel();
    let (disk, scans) = channel();
    let theme = Theme::load("/nonexistent/aegis-test/dms-colors.json");
    let app = App::new(
        theme,
        Tariff::default(),
        Bands::default(),
        chrono_tz::UTC,
        Threads {
            kick,
            ask,
            close,
            disk,
        },
    );
    (app, asked, orders, scans)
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
    a.on_event(key(KeyCode::Char('1')), &mut h);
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

fn sample() -> aegis::app::ModuleEvent {
    let t = chrono::Utc::now().timestamp();
    aegis::app::ModuleEvent::Samples(vec![aegis::data::csv::Sample {
        t_utc: t,
        cpu_w: Some(40.0),
        gpu_w: Some(20.0),
        profile: None,
    }])
}

/// Hidden, new data is kept but not drawn; seen again, even without focus
/// (another workspace brought back), it draws once.
#[test]
fn a_hidden_window_draws_nothing_until_it_is_seen() {
    let mut a = app();
    let mut h = Fake::new();
    a.on_event(Event::FocusLost, &mut h);
    a.seen(Seen::Hidden);
    a.dirty = false;
    a.feed(sample());
    assert!(!a.dirty, "no draw while hidden");
    assert!(a.live.latest().is_some(), "but the data is kept");
    a.seen(Seen::Visible);
    assert!(a.dirty, "seen again: one draw");

    a.dirty = false;
    a.seen(Seen::Visible);
    assert!(!a.dirty, "only once");
}

/// Out of niri the app cannot know, so it draws as it always did.
#[test]
fn unknown_visibility_draws_new_data() {
    let mut a = app();
    let mut h = Fake::new();
    a.on_event(Event::FocusLost, &mut h);
    a.seen(Seen::Unknown);
    a.dirty = false;
    a.feed(sample());
    assert!(a.dirty);
}

fn frame(a: &mut App, w: u16, h: u16) -> Vec<String> {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
    term.draw(|f| a.draw(f, chrono::Utc::now(), false)).unwrap();
    let buf = term.backend().buffer().clone();
    (0..h)
        .map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect())
        .collect()
}

/// The bar sits in the second row, under the screen's own top edge, and a
/// click on it changes tabs.
#[test]
fn energy_has_the_tab_bar_in_its_second_row() {
    let mut a = app();
    a.on_event(key(KeyCode::Char('1')), &mut Fake::new());
    let rows = frame(&mut a, 100, 31);
    assert!(rows[0].starts_with("╭─ aegis"), "{}", rows[0]);
    assert!(rows[1].contains(" 1 Energía "), "{}", rows[1]);
    assert!(rows[30].starts_with("╰"), "{}", rows[30]);

    let (r, _) = a
        .tabs
        .iter()
        .find(|(_, t)| *t == Tab::Energy)
        .copied()
        .unwrap();
    assert_eq!(r.y, 1);
}

/// The bar costs a row: the calendar needs 60×21.
#[test]
fn the_bar_adds_a_row_to_the_smallest_size() {
    let mut a = app();
    a.on_event(key(KeyCode::Char('1')), &mut Fake::new());
    a.on_event(key(KeyCode::Char('t')), &mut Fake::new());
    assert!(frame(&mut a, 60, 20)[9].contains("necesita al menos 60×21"));
    assert!(frame(&mut a, 60, 21)[1].contains("Energía"));
}

/// `l` and `p` are Energy's: elsewhere they mean nothing.
#[test]
fn energy_keys_do_nothing_elsewhere() {
    let mut a = app();
    let mut h = Fake::new();
    assert_eq!(a.nav.tab(), Tab::Home, "it opens on Home");
    let price = a.price;
    a.on_event(key(KeyCode::Char('p')), &mut h);
    a.on_event(key(KeyCode::Char('l')), &mut h);
    a.on_event(key(KeyCode::Char('t')), &mut h);
    assert_eq!(a.price, price);
    assert_eq!((a.nav.tab(), a.nav.current()), (Tab::Home, Screen::Live));
}

/// CUJ 4, and Esc undoing one thing at a time until Home.
#[test]
fn tabs_keep_their_place_and_esc_ends_at_home() {
    let mut a = app();
    let mut h = Fake::new();
    for k in ['1', 'm'] {
        a.on_event(key(KeyCode::Char(k)), &mut h);
    }
    a.on_event(key(KeyCode::Char('0')), &mut h);
    assert_eq!(a.nav.tab(), Tab::Home);
    a.on_event(key(KeyCode::Char('4')), &mut h);
    let there = if Tab::Disk.available() {
        Tab::Disk
    } else {
        Tab::Home
    };
    assert_eq!(a.nav.tab(), there, "only where this system has it");
    a.on_event(key(KeyCode::Char('1')), &mut h);
    assert_eq!(a.nav.current(), Screen::Calendar, "back where it was left");
    a.on_event(key(KeyCode::Esc), &mut h);
    assert_eq!((a.nav.tab(), a.nav.current()), (Tab::Energy, Screen::Live));
    a.on_event(key(KeyCode::Backspace), &mut h);
    assert_eq!(a.nav.tab(), Tab::Home);
    a.dirty = false;
    a.on_event(key(KeyCode::Esc), &mut h);
    assert_eq!(a.nav.tab(), Tab::Home);
    assert!(!a.dirty, "nothing to undo at Home");
}

/// Enter on Home opens the selection; Home has no tab bar.
#[test]
fn home_opens_energy_and_has_no_tab_bar() {
    let mut a = app();
    let mut h = Fake::new();
    let rows = frame(&mut a, 112, 35);
    assert!(!rows[1].contains("Energía"), "{}", rows[1]);
    assert!(a.tabs.is_empty());
    a.on_event(key(KeyCode::Enter), &mut h);
    assert_eq!(a.nav.tab(), Tab::Energy);
}

fn reading(load: f64) -> ModuleEvent {
    ModuleEvent::Hardware(Box::new(hw::Sample {
        t: chrono::Utc::now().timestamp(),
        cpu: hw::Cpu {
            load: Some(load),
            ..hw::Cpu::default()
        },
        ..hw::Sample::default()
    }))
}

/// Energy does not show the hardware: its readings must not cost it frames.
#[test]
fn a_reading_is_drawn_only_where_it_shows() {
    let mut a = app();
    let mut h = Fake::new();
    a.on_event(key(KeyCode::Char('1')), &mut h);
    a.dirty = false;
    a.feed(reading(10.0));
    assert!(!a.dirty, "Energy");
    assert_eq!(a.hw.history.len(), 1, "but it is kept");

    a.on_event(key(KeyCode::Char('0')), &mut h);
    frame(&mut a, 112, 35);
    a.dirty = false;
    a.feed(reading(10.2));
    assert!(!a.dirty, "Home still reads 10 %");
    a.feed(reading(50.0));
    assert!(a.dirty, "Home reads 50 %");
}

/// What only Sensors shows is read only while Sensors can be seen, and `r`
/// reads everything now.
#[test]
fn the_hardware_thread_is_told_what_the_screen_needs() {
    let (mut a, asked) = app_and_hardware();
    let mut h = Fake::new();
    let detail = |detail| {
        Request::Want(hw::Want {
            detail,
            ..hw::Want::default()
        })
    };
    a.ask(false);
    assert!(asked.try_recv().is_err(), "Home needs nothing more");
    a.on_event(key(KeyCode::Char('3')), &mut h);
    assert_eq!(a.nav.tab(), Tab::Sensors);
    a.ask(false);
    a.ask(false);
    assert_eq!(asked.try_iter().collect::<Vec<_>>(), [detail(true)], "once");
    a.on_event(key(KeyCode::Char('r')), &mut h);
    assert_eq!(asked.try_recv(), Ok(Request::Refresh));

    a.ask(true);
    assert!(asked.try_recv().is_err(), "its mini view needs the same");
    a.on_event(wheel(false), &mut h);
    a.on_event(wheel(false), &mut h);
    a.ask(true);
    assert_eq!(asked.try_recv(), Ok(detail(false)), "Energy's mini view");
    to_sensors(&mut a, &mut h);
    a.ask(false);
    a.on_event(Event::FocusLost, &mut h);
    a.seen(Seen::Hidden);
    a.ask(false);
    let both: Vec<_> = asked.try_iter().collect();
    assert_eq!(both, [detail(true), detail(false)], "back, then hidden");
    a.dirty = false;
    a.feed(reading(10.0));
    assert!(!a.dirty, "hidden, a reading is kept, not drawn");
}

fn wheel(down: bool) -> Event {
    use ratatui::crossterm::event::{MouseEvent, MouseEventKind};
    Event::Mouse(MouseEvent {
        kind: if down {
            MouseEventKind::ScrollDown
        } else {
            MouseEventKind::ScrollUp
        },
        column: 0,
        row: 0,
        modifiers: KeyModifiers::NONE,
    })
}

/// From Energy's mini view to Sensors', past System where it exists.
fn to_sensors(a: &mut App, h: &mut Fake) {
    while a.nav.tab() != Tab::Sensors {
        a.on_event(wheel(true), h);
    }
}

fn mini_frame(a: &mut App) -> String {
    let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(30, 4)).unwrap();
    t.draw(|f| a.draw(f, chrono::Utc::now(), true)).unwrap();
    aegis::ui::mini::current().expect("a view").says()
}

/// The mini mode: the wheel goes from view to view and stops at the ends.
#[test]
fn the_wheel_turns_the_mini_views() {
    let mut a = app();
    let mut h = Fake::new();
    a.ask(true);
    assert!(mini_frame(&mut a).contains("Hoy"), "Energy, from Home");
    a.dirty = false;
    a.on_event(wheel(false), &mut h);
    assert!(!a.dirty, "nothing before Energy");
    assert_eq!(a.nav.tab(), Tab::Home, "Home stays under it");

    a.on_event(wheel(true), &mut h);
    assert!(a.dirty);
    if Tab::System.available() {
        assert_eq!(a.nav.tab(), Tab::System);
        a.ask(true);
        assert!(mini_frame(&mut a).contains("—"), "nothing read yet");
        a.dirty = false;
        a.on_event(right_click(0, 0), &mut h);
        assert!(a.dirty, "another part leads");
    }
    to_sensors(&mut a, &mut h);
    assert_eq!(a.nav.tab(), Tab::Sensors, "where the full window opens");
    assert!(mini_frame(&mut a).contains("VRAM"));
    a.dirty = false;
    a.feed(reading(10.0));
    assert!(a.dirty, "a reading shows there");
    a.dirty = false;
    a.on_event(wheel(true), &mut h);
    if Tab::Disk.available() {
        assert_eq!(a.nav.tab(), Tab::Disk);
        a.ask(true);
        assert!(mini_frame(&mut a).contains("libres"));
        a.dirty = false;
        a.on_event(wheel(true), &mut h);
        assert!(!a.dirty, "nothing after Disk");
        a.on_event(wheel(false), &mut h);
    }
    assert_eq!(a.nav.tab(), Tab::Sensors, "the last one, or back on it");

    a.on_event(wheel(false), &mut h);
    a.on_event(wheel(false), &mut h);
    assert_eq!(a.nav.tab(), Tab::Energy);
    assert!(mini_frame(&mut a).contains("Hoy"));
    a.dirty = false;
    a.feed(reading(50.0));
    assert!(!a.dirty, "and not here");
}

/// Outside the mini mode the wheel changes no tab.
#[test]
fn the_wheel_changes_no_tab_in_the_full_window() {
    let mut a = app();
    let mut h = Fake::new();
    a.on_event(key(KeyCode::Char('1')), &mut h);
    a.ask(false);
    a.on_event(wheel(true), &mut h);
    assert_eq!(a.nav.tab(), Tab::Energy);
}

/// The other part is one arrow away only when both do not fit, and Esc goes
/// Home.
#[test]
fn sensors_uses_the_arrows_only_when_one_part_shows() {
    use aegis::modules::sensors::Part;
    let mut a = app();
    let mut h = Fake::new();
    a.on_event(key(KeyCode::Char('3')), &mut h);
    frame(&mut a, 112, 35);
    a.on_event(key(KeyCode::Right), &mut h);
    assert_eq!(a.sensors.part, Part::Cpu, "both are on screen");

    let rows = frame(&mut a, 60, 21);
    assert!(rows[1].contains(" 3 Sensores "), "{}", rows[1]);
    let x = rows[3].chars().position(|c| c == '›').unwrap() as u16;
    a.on_event(key(KeyCode::Right), &mut h);
    assert_eq!(a.sensors.part, Part::Gpu);
    a.on_event(key(KeyCode::Left), &mut h);
    assert_eq!(a.sensors.part, Part::Cpu);
    frame(&mut a, 60, 21);
    a.on_event(
        Event::Mouse(ratatui::crossterm::event::MouseEvent {
            kind: ratatui::crossterm::event::MouseEventKind::Down(
                ratatui::crossterm::event::MouseButton::Left,
            ),
            column: x,
            row: 3,
            modifiers: KeyModifiers::NONE,
        }),
        &mut h,
    );
    assert_eq!(a.sensors.part, Part::Gpu, "a click on its name");
    a.on_event(key(KeyCode::Esc), &mut h);
    assert_eq!(a.nav.tab(), Tab::Home);
}

#[cfg(any(target_os = "linux", windows))]
fn apps() -> ModuleEvent {
    ModuleEvent::Processes(hw::apps::group(&[], &hw::apps::Totals::default()))
}

/// What is written in the search is text: no digit changes the tab, no `q`
/// hides the window, no `c` or `p` changes the colours or the price.
#[cfg(any(target_os = "linux", windows))]
#[test]
fn the_search_takes_every_key() {
    let mut a = app();
    let mut h = Fake::new();
    a.on_event(key(KeyCode::Char('2')), &mut h);
    assert_eq!(a.nav.tab(), Tab::System);
    let (mode, price) = (a.theme.mode(), a.price);
    for word in ["python3", "placquer", "01234 l r q"] {
        a.on_event(key(KeyCode::Char('/')), &mut h);
        for c in word.chars() {
            a.on_event(key(KeyCode::Char(c)), &mut h);
        }
        let shown = frame(&mut a, 92, 27).join("\n");
        assert!(shown.contains(&format!("/ {word}▏")), "{shown}");
        a.on_event(key(KeyCode::Backspace), &mut h);
        assert_eq!(a.nav.tab(), Tab::System, "Backspace deletes a letter");
        a.on_event(key(KeyCode::Esc), &mut h);
        assert_eq!(a.nav.tab(), Tab::System, "Esc clears the search");
    }
    assert_eq!((h.quits, a.theme.mode(), a.price), (0, mode, price));

    a.on_event(key(KeyCode::Char('q')), &mut h);
    assert_eq!(h.quits, 1, "out of the search, q is q");
    a.on_event(key(KeyCode::Esc), &mut h);
    assert_eq!(a.nav.tab(), Tab::Home);
}

fn click(x: u16, y: u16) -> Event {
    Event::Mouse(ratatui::crossterm::event::MouseEvent {
        kind: ratatui::crossterm::event::MouseEventKind::Down(
            ratatui::crossterm::event::MouseButton::Left,
        ),
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    })
}

/// Leaving with a click on another tab ends the search, not what it found:
/// back on System, the keys are keys again.
#[cfg(any(target_os = "linux", windows))]
#[test]
fn another_tab_ends_the_search() {
    let mut a = app();
    let mut h = Fake::new();
    a.on_event(key(KeyCode::Char('2')), &mut h);
    a.on_event(key(KeyCode::Char('/')), &mut h);
    a.on_event(key(KeyCode::Char('x')), &mut h);
    let rows = frame(&mut a, 92, 27);
    let x = rows[1].find(" 3 Sensores ").unwrap();
    let x = rows[1][..x].chars().count() as u16 + 2;
    a.on_event(click(x, 1), &mut h);
    assert_eq!(a.nav.tab(), Tab::Sensors);
    a.on_event(key(KeyCode::Char('2')), &mut h);
    assert_eq!(a.nav.tab(), Tab::System);
    let shown = frame(&mut a, 92, 27).join("\n");
    assert!(shown.contains("/ x") && !shown.contains("/ x▏"), "{shown}");
    a.on_event(key(KeyCode::Char('q')), &mut h);
    assert_eq!(h.quits, 1, "q is q");
}

/// The processes are read only while System can be seen; what was read is
/// old by the time it is back.
#[cfg(any(target_os = "linux", windows))]
#[test]
fn the_processes_are_read_only_for_system() {
    let (mut a, asked) = app_and_hardware();
    let mut h = Fake::new();
    let want = |processes, io| {
        Request::Want(hw::Want {
            processes,
            io,
            ..hw::Want::default()
        })
    };
    a.on_event(key(KeyCode::Char('2')), &mut h);
    a.ask(false);
    assert_eq!(asked.try_recv(), Ok(want(true, false)));
    a.dirty = false;
    a.feed(reading(10.0));
    assert!(!a.dirty, "it draws once, with the apps that come next");
    a.feed(apps());
    assert!(a.dirty && !a.system.waiting());

    a.on_event(key(KeyCode::Left), &mut h);
    (0..4).for_each(|_| {
        a.on_event(key(KeyCode::Right), &mut h);
    });
    a.ask(false);
    assert_eq!(asked.try_recv(), Ok(want(true, true)), "the disk's box");

    a.on_event(Event::FocusLost, &mut h);
    a.seen(Seen::Hidden);
    a.ask(false);
    assert_eq!(asked.try_recv(), Ok(want(false, false)), "hidden");
    assert!(a.system.waiting());
    a.dirty = false;
    a.feed(apps());
    assert!(!a.dirty && a.system.waiting(), "one that came late");
}

/// The tab and its figure on Home answer, and the wheel chooses an app.
#[cfg(any(target_os = "linux", windows))]
#[test]
fn system_keeps_its_place() {
    let mut a = app();
    let mut h = Fake::new();
    a.on_event(key(KeyCode::Char('2')), &mut h);
    a.on_event(key(KeyCode::Right), &mut h);
    a.on_event(key(KeyCode::Char('3')), &mut h);
    a.on_event(key(KeyCode::Char('2')), &mut h);
    assert_eq!(a.system.filter, aegis::modules::system::Filter::Cpu);
    a.ask(false);
    a.feed(apps());
    a.dirty = false;
    a.on_event(wheel(true), &mut h);
    assert!(a.dirty);
    assert_eq!(a.nav.tab(), Tab::System);
}

/// An app that can be closed, and the rest.
#[cfg(any(target_os = "linux", windows))]
fn firefox() -> ModuleEvent {
    let p = hw::proc::Proc {
        pid: 10,
        start: 10,
        name: "firefox".into(),
        unit: "/app.slice/app-niri-firefox-10.scope".into(),
        ..Default::default()
    };
    ModuleEvent::Processes(hw::apps::group(&[p], &hw::apps::Totals::default()))
}

/// The dialog is the first layer: no key and no tab gets past it. Confirmed,
/// the order goes out once.
#[cfg(any(target_os = "linux", windows))]
#[test]
fn the_dialog_takes_every_key_and_click() {
    let (mut a, _asked, orders) = app_and_threads();
    let mut h = Fake::new();
    a.on_event(key(KeyCode::Char('2')), &mut h);
    a.ask(false);
    a.feed(firefox());
    a.on_event(key(KeyCode::Char('x')), &mut h);
    assert!(a.system.asking());
    let mode = a.theme.mode();
    for c in "q013c/rx".chars() {
        a.on_event(key(KeyCode::Char(c)), &mut h);
    }
    assert!(a.system.asking());
    assert_eq!(
        (h.quits, a.nav.tab(), a.theme.mode()),
        (0, Tab::System, mode)
    );

    let rows = frame(&mut a, 92, 27);
    let x = rows[1].find(" 3 Sensores ").unwrap();
    let x = rows[1][..x].chars().count() as u16 + 2;
    a.on_event(click(x, 1), &mut h);
    assert_eq!(a.nav.tab(), Tab::System, "a click out of it is a no");
    assert!(!a.system.asking() && orders.try_recv().is_err());

    a.on_event(key(KeyCode::Char('x')), &mut h);
    let rows = frame(&mut a, 92, 27);
    let (y, row) = (0..).zip(&rows).find(|r| r.1.contains("› No ‹")).unwrap();
    let x = row[..row.find("Cerrar").unwrap()].chars().count() as u16;
    a.on_event(click(x, y), &mut h);
    assert_eq!(orders.try_iter().count(), 1);
    a.on_event(key(KeyCode::Down), &mut h);
    assert!(orders.try_recv().is_err(), "once");
}

/// Hidden, in the mini mode or too small to show: nobody can answer a
/// question that cannot be read.
#[cfg(any(target_os = "linux", windows))]
#[test]
fn a_question_out_of_sight_is_a_no() {
    let mut a = app();
    let mut h = Fake::new();
    a.on_event(key(KeyCode::Char('2')), &mut h);
    let ask = |a: &mut App, h: &mut Fake| {
        a.ask(false);
        a.feed(firefox());
        a.on_event(key(KeyCode::Char('x')), h);
        assert!(a.system.asking());
    };
    ask(&mut a, &mut h);
    a.ask(true);
    assert!(!a.system.asking(), "the mini mode");
    ask(&mut a, &mut h);
    frame(&mut a, 50, 10);
    assert!(!a.system.asking(), "too small");
    ask(&mut a, &mut h);
    a.on_event(Event::FocusLost, &mut h);
    assert!(a.system.asking(), "without focus it is still in sight");
    a.seen(Seen::Hidden);
    assert!(!a.system.asking(), "hidden");
}

/// What came of closing is told even when it comes with System away.
#[cfg(any(target_os = "linux", windows))]
#[test]
fn the_outcome_reads_the_list_again() {
    use aegis::hw::{apps::Key, close::Outcome};
    let (mut a, asked, orders) = app_and_threads();
    let mut h = Fake::new();
    a.on_event(key(KeyCode::Char('2')), &mut h);
    a.ask(false);
    a.feed(firefox());
    for k in [KeyCode::Char('x'), KeyCode::Tab, KeyCode::Enter] {
        a.on_event(key(k), &mut h);
    }
    assert_eq!(orders.try_iter().count(), 1);
    asked.try_iter().for_each(drop);
    a.feed(ModuleEvent::Close(
        Key::Unit("firefox".into()),
        Outcome::Closed,
    ));
    assert_eq!(asked.try_recv(), Ok(Request::Refresh));
    assert!(
        frame(&mut a, 92, 27)
            .join("\n")
            .contains("firefox se cerró")
    );
}

fn right_click(x: u16, y: u16) -> Event {
    Event::Mouse(ratatui::crossterm::event::MouseEvent {
        kind: ratatui::crossterm::event::MouseEventKind::Down(
            ratatui::crossterm::event::MouseButton::Right,
        ),
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    })
}

/// A right click reaches System's rows, and nothing anywhere else.
#[cfg(any(target_os = "linux", windows))]
#[test]
fn a_right_click_asks_about_the_app_under_it() {
    let mut a = app();
    let mut h = Fake::new();
    a.on_event(key(KeyCode::Char('2')), &mut h);
    a.ask(false);
    a.feed(firefox());
    let rows = frame(&mut a, 92, 27);
    let y = rows.iter().position(|r| r.contains("firefox")).unwrap() as u16;
    a.on_event(right_click(5, y), &mut h);
    assert!(a.system.asking());
    a.on_event(key(KeyCode::Esc), &mut h);

    a.ask(true);
    a.on_event(right_click(5, 1), &mut h);
    assert!(!a.system.asking(), "the mini mode has no rows");
    a.ask(false);
    a.on_event(key(KeyCode::Char('1')), &mut h);
    a.on_event(right_click(5, y), &mut h);
    assert_eq!(a.nav.tab(), Tab::Energy);
}

/// Disk's keys, and what its thread is told: to load when it is on screen,
/// to start a scan and to stop it.
#[cfg(any(target_os = "linux", windows))]
#[test]
fn the_disk_thread_is_told_what_the_screen_needs() {
    use aegis::disk::run::{End, Report, Walking};
    let (mut a, _asked, _orders, scans) = app_and_disk();
    let mut h = Fake::new();
    a.ask(false);
    a.ask(false);
    let told: Vec<_> = scans.try_iter().collect();
    assert_eq!(told, [Ask::Load], "Home's ring: once");
    a.on_event(key(KeyCode::Char('4')), &mut h);
    assert_eq!(a.nav.tab(), Tab::Disk);
    a.ask(false);
    a.ask(false);
    assert_eq!(scans.try_iter().collect::<Vec<_>>(), [Ask::Load], "once");
    a.on_event(key(KeyCode::Char('r')), &mut h);
    a.on_event(key(KeyCode::Char('s')), &mut h);
    assert_eq!(scans.try_iter().collect::<Vec<_>>(), [Ask::Load, Ask::Scan]);

    let walking = || ModuleEvent::Scan(Report::Walking(Walking::default()));
    a.dirty = false;
    a.feed(walking());
    assert!(a.dirty);
    // it goes on elsewhere, and out of sight, without drawing
    a.on_event(key(KeyCode::Char('1')), &mut h);
    a.dirty = false;
    a.feed(walking());
    assert!(!a.dirty, "Energy does not show it");
    a.on_event(key(KeyCode::Char('4')), &mut h);
    a.on_event(Event::FocusLost, &mut h);
    a.seen(Seen::Hidden);
    a.ask(false);
    a.dirty = false;
    a.feed(walking());
    assert!(!a.dirty && a.disk.scanning());
    assert!(scans.try_recv().is_err(), "hiding does not cancel it");
    a.seen(Seen::Visible);
    a.ask(false);
    assert!(a.dirty);
    assert_eq!(scans.try_recv(), Ok(Ask::Load), "seen again");

    a.on_event(key(KeyCode::Char('s')), &mut h);
    assert_eq!(scans.try_recv(), Ok(Ask::Cancel));
    a.feed(ModuleEvent::Scan(Report::Ended(End::Cancelled)));
    a.on_event(key(KeyCode::Esc), &mut h);
    assert_eq!(a.nav.tab(), Tab::Home);
}

#[cfg(any(target_os = "linux", windows))]
#[test]
fn disk_draws_with_its_bar_and_answers_the_mouse() {
    let (mut a, _asked, _orders, scans) = app_and_disk();
    let mut h = Fake::new();
    a.on_event(key(KeyCode::Char('4')), &mut h);
    assert!(
        frame(&mut a, 60, 20)[9].contains("60×21"),
        "a row more than the screen"
    );
    let lines = frame(&mut a, 60, 21);
    assert!(lines[1].contains("4 Disco"), "{}", lines[1]);
    let bottom = &lines[20];
    let x = bottom[..bottom.find("s escanear").unwrap()].chars().count();
    a.on_event(click(x as u16, 20), &mut h);
    assert_eq!(scans.try_recv(), Ok(Ask::Scan));
    assert!(frame(&mut a, 60, 21)[4].contains("Escaneando"));
    a.on_event(key(KeyCode::Right), &mut h);
    assert_eq!(a.disk.view, aegis::modules::disk::View::Kinds);
    a.ask(true);
    assert!(mini_frame(&mut a).contains("Escaneando"));
}

/// The key that ends the eye's waking also does what it says.
#[test]
fn a_key_rouses_the_eye_and_acts() {
    let mut h = Fake::new();
    let mut a = app();
    a.home.sleep();
    a.on_event(key(KeyCode::Char('1')), &mut h);
    assert!(!a.home.asleep());
    assert_eq!(a.nav.tab(), Tab::Energy);

    let mut a = app();
    a.home.sleep();
    a.on_event(key(KeyCode::Right), &mut h);
    assert!(!a.home.asleep());
    assert_eq!(a.home.sel, 1);
}

/// The mini mode does not show it, so it does not use it up.
#[test]
fn the_mini_mode_leaves_the_eye_asleep() {
    use ratatui::crossterm::event::{MouseEvent, MouseEventKind};
    let mut a = app();
    a.home.sleep();
    a.ask(true);
    let wheel = MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 1,
        row: 1,
        modifiers: KeyModifiers::NONE,
    };
    a.on_event(Event::Mouse(wheel), &mut Fake::new());
    assert!(a.home.asleep());
}

/// What the app draws, as text.
fn screen(a: &mut App, w: u16, h: u16) -> String {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
    term.draw(|f| a.draw(f, chrono::Utc::now(), false)).unwrap();
    let buf = term.backend().buffer().clone();
    let row = |y| (0..w).map(|x| buf[(x, y)].symbol()).collect::<String>();
    (0..h).map(row).collect::<Vec<_>>().join("\n")
}

fn press(a: &mut App, keys: &[KeyCode]) {
    let mut window = Fake::new();
    for &k in keys {
        assert!(a.on_event(key(k), &mut window));
    }
    assert_eq!(window.quits, 0);
}

fn typed(a: &mut App, text: &str) {
    text.chars().for_each(|c| press(a, &[KeyCode::Char(c)]));
}

#[test]
fn the_price_is_set_from_energy() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app();
    a.tariff_file = dir.path().join("tariff");
    press(&mut a, &[KeyCode::Char('1'), KeyCode::Char('e')]);
    assert!(screen(&mut a, 112, 35).contains("COP · peso colombiano"));
    // a dollar, and its price; digits and `q` are the form's
    press(&mut a, &[KeyCode::Right, KeyCode::Down]);
    typed(&mut a, "q0,2x8");
    let shot = screen(&mut a, 112, 35);
    assert!(shot.contains("1.85 kWh = US$0.52"), "{shot}");
    press(&mut a, &[KeyCode::Enter, KeyCode::Enter, KeyCode::Enter]);
    assert_eq!(a.tariff.prices(), (Some(0.28), None));
    let shot = screen(&mut a, 112, 35);
    assert!(
        !shot.contains("Tu tarifa") && shot.contains("@ US$0.28/kWh"),
        "{shot}"
    );

    // Esc forgets what was typed, and does not leave the screen
    press(&mut a, &[KeyCode::Char('e'), KeyCode::Down]);
    typed(&mut a, "7");
    press(&mut a, &[KeyCode::Esc]);
    assert_eq!(a.tariff.prices(), (Some(0.28), None));
    assert_eq!(a.nav.tab(), Tab::Energy);
}

#[test]
fn a_wrong_price_is_not_saved_and_the_form_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app();
    a.tariff_file = dir.path().join("tariff");
    press(&mut a, &[KeyCode::Char('1'), KeyCode::Char('e')]);
    press(&mut a, &[KeyCode::Down, KeyCode::Down]);
    typed(&mut a, "500");
    press(&mut a, &[KeyCode::Down, KeyCode::Enter]);
    let shot = screen(&mut a, 112, 35);
    assert!(shot.contains("falta el valor del kWh"), "{shot}");
    assert!(!a.tariff_file.exists());
    // the file's place is a folder: said, and what was typed stays
    std::fs::create_dir(&a.tariff_file).unwrap();
    press(&mut a, &[KeyCode::Up, KeyCode::Up]);
    typed(&mut a, "900");
    press(&mut a, &[KeyCode::Down, KeyCode::Down, KeyCode::Enter]);
    let shot = screen(&mut a, 112, 35);
    assert!(
        shot.contains("no se guardó") && shot.contains("900"),
        "{shot}"
    );
}

#[test]
fn the_form_fits_the_smallest_window_or_closes() {
    let mut a = app();
    press(&mut a, &[KeyCode::Char('1'), KeyCode::Char('e')]);
    let shot = screen(&mut a, 40, 12);
    assert!(
        shot.contains("Guardar") && shot.contains("Cancelar"),
        "{shot}"
    );
    screen(&mut a, 30, 8);
    assert!(!screen(&mut a, 112, 35).contains("Tu tarifa"));
}

#[test]
fn the_form_answers_to_the_mouse() {
    let mut a = app();
    press(&mut a, &[KeyCode::Char('1')]);
    let click = |a: &mut App, text: &str, inside: &str| {
        let shot = screen(a, 112, 35);
        let rows = shot.lines().enumerate();
        let mut rows = rows.filter(|(_, l)| l.contains(inside));
        let (y, line) = rows.find(|(_, l)| l.contains(text)).expect(text);
        let from = line.find(inside).unwrap();
        let at = from + line[from..].find(text).unwrap();
        let m = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: line[..at].chars().count() as u16,
            row: y as u16,
            modifiers: KeyModifiers::NONE,
        };
        a.on_event(Event::Mouse(m), &mut Fake::new());
    };
    click(&mut a, "Tarifa", "Tarifa");
    click(&mut a, "›", "Moneda");
    assert!(screen(&mut a, 112, 35).contains("USD · dólar"));
    click(&mut a, "‹", "Moneda");
    click(&mut a, "Medidor", "Medidor"); // out of it: nothing
    assert!(screen(&mut a, 112, 35).contains("COP · peso"));
    click(&mut a, "Cancelar", "Cancelar");
    assert!(!screen(&mut a, 112, 35).contains("Tu tarifa"));
}
