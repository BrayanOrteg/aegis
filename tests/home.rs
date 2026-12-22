//! Home: its three sizes, the look following the mouse, the selection and
//! the rest, and a still eye that asks for no frames.

mod pixels;

use aegis::app::{FrameCtx, Now};
use aegis::modules::home::{self, Facts, Go, Home, Kind};
use aegis::screen::Tab;
use aegis::tariff::{Price, Tariff};
use aegis::theme::Theme;
use aegis::ui::wave::Band;
use chrono::{TimeZone, Utc};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::KeyCode;

fn theme() -> Theme {
    Theme::load("/nonexistent/aegis-test/dms-colors.json")
}

fn facts() -> Facts {
    Facts {
        now: Some(Now {
            watts: 263.0,
            band: Band::Max,
        }),
        cpu: Some(12.4),
        gpu: Some(61.0),
        disk: Some(94.7),
    }
}

/// Draws Home at `w`×`h` with `facts()`; returns the text.
fn draw(home: &Home, w: u16, h: u16) -> String {
    let theme = theme();
    let tariff = Tariff::default();
    let ctx = FrameCtx {
        theme: &theme,
        tariff: &tariff,
        now: Utc.with_ymd_and_hms(2026, 12, 9, 18, 30, 0).unwrap(),
        tz: chrono_tz::UTC,
        price: Price::default(),
    };
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| home.render(f, f.area(), &ctx, &facts()))
        .unwrap();
    let buf = term.backend().buffer().clone();
    (0..h)
        .map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Only on Linux: elsewhere System and Disk are still "pronto".
#[cfg(target_os = "linux")]
#[test]
fn snapshots() {
    let home = Home::default();
    insta::assert_snapshot!("home_112x35", draw(&home, 112, 35));
    insta::assert_snapshot!("home_70x24", draw(&home, 70, 24));
    insta::assert_snapshot!("home_60x21", draw(&home, 60, 21));
}

#[test]
fn sizes() {
    assert_eq!(home::kind(84, 24), Kind::Big);
    assert_eq!(home::kind(83, 24), Kind::List);
    assert_eq!(home::kind(84, 23), Kind::List);
    assert_eq!(home::kind(30, 8), Kind::List);
    assert_eq!(home::kind(29, 8), Kind::Refuse);
    let small = draw(&Home::default(), 34, 8);
    assert!(
        small.contains("1 Energía") && small.contains("263 W"),
        "{small}"
    );
}

/// The selection is a 2×2 grid when big; Enter opens what exists.
#[test]
fn arrows_select_and_enter_opens_what_exists() {
    let mut h = Home::default();
    draw(&h, 112, 35);
    assert_eq!(h.on_key(KeyCode::Enter, 0.0), Go::Open(Tab::Energy));
    assert_eq!(h.on_key(KeyCode::Right, 0.0), Go::Redraw);
    assert_eq!(home::DESTS[h.sel], Tab::System);
    assert_eq!(h.on_key(KeyCode::Down, 0.0), Go::Redraw);
    assert_eq!(home::DESTS[h.sel], Tab::Disk);
    let there = Tab::Disk.available();
    let open = if there { Go::Open(Tab::Disk) } else { Go::None };
    assert_eq!(h.on_key(KeyCode::Enter, 0.0), open, "if this system has it");
    assert_eq!(h.on_key(KeyCode::Char('p'), 0.0), Go::Ignored);
    assert_eq!(h.on_key(KeyCode::Esc, 0.0), Go::Ignored);
}

/// Runs the eye until it is still, at 20 frames a second from `t`; returns
/// the time it stopped and how many frames moved it.
fn settle(h: &mut Home, mut t: f64) -> (f64, usize) {
    let mut frames = 0;
    while let Some(w) = h.wait(t) {
        assert!(w <= home::REST + 1e-9, "never waits longer than the rest");
        t += w.max(0.05);
        frames += usize::from(h.animate(t));
        assert!(t < 60.0, "it settles");
    }
    (t, frames)
}

#[test]
fn the_eye_follows_the_mouse_then_rests() {
    let mut h = Home::default();
    draw(&h, 112, 35);
    assert_eq!(h.wait(0.0), None, "still: no frames");
    h.on_motion(0, 17, 1.0);
    assert!(h.gaze.target.0 < -0.9, "to the left: {:?}", h.gaze.target);
    assert!(h.wait(1.0).is_some());
    let mut t = 1.0;
    while h.gaze.moving() {
        t += 0.05;
        h.animate(t);
    }
    assert_eq!(h.gaze.at, h.gaze.target);
    let (stopped, frames) = settle(&mut h, t);
    assert!(stopped >= 1.0 + home::REST, "rests after {}", home::REST);
    assert!(frames > 0);
    assert_eq!(h.gaze.at, (0.0, 0.0), "the resting look");
    assert_eq!(h.wait(stopped), None);
}

