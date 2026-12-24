//! The System screen: one list per box, its sizes, the open app, the search
//! and the selection. Drawn from made-up apps and a fixed clock.

mod pixels;

use aegis::app::{Action, FrameCtx};
use aegis::hw::apps::{App, Key, Rules, Totals, group_as};

/// Made-up processes shaped as on Linux, grouped by its rules on any system.
fn group(procs: &[aegis::hw::proc::Proc], totals: &Totals) -> Vec<App> {
    group_as(Rules::Linux, procs, totals)
}
use aegis::hw::close::{Id, Outcome};
use aegis::hw::proc::{GpuUse, Proc};
use aegis::hw::{Cpu, DiskIo, Gpu, Hardware, KEPT, Ram, Sample, Space};
use aegis::modules::system::{Filter, System};
use aegis::tariff::{Price, Tariff};
use aegis::theme::Theme;
use chrono::{TimeZone, Utc};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

const GIB: u64 = 1 << 30;
const MIB: u64 = 1 << 20;

fn now() -> i64 {
    Utc.with_ymd_and_hms(2026, 12, 13, 20, 36, 0)
        .unwrap()
        .timestamp()
}

fn reading(i: usize) -> Sample {
    let x = i as f64 / KEPT as f64;
    Sample {
        t: now() - 2 * (KEPT - 1 - i) as i64,
        cpu: Cpu {
            name: None,
            load: Some(45.0 * x),
            temp: Some(40.0 + 45.0 * x),
        },
        ram: Ram {
            used: Some(12 * GIB),
            total: Some(32 * GIB),
            swap: Some(GIB / 2),
        },
        gpu: Gpu {
            load: Some(99.0 * x),
            vram_used: Some(7 * GIB),
            vram_total: Some(16 * GIB),
            edge: Some(62.0),
            ..Gpu::default()
        },
        disk_io: Some(DiskIo {
            read: 12e6 * x,
            written: 340e3,
        }),
        space: Some(Space {
            total: 900 * GIB,
            free: 61 * GIB,
            available: 61 * GIB,
        }),
        ..Sample::default()
    }
}

fn hardware() -> Hardware {
    let mut hw = Hardware::default();
    (0..KEPT).for_each(|i| hw.apply(reading(i)));
    hw
}

/// A process of the app `name`: its CPU and busiest engine, its memories in
/// MiB, and the kB/s it reads.
fn proc(pid: i32, name: &str, cpu: f64, mem: u64, gpu: f64, vram: u64, read: f64) -> Proc {
    Proc {
        pid,
        pgrp: pid,
        session: pid,
        start: pid as u64,
        name: name.into(),
        unit: format!("/app.slice/app-{name}-1.scope"),
        cpu: Some(cpu),
        time: 60.0 * f64::from(pid),
        mem: Some(mem * MIB),
        gpu: Some(GpuUse {
            engines: Some([gpu, 0.0, 0.0, 0.0]),
            vram: vram * MIB,
        }),
        io: Some(DiskIo {
            read: read * 1e3,
            written: 0.0,
        }),
        ..Proc::default()
    }
}

/// A game, a browser of three processes, a model, another user's service
/// and some small ones.
fn procs() -> Vec<Proc> {
    let mut v = vec![
        proc(10, "firefox", 1.2, 900, 2.0, 350, 0.0),
        Proc {
            name: "Isolated Web Co".into(),
            ..proc(11, "firefox", 0.8, 1400, 0.0, 0, 120.0)
        },
        Proc {
            name: "RDD Process".into(),
            ..proc(12, "firefox", 0.0, 90, 0.0, 56, 0.0)
        },
        proc(20, "RDR2.exe", 34.4, 3578, 92.9, 4868, 11_000.0),
        proc(30, "niri", 1.2, 23, 0.8, 56, 0.0),
        Proc {
            unit: "/system.slice/ollama.service".into(),
            gpu: None,
            io: None,
            ..proc(40, "ollama", 0.0, 14, 0.0, 0, 0.0)
        },
    ];
    for i in 0..20 {
        v.push(proc(100 + i, &format!("small{i:02}"), 0.0, 5, 0.0, 0, 0.0));
    }
    v
}

fn apps(procs: &[Proc]) -> Vec<App> {
    group(procs, &Totals::from(&reading(KEPT - 1)))
}

fn system() -> System {
    let mut s = System::default();
    s.apply(apps(&procs()));
    s
}

fn with_ctx(at: i64, f: impl FnOnce(&FrameCtx)) {
    let theme = Theme::load("/nonexistent/aegis-test/dms-colors.json");
    f(&FrameCtx {
        theme: &theme,
        tariff: &Tariff::default(),
        now: Utc.timestamp_opt(at, 0).unwrap(),
        tz: chrono_tz::UTC,
        price: Price::default(),
    });
}

fn draw_at(s: &System, at: i64, w: u16, h: u16) -> Buffer {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    with_ctx(at, |ctx| {
        term.draw(|f| s.render(f, f.area(), ctx, &hardware()))
            .unwrap();
    });
    term.backend().buffer().clone()
}

fn text(buf: &Buffer) -> String {
    let a = buf.area;
    (0..a.height)
        .map(|y| (0..a.width).map(|x| buf[(x, y)].symbol()).collect())
        .collect::<Vec<String>>()
        .join("\n")
}

fn shot(s: &System, w: u16, h: u16) -> String {
    text(&draw_at(s, now(), w, h))
}

/// The line the selection is on.
fn selected(s: &System) -> String {
    let buf = draw_at(s, now(), 92, 26);
    let y = (0..26)
        .find(|&y| buf[(2, y)].symbol() == "►")
        .expect("no selection");
    (3..90)
        .map(|x| buf[(x, y)].symbol())
        .collect::<String>()
        .split("  ")
        .next()
        .unwrap()
        .to_string()
}