#[test]
fn the_eye_looks_at_the_selection() {
    let mut h = Home::default();
    draw(&h, 112, 35);
    h.on_key(KeyCode::Down, 0.0); // Sensores, bottom left
    let (x, y) = h.gaze.target;
    assert!(x < 0.0 && y > 0.0, "{x} {y}");
    h.on_key(KeyCode::Right, 0.1); // Disco, bottom right
    let (x, y) = h.gaze.target;
    assert!(x > 0.0 && y > 0.0, "{x} {y}");
}

/// New data costs a frame only when a figure reads differently.
#[test]
fn only_a_figure_that_changed_is_drawn_again() {
    let h = Home::default();
    assert!(h.outdated(&facts()), "nothing drawn yet");
    draw(&h, 112, 35);
    let mut f = facts();
    f.cpu = Some(12.3);
    assert!(!h.outdated(&f), "still 12 %");
    f.cpu = Some(13.0);
    assert!(h.outdated(&f));
    f.cpu = None;
    assert!(h.outdated(&f), "gone: a dash");
}

#[test]
fn a_click_on_a_destination_opens_it() {
    let mut h = Home::default();
    let text = draw(&h, 112, 35);
    let row = text.lines().position(|l| l.contains("1 Energía")).unwrap();
    let col = text
        .lines()
        .nth(row)
        .unwrap()
        .chars()
        .position(|c| c == '1')
        .unwrap();
    assert_eq!(
        h.on_click(col as u16, row as u16, 0.0),
        Go::Open(Tab::Energy)
    );
    assert_eq!(h.on_click(0, 0, 0.0), Go::None);
}

/// Past its largest size the eye stays put and the boxes stay beside it.
#[test]
fn the_eye_stops_growing_with_the_window() {
    let ink = |text: &str| {
        let xs: Vec<usize> = text
            .lines()
            .flat_map(|l| {
                l.chars()
                    .enumerate()
                    .filter(|(_, c)| ('\u{2801}'..='\u{28ff}').contains(c))
                    .map(|(x, _)| x)
            })
            .collect();
        xs.iter().max().unwrap() - xs.iter().min().unwrap()
    };
    let big = draw(&Home::default(), 281, 64);
    let huge = draw(&Home::default(), 400, 90);
    assert!(ink(&big) <= home::EYE_MAX.0 as usize);
    assert_eq!(ink(&big), ink(&huge));
    let row = big.lines().find(|l| l.contains("1 Energía")).unwrap();
    let start = row.chars().position(|c| c == '1').unwrap();
    assert!(
        start > 80,
        "the boxes stay by the eye, not at the edge: {start}"
    );
}

#[test]
fn the_desktops_colours_do_not_reach_the_eye() {
    use aegis::theme::{Mode, Role};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dms-colors.json");
    let desktop =
        r##"{"mode":"dark","colors":{"dark":{"background":"#123456","primary":"#ABCDEF"}}}"##;
    std::fs::write(&path, desktop).unwrap();
    let mut theme = Theme::load(&path);
    let cells = |theme: &Theme| {
        let tariff = Tariff::default();
        let ctx = FrameCtx {
            theme,
            tariff: &tariff,
            now: Utc.with_ymd_and_hms(2026, 12, 9, 18, 30, 0).unwrap(),
            tz: chrono_tz::UTC,
            price: Price::default(),
        };
        let mut term = Terminal::new(TestBackend::new(112, 35)).unwrap();
        let home = Home::default();
        term.draw(|f| home.render(f, f.area(), &ctx, &facts()))
            .unwrap();
        let buf = term.backend().buffer().clone();
        let eye = |c: &&ratatui::buffer::Cell| ("⠁"..="⣿").contains(&c.symbol());
        buf.content()
            .iter()
            .filter(eye)
            .map(|c| c.fg)
            .collect::<Vec<_>>()
    };
    theme.start_fixed();
    let (fixed, accent) = (cells(&theme), theme.roles().get(Role::Accent));
    theme.toggle();
    assert_eq!(theme.mode(), Mode::Dynamic);
    assert_ne!(theme.roles().get(Role::Accent), accent);
    assert!(!fixed.is_empty());
    assert_eq!(cells(&theme), fixed);
}