fn press(s: &mut System, code: KeyCode) -> Action {
    s.on_key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn write(s: &mut System, text: &str) {
    text.chars().for_each(|c| {
        press(s, KeyCode::Char(c));
    });
}

#[test]
fn snapshots_by_filter() {
    let mut s = system();
    insta::assert_snapshot!("system_112x34", shot(&s, 112, 34));
    for name in ["cpu", "gpu", "ram", "disk"] {
        press(&mut s, KeyCode::Right);
        insta::assert_snapshot!(format!("system_{name}_92x26"), shot(&s, 92, 26));
    }
    assert_eq!(press(&mut s, KeyCode::Right), Action::None, "the last one");
    insta::assert_snapshot!("system_disk_60x20", shot(&s, 60, 20));
}

/// Enter shows an app's processes under it, and Esc undoes one thing at a
/// time before it leaves for Home.
#[test]
fn esc_undoes_the_search_the_app_and_the_filter() {
    let mut s = system();
    press(&mut s, KeyCode::Right);
    press(&mut s, KeyCode::Right);
    press(&mut s, KeyCode::Char('/'));
    write(&mut s, "fire");
    press(&mut s, KeyCode::Enter);
    press(&mut s, KeyCode::Enter);
    insta::assert_snapshot!("system_open_found_60x20", shot(&s, 60, 20));

    assert_eq!(press(&mut s, KeyCode::Esc), Action::Redraw);
    let all = shot(&s, 92, 26);
    assert!(all.contains("niri") && all.contains("RDD Process"), "{all}");
    assert_eq!(press(&mut s, KeyCode::Esc), Action::Redraw);
    assert!(!shot(&s, 92, 26).contains("RDD Process"));
    assert_eq!(s.filter, Filter::Gpu);
    assert_eq!(press(&mut s, KeyCode::Backspace), Action::Redraw);
    assert_eq!(s.filter, Filter::None);
    assert_eq!(press(&mut s, KeyCode::Esc), Action::Ignored, "to Home");
}

/// The selection is an app, not a line.
#[test]
fn the_selection_follows_its_app() {
    let mut s = system();
    assert_eq!(selected(&s), "RDR2.exe", "the first, until one is chosen");
    press(&mut s, KeyCode::Down);
    press(&mut s, KeyCode::Down);
    assert_eq!(selected(&s), "niri");

    let mut busy = procs();
    busy[4].cpu = Some(60.0);
    s.apply(apps(&busy));
    assert_eq!(selected(&s), "niri", "now the first line");
    press(&mut s, KeyCode::Down);
    assert_eq!(selected(&s), "RDR2.exe", "the line under it");

    // It ends: the one that took its place, and that one from then on.
    let left: Vec<Proc> = busy.iter().filter(|p| p.pid != 20).cloned().collect();
    s.apply(apps(&left));
    assert_eq!(selected(&s), "firefox");
    let mut idle = left.clone();
    idle[0].cpu = Some(0.0);
    idle[1].cpu = Some(0.0);
    s.apply(apps(&idle));
    assert_eq!(selected(&s), "firefox");
}

/// Another box starts at its heaviest app.
#[test]
fn a_filter_starts_at_the_top() {
    let mut s = system();
    (0..4).for_each(|_| {
        press(&mut s, KeyCode::Down);
    });
    press(&mut s, KeyCode::Right);
    assert_eq!(selected(&s), "RDR2.exe");
}

/// "otros" is on the last line, whatever does not fit above it.
#[test]
fn the_rest_is_always_in_sight() {
    let mut s = system();
    let rest_line = |s: &System| {
        let shot = shot(s, 60, 20);
        let last = shot.lines().nth(18).unwrap().to_string();
        assert!(last.contains("otros / sin acceso"), "{shot}");
        shot
    };
    assert!(rest_line(&s).contains("1–14 de 24"));
    press(&mut s, KeyCode::PageDown);
    press(&mut s, KeyCode::PageDown);
    assert!(rest_line(&s).contains("11–24 de 24"));
    press(&mut s, KeyCode::End);
    assert_eq!(selected(&s), "otros / sin acceso");
    assert_eq!(press(&mut s, KeyCode::Down), Action::Redraw);
    assert_eq!(selected(&s), "RDR2.exe", "it goes round");
    press(&mut s, KeyCode::Up);
    assert_eq!(selected(&s), "otros / sin acceso");
    press(&mut s, KeyCode::PageDown);
    assert_eq!(selected(&s), "otros / sin acceso", "a page does not");
    s.on_wheel(true);
    assert_eq!(selected(&s), "RDR2.exe", "nor stops the wheel");
    s.on_wheel(false);
    assert_eq!(selected(&s), "otros / sin acceso");
    press(&mut s, KeyCode::Home);
    assert_eq!(selected(&s), "RDR2.exe");
}

/// A click on a box filters by it and another one stops; on a row it selects,
/// and twice opens.
#[test]
fn the_mouse() {
    let mut s = system();
    let place = |s: &System, what: &str| {
        let shot = shot(s, 92, 26);
        let (y, line) = shot
            .lines()
            .enumerate()
            .find(|(_, l)| l.contains(what))
            .unwrap();
        let x = line[..line.find(what).unwrap()].chars().count();
        (x as u16, y as u16)
    };
    let (x, y) = place(&s, "/ 16.0 GB");
    assert!(s.on_click(x, y, false));
    assert_eq!(s.filter, Filter::Gpu);
    assert!(s.on_click(x, y, false));
    assert_eq!(s.filter, Filter::None);

    let (x, y) = place(&s, "firefox");
    s.on_click(x, y, false);
    assert_eq!(selected(&s), "firefox");
    assert!(!shot(&s, 92, 26).contains("RDD Process"));
    s.on_click(x, y, true);
    assert!(shot(&s, 92, 26).contains("RDD Process"));

    let (x, y) = place(&s, "/ buscar");
    s.on_click(x, y, false);
    write(&mut s, "q4");
    assert!(shot(&s, 92, 26).contains("/ q4▏"));
    assert!(shot(&s, 92, 26).contains("ninguna app con ese nombre"));
    assert!(!s.on_click(0, 25, false), "nothing there");
}

/// The wheel and the arrows choose while the search is being written.
#[test]
fn the_search_finds_processes_too() {
    let mut s = system();
    press(&mut s, KeyCode::Char('/'));
    write(&mut s, "ISOLATED");
    assert_eq!(selected(&s), "firefox");
    (0..8).for_each(|_| {
        press(&mut s, KeyCode::Backspace);
    });
    s.on_wheel(true);
    assert_eq!(selected(&s), "firefox", "the second of all of them");
    assert!(shot(&s, 92, 26).contains("/ ▏"), "still writing");
}

/// The disk is asked of every process only while its box filters.
#[test]
fn the_disk_is_read_only_when_it_shows() {
    let mut s = system();
    assert!(s.want().processes && !s.want().io);
    (0..4).for_each(|_| {
        press(&mut s, KeyCode::Right);
    });
    assert!(s.want().io);
}

/// Just opened there is no list, and a GPU that stops answering leaves an
/// old one: the screen says which.
#[test]
fn without_a_list_or_with_an_old_one() {
    let s = System::default();
    assert!(s.waiting());
    let empty = shot(&s, 92, 26);
    assert!(empty.contains("leyendo los procesos…"), "{empty}");
    let old = text(&draw_at(&system(), now() + 14, 92, 26));
    assert!(old.contains("no responde · último dato hace 14 s"), "{old}");
    assert!(old.contains("RDR2.exe"));
}

#[test]
fn the_mini_view() {
    let shot = |s: &System| {
        let mut says = String::new();
        with_ctx(now(), |ctx| {
            let view = s.mini(ctx, &hardware());
            assert_eq!(view.clash(), None);
            says = view.says();
        });
        says
    };
    insta::assert_snapshot!("system_mini_30x4", shot(&system()));
    insta::assert_snapshot!("system_mini_no_data", shot(&System::default()));
    let mut s = System::default();
    s.apply(apps(&[proc(
        1,
        "gpu_screen_recorder_gtk",
        100.0,
        120_000,
        100.0,
        15_900,
        0.0,
    )]));
    insta::assert_snapshot!("system_mini_widest", shot(&s));
    // the right button goes round what it is about
    let last = |s: &System| shot(s).lines().last().unwrap().to_string();
    let first = last(&s);
    let mut seen = vec![first.clone()];
    for _ in 0..3 {
        s.next_lead();
        seen.push(last(&s));
    }
    assert!(
        seen[0].ends_with("100 %") && seen[3].ends_with("100 %"),
        "{seen:?}"
    );
    assert!(
        seen[1].ends_with("GB") && seen[2].ends_with("GB"),
        "{seen:?}"
    );
    s.next_lead();
    assert_eq!(last(&s), first);
}

/// Chooses `name` from the search, and leaves the list whole.
fn choose(s: &mut System, name: &str) {
    (0..40).for_each(|_| {
        if selected(s) != name {
            press(s, KeyCode::Down);
        }
    });
    assert_eq!(selected(s), name);
}

/// The dialog opens on "No", says what closes, and holds the list still.
#[test]
fn closing_asks_first() {
    let mut s = system();
    choose(&mut s, "firefox");
    assert_eq!(press(&mut s, KeyCode::Char('x')), Action::Redraw);
    assert!(s.asking());
    insta::assert_snapshot!("system_close_92x26", shot(&s, 92, 26));

    let left: Vec<Proc> = procs().into_iter().filter(|p| p.pid != 20).collect();
    s.apply(apps(&left));
    assert!(shot(&s, 92, 26).contains("RDR2.exe"), "held still");
    assert_eq!(s.on_wheel(true), Action::None);
    press(&mut s, KeyCode::Enter);
    assert!(!s.asking() && s.order().is_none(), "it was a no");
    assert!(
        !shot(&s, 92, 26).contains("RDR2.exe"),
        "and the list goes on"
    );
}

/// Yes: its root is asked, the row says so, and one that stays may be forced
/// after another question.
#[test]
fn one_that_does_not_answer_can_be_forced() {
    let mut s = system();
    choose(&mut s, "firefox");
    let yes = |s: &mut System| {
        press(s, KeyCode::Char('x'));
        press(s, KeyCode::Right);
        press(s, KeyCode::Enter);
        s.order()
    };
    let order = yes(&mut s).expect("confirmed");
    assert_eq!((order.force, order.all.len()), (false, 3));
    assert!(shot(&s, 92, 26).contains("○ cerrando…"));
    press(&mut s, KeyCode::Char('x'));
    assert!(!s.asking(), "once is enough");
    assert!(shot(&s, 92, 26).contains("ya se le pidió a firefox que cierre"));

    s.closed(&order.key, Outcome::Alive);
    let stuck = shot(&s, 60, 20);
    assert!(stuck.contains("firefox · no responde"), "{stuck}");
    press(&mut s, KeyCode::Char('x'));
    insta::assert_snapshot!("system_force_60x20", shot(&s, 60, 20));
    press(&mut s, KeyCode::Esc);

    // it started one more since: that one ends too
    let mut more = procs();
    more.push(proc(13, "firefox", 0.0, 10, 0.0, 0, 0.0));
    s.apply(apps(&more));
    let order = yes(&mut s).expect("confirmed");
    assert_eq!((order.force, order.to.len()), (true, 4));
    s.closed(&order.key, Outcome::Closed);
    assert!(shot(&s, 92, 26).contains("firefox se cerró"));
    press(&mut s, KeyCode::Down);
    assert!(shot(&s, 92, 26).contains("Apps por CPU"), "a key clears it");
}

/// It ended, and another with its name came, while the question was open.
#[test]
fn a_later_app_with_the_same_name_is_not_closed() {
    let mut s = system();
    choose(&mut s, "firefox");
    press(&mut s, KeyCode::Char('x'));
    press(&mut s, KeyCode::Tab);
    let mut later = procs();
    later[..3].iter_mut().for_each(|p| p.start += 1000);
    s.apply(apps(&later));
    press(&mut s, KeyCode::Enter);
    assert_eq!(s.order(), None);
    assert!(shot(&s, 92, 26).contains("ya no estaba abierta"));
}

/// What was not forced and ended late is not "no responde" for ever.
#[test]
fn one_that_ends_late_is_forgotten() {
    let mut s = system();
    choose(&mut s, "firefox");
    press(&mut s, KeyCode::Char('x'));
    press(&mut s, KeyCode::Tab);
    press(&mut s, KeyCode::Enter);
    let order = s.order().unwrap();
    let first = Id { pid: 10, start: 10 };
    assert!(order.to.contains(&first) && order.key == Key::Unit("firefox".into()));
    s.closed(&order.key, Outcome::Alive);
    let without: Vec<Proc> = procs().into_iter().skip(3).collect();
    s.apply(apps(&without));
    s.apply(apps(&procs()));
    assert!(!shot(&s, 92, 26).contains("● no responde"));
}

#[test]
fn the_rest_cannot_be_closed() {
    let mut s = system();
    press(&mut s, KeyCode::End);
    press(&mut s, KeyCode::Char('x'));
    assert!(!s.asking());
    assert!(shot(&s, 60, 20).contains("no se cierra: no es una app"));
    press(&mut s, KeyCode::Char('/'));
    press(&mut s, KeyCode::Char('x'));
    assert!(
        shot(&s, 60, 20).contains("/ x▏"),
        "in the search it is text"
    );
}

/// The mouse alone: a right click on a row opens its menu, whose item is
/// what `x` would do, and one that did not answer is offered to be forced.
/// `x cerrar` in the bottom line is `x`.
#[test]
fn the_mouse_closes_too() {
    let mut s = system();
    let place = |s: &System, what: &str| {
        let shot = shot(s, 92, 26);
        let (y, line) = shot
            .lines()
            .enumerate()
            .find(|(_, l)| l.contains(what))
            .unwrap();
        let x = line[..line.find(what).unwrap()].chars().count();
        (x as u16, y as u16)
    };
    let (x, y) = place(&s, "niri");
    assert!(s.on_right_click(x, y));
    assert!(s.asking() && selected(&s) == "niri");
    insta::assert_snapshot!("system_menu_92x26", shot(&s, 92, 26));
    let (mx, my) = place(&s, "Cerrar ");
    s.on_click(mx, my, false);
    assert!(
        shot(&s, 92, 26).contains("¿Cerrar niri?"),
        "the same question"
    );
    let (bx, by) = place(&s, "Cerrar  ");
    s.on_click(bx, by, false);
    let order = s.order().expect("its button");
    assert_eq!(order.key, Key::Unit("niri".into()));

    let (x, y) = place(&s, "○ cerrando…");
    s.on_right_click(x, y);
    assert!(shot(&s, 92, 26).contains("ya se le pidió que cierre"));
    press(&mut s, KeyCode::Enter);
    assert!(s.asking() && s.order().is_none(), "it cannot be chosen");
    press(&mut s, KeyCode::Esc);
    assert!(!s.asking());

    s.closed(&order.key, Outcome::Alive);
    let (x, y) = place(&s, "● no responde");
    s.on_right_click(x, y);
    assert!(shot(&s, 92, 26).contains("Forzar cierre"));
    press(&mut s, KeyCode::Enter);
    assert!(shot(&s, 92, 26).contains("¿Forzar el cierre de niri?"));
    s.on_click(0, 0, false);
    assert!(!s.asking(), "a click out of it");

    let (x, y) = place(&s, "x cerrar");
    assert!(s.on_click(x + 2, y, false));
    assert!(s.asking(), "the selected one");
    s.on_click(0, 0, false);
    assert!(!s.on_right_click(0, 25), "nothing there");
}

/// The list waits under the menu, and goes on when it closes.
#[test]
fn the_menu_holds_the_list_still() {
    let mut s = system();
    let shot92 = |s: &System| shot(s, 92, 26);
    let y = shot92(&s)
        .lines()
        .position(|l| l.contains("firefox"))
        .unwrap() as u16;
    s.on_right_click(5, y);
    let left: Vec<Proc> = procs().into_iter().filter(|p| p.pid != 20).collect();
    s.apply(apps(&left));
    assert!(shot92(&s).contains("RDR2.exe"));
    let y2 = shot92(&s)
        .lines()
        .position(|l| l.contains("small03"))
        .unwrap() as u16;
    assert!(s.on_right_click(5, y2), "another row moves it");
    assert_eq!(selected(&s), "small03");
    s.on_click(0, 0, false);
    assert!(!s.asking() && !shot92(&s).contains("RDR2.exe"));
}

/// Another user's app: its item says why, and cannot be chosen.
#[test]
fn an_item_that_cannot_be_done_says_why() {
    let mut s = System::default();
    s.context.uid = 1000;
    s.apply(apps(&procs()));
    let y = shot(&s, 92, 26)
        .lines()
        .position(|l| l.contains("ollama"))
        .unwrap() as u16;
    s.on_right_click(5, y);
    let shown = shot(&s, 92, 26);
    assert!(shown.contains("es de otro usuario"), "{shown}");
    press(&mut s, KeyCode::Enter);
    assert_eq!(s.order(), None);
}

/// The board turns the letters of a state that changed, and says where a
/// closing is; nothing else moves.
#[test]
fn a_closing_can_be_followed() {
    let mut s = system();
    assert!(s.frames().is_some(), "the drawings rise");
    s.animate(1.0);
    let low = shot(&s, 92, 26);
    s.animate(9.0);
    assert!(s.frames().is_none(), "and that is all");
    assert_ne!(low, shot(&s, 92, 26));

    choose(&mut s, "firefox");
    for key in [KeyCode::Char('x'), KeyCode::Right, KeyCode::Enter] {
        press(&mut s, key);
    }
    let order = s.order().unwrap();
    s.animate(20.0);
    let first = shot(&s, 92, 26);
    assert!(first.contains("firefox ✓ pedir ── ▶ esperar ── · cerrada"));
    s.animate(20.1);
    let half = shot(&s, 92, 26);
    s.animate(29.0);
    assert!(s.frames().is_none());
    let end = shot(&s, 92, 26);
    assert!(end.contains("○ cerrando…") && !half.contains("○ cerrando…"));
    assert!(shot(&s, 60, 20).contains("firefox · cerrando…"));
    assert!(shot(&s, 60, 20).contains("✓ pedir ── ▶ esperar"));
    s.closed(&order.key, Outcome::Alive);
    assert!(s.frames().is_some());
}

/// An open app's processes go in from it, and their figures the same way.
#[test]
fn the_processes_go_in_with_their_figures() {
    let mut s = system();
    press(&mut s, KeyCode::Home);
    press(&mut s, KeyCode::Enter);
    let shot = text(&draw_at(&s, now(), 112, 34));
    let mut lines = shot.lines().filter(|l| l.contains("RDR2.exe"));
    let (app, process) = (lines.next().unwrap(), lines.next().unwrap());
    let at = |l: &str, what: &str| l[..l.find(what).unwrap()].chars().count();
    for figure in ["34.4", "3.5 GB"] {
        assert_eq!(at(process, figure), at(app, figure) + 2);
    }
    assert_eq!(at(process, "92.9"), at(app, "92.9"), "the last one stays");
    assert_eq!(at(process, "20 RDR2.exe"), at(app, "RDR2.exe") + 2);
}

#[test]
#[ignore = "pictures to look at: AEGIS_SHOTS=folder"]
fn pictures() {
    let save = |name: &str, s: &System, size: (u16, u16)| {
        pixels::save(name, size, |theme, f| {
            let ctx = FrameCtx {
                theme,
                tariff: &Tariff::default(),
                now: Utc.timestamp_opt(now(), 0).unwrap(),
                tz: chrono_tz::UTC,
                price: Price::default(),
            };
            // busier some minutes ago
            let mut hw = Hardware::default();
            (0..KEPT).for_each(|i| {
                let k = if i < 180 { KEPT - 1 } else { 60 + i / 5 };
                let x = i as f64;
                let burst = |a: f64, b: f64| ((x / a).sin() * (x / b).cos()).max(0.0).powi(2);
                hw.apply(Sample {
                    t: reading(i).t,
                    disk_io: Some(DiskIo {
                        read: 90e6 * burst(13.0, 5.0),
                        written: 60e6 * burst(21.0, 4.0),
                    }),
                    ..reading(k * (i % 180 + 40) / 220)
                });
            });
            s.render(f, f.area(), &ctx, &hw);
        });
    };
    let mut s = system();
    s.on_right_click(5, 14);
    save("system-menu", &s, (112, 34));
    press(&mut s, KeyCode::Esc);
    press(&mut s, KeyCode::Home);
    save("system-all", &s, (112, 34));
    save("system-full", &s, (199, 53));
    press(&mut s, KeyCode::Enter);
    save("system-open", &s, (112, 34));
    press(&mut s, KeyCode::Esc);
    press(&mut s, KeyCode::Right);
    press(&mut s, KeyCode::Right);
    save("system-gpu-92", &s, (92, 26));
    save("system-min", &s, (60, 20));
    choose(&mut s, "firefox");
    press(&mut s, KeyCode::Char('x'));
    save("system-ask", &s, (112, 34));
    save("system-ask-min", &s, (60, 20));
    press(&mut s, KeyCode::Right);
    press(&mut s, KeyCode::Enter);
    for (i, t) in [0.0, 0.08, 0.16, 9.0].into_iter().enumerate() {
        s.animate(t);
        save(&format!("system-closing-{i}"), &s, (112, 34));
    }
}