/// Runs the waking at 20 frames a second, drawing each one; returns when it
/// ended and where the eye looked.
fn wake(h: &mut Home, w: u16, height: u16) -> (f64, Vec<(f64, f64)>) {
    let (mut t, mut looks) = (10.0, Vec::new());
    draw(h, w, height);
    while let Some(wait) = h.wait(t) {
        t += wait;
        assert!(h.animate(t), "every step of it is drawn");
        draw(h, w, height);
        if looks.last() != Some(&h.gaze.target) {
            looks.push(h.gaze.target);
        }
        assert!(t < 20.0, "it ends");
    }
    (t - 10.0, looks)
}

#[test]
fn the_eye_wakes_once_and_looks_at_each_destination() {
    // in the list they are all under the eye, one same look
    for (w, height, all) in [(112, 35, 6), (60, 21, 3)] {
        let mut h = Home::default();
        h.sleep();
        assert!(h.asleep());
        let shut = draw(&h, w, height);
        let (took, looks) = wake(&mut h, w, height);
        assert!(took < 3.0, "{took}");
        assert_ne!(draw(&h, w, height), shut);
        assert_eq!(draw(&h, w, height), draw(&Home::default(), w, height));
        assert_eq!(looks.first(), Some(&(0.0, 0.0)));
        assert_eq!(looks.last(), Some(&(0.0, 0.0)), "and rests");
        assert_eq!(looks.len(), all, "the destinations between: {looks:?}");
        assert_eq!(h.wait(100.0), None, "once");
    }
}

#[test]
fn a_waking_eye_is_roused_but_not_by_the_pointer() {
    let mut h = Home::default();
    h.sleep();
    draw(&h, 112, 35);
    h.animate(0.0);
    h.animate(2.0);
    let looking = h.gaze.target;
    h.on_motion(0, 34, 2.0);
    assert_eq!(h.gaze.target, looking);
    assert!(h.rouse());
    assert!(!h.rouse(), "it was awake");
    let (_, frames) = settle(&mut h, 2.0);
    assert!(frames > 0, "it goes to rest");
    assert_eq!(draw(&h, 112, 35), draw(&Home::default(), 112, 35));
}

/// `cargo test --release --test home -- --ignored --nocapture`
#[test]
#[ignore = "a measure, not a check"]
fn what_the_waking_costs() {
    for (w, height) in [(112, 35), (281, 64)] {
        let mut h = Home::default();
        h.sleep();
        let began = std::time::Instant::now();
        wake(&mut h, w, height);
        println!("{w}x{height}: {:?} in all", began.elapsed());
    }
}

/// The options are not there until the Geass has flown past.
#[test]
fn the_destinations_obey_the_geass() {
    for (w, height) in [(112, 35), (60, 21)] {
        let mut h = Home::default();
        h.sleep();
        let named = |h: &Home| draw(h, w, height).contains("4 Disco");
        let ink = |h: &Home| {
            let text = draw(h, w, height);
            let dots = |c: &char| ('\u{2801}'..='\u{28ff}').contains(c);
            text.chars().filter(dots).count()
        };
        assert!(!named(&h), "the eye is alone");
        h.animate(10.0);
        let mut most = 0;
        for i in 1..=51 {
            h.animate(10.0 + f64::from(i) / 30.0);
            assert!(!named(&h), "frame {i}");
            most = most.max(ink(&h));
        }
        let all = usize::from(w) * usize::from(height);
        assert!(most > all / 2, "it fills the screen: {most} of {all}");
        for i in 52..=95 {
            h.animate(10.0 + f64::from(i) / 30.0);
        }
        assert!(named(&h) && !h.waking_up());
    }
}

/// `AEGIS_SHOTS=/some/folder cargo test --test home -- --ignored pictures`
#[test]
#[ignore = "writes pictures to look at"]
fn pictures() {
    for (name, size) in [("home", (112, 35)), ("home-min", (60, 21))] {
        let mut h = Home::default();
        h.sleep();
        let save = |h: &Home, name: &str| {
            pixels::save(name, size, |theme, f| {
                let tariff = Tariff::default();
                let ctx = FrameCtx {
                    theme,
                    tariff: &tariff,
                    now: Utc.with_ymd_and_hms(2026, 12, 9, 18, 30, 0).unwrap(),
                    tz: chrono_tz::UTC,
                    price: Price::default(),
                };
                h.render(f, f.area(), &ctx, &facts());
            });
        };
        save(&h, &format!("{name}-00"));
        for i in 0..=90 {
            h.animate(10.0 + f64::from(i) / 30.0);
            if i % 3 == 0 {
                save(&h, &format!("{name}-{i:02}"));
            }
        }
        save(&h, &format!("{name}-end"));
    }
}
