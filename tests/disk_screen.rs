//! The Disk screen: its three views, its sizes, going in and out of folders,
//! and a scan from its start to its end. Drawn from a made-up scan and a
//! fixed clock.

mod pixels;

use aegis::app::{Action, FrameCtx};
use aegis::data::space;
use aegis::disk::growth::growth;
use aegis::disk::run::{Ask, End, Found, Report, Unsaved, Walking};
use aegis::disk::{Node, Scan, What};
use aegis::hw::{Hardware, Sample, Space};
use aegis::modules::disk::{Disk, View};
use aegis::tariff::{Price, Tariff};
use aegis::theme::Theme;
use chrono::{TimeZone, Utc};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::KeyCode;
use std::sync::Arc;

const GIB: u64 = 1 << 30;
const DAY: i64 = 86_400;

fn now() -> i64 {
    let at = Utc.with_ymd_and_hms(2026, 12, 13, 20, 36, 0);
    at.unwrap().timestamp()
}

/// `depth name MiB files`: `-1` files is a file, `-2` a folder that did not
/// open.
fn scan(at: i64, used: u64, tree: &[(u16, &str, u64, i64)]) -> Scan {
    let nodes: Vec<Node> = tree
        .iter()
        .map(|&(depth, name, mib, files)| Node {
            depth,
            bytes: mib << 20,
            what: match files {
                -1 => What::File,
                -2 => What::Denied,
                n => What::Folder { files: n as u64 },
            },
            name: name.into(),
        })
        .collect();
    let mut kinds = [0; 10];
    let mut left = nodes[0].bytes;
    for (i, k) in kinds.iter_mut().enumerate() {
        *k = if i == 9 { left } else { left / 2 };
        left -= *k;
    }
    Scan {
        at,
        used,
        files: 1_863_287,
        denied: 3,
        kinds,
        nodes,
    }
}

const OLD: &[(u16, &str, u64, i64)] = &[
    (0, "/", 401_000, 1_700_000),
    (1, "home", 371_000, 1_200_000),
    (2, "ana", 371_000, 1_200_000),
    (3, ".cache", 12_000, 80_000),
    (3, "Steam", 320_000, 200_000),
    (4, "common", 320_000, 200_000),
    (5, "Old Game", 320_000, 200_000),
    (3, "vm", 30_000, 2),
    (4, "windows.qcow2", 30_000, -1),
    (1, "root", 0, -2),
    (1, "usr", 23_000, 400_000),
];

const NEW: &[(u16, &str, u64, i64)] = &[
    (0, "/", 424_100, 1_863_287),
    (1, "home", 393_900, 1_300_000),
    (2, "ana", 393_900, 1_300_000),
    (3, ".cache", 12_400, 81_000),
    (3, "Steam", 334_000, 260_000),
    (4, "common", 334_000, 260_000),
    (5, "New Game", 14_000, 60_000),
    (5, "Old Game", 320_000, 200_000),
    (3, "vm", 38_000, 2),
    (4, "windows.qcow2", 38_000, -1),
    (1, "root", 0, -2),
    (1, "usr", 23_100, 401_000),
];

fn found() -> Arc<Found> {
    let new = scan(now() - 3600, 400 * GIB, NEW);
    let old = scan(now() - 8 * DAY, 380 * GIB, OLD);
    let grew = growth(&old, &new);
    Arc::new(Found {
        scan: new,
        growth: [None, Some(grew.clone()), Some(grew)],
        kept: (5, 2_300_000),
    })
}

fn space(free: u64) -> Space {
    Space {
        total: 454 * GIB,
        free,
        available: free - GIB,
    }
}

fn disk() -> Disk {
    let mut d = Disk::default();
    d.apply(Report::Space(vec![space::Row {
        t: now() - DAY,
        space: space(39 * GIB),
    }]));
    d.apply(Report::Found(Some(found())));
    d
}

fn with_frame(
    w: u16,
    h: u16,
    draw: impl FnOnce(&mut ratatui::Frame, &FrameCtx, &Hardware),
) -> String {
    let theme = Theme::load("/nonexistent/aegis-test/dms-colors.json");
    let ctx = FrameCtx {
        theme: &theme,
        tariff: &Tariff::default(),
        now: Utc.timestamp_opt(now(), 0).unwrap(),
        tz: chrono_tz::UTC,
        price: Price::default(),
    };
    let mut hw = Hardware::default();
    hw.apply(Sample {
        t: now(),
        space: Some(space(25 * GIB)),
        ..Sample::default()
    });
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| draw(f, &ctx, &hw)).unwrap();
    let buf = term.backend().buffer().clone();
    (0..h)
        .map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

fn shot(d: &Disk, w: u16, h: u16) -> String {
    with_frame(w, h, |f, ctx, hw| d.render(f, f.area(), ctx, hw))
}

fn mini(d: &Disk) -> String {
    let mut says = String::new();
    with_frame(30, 4, |_, ctx, hw| {
        let view = d.mini(ctx, hw);
        assert_eq!(view.clash(), None);
        says = view.says();
    });
    says
}

/// Draws at 92×26 and clicks on `text`; returns whether it was somewhere.
fn click(d: &mut Disk, text: &str, double: bool) -> bool {
    let shot = shot(d, 92, 26);
    let (y, line) = shot
        .lines()
        .enumerate()
        .find(|(_, l)| l.contains(text))
        .unwrap_or_else(|| panic!("no {text:?} in\n{shot}"));
    let x = line[..line.find(text).unwrap()].chars().count();
    d.on_click(x as u16, y as u16, double)
}

fn keys(d: &mut Disk, codes: &[KeyCode]) {
    for &c in codes {
        assert_eq!(d.on_key(c), Action::Redraw, "{c:?}");
    }
}

/// The line the selection is on, up to its first number.
fn selected(d: &Disk) -> String {
    let shot = shot(d, 91, 26); // the widest without the map
    let line = shot.lines().find(|l| l.starts_with("│▐►")).expect("none");
    let name = line.trim_start_matches("│▐►");
    name.split("  ").next().unwrap().to_string()
}

#[test]
fn snapshots() {
    let mut d = disk();
    insta::assert_snapshot!("disk_folders_112x34", shot(&d, 112, 34));
    keys(&mut d, &[KeyCode::Enter, KeyCode::Enter]);
    insta::assert_snapshot!("disk_inside_92x26", shot(&d, 92, 26));
    insta::assert_snapshot!("disk_inside_60x20", shot(&d, 60, 20));
    keys(&mut d, &[KeyCode::Right]);
    insta::assert_snapshot!("disk_kinds_92x26", shot(&d, 92, 26));
    insta::assert_snapshot!("disk_kinds_60x20", shot(&d, 60, 20));
    keys(&mut d, &[KeyCode::Right]);
    insta::assert_snapshot!("disk_growth_92x26", shot(&d, 92, 26));
    insta::assert_snapshot!("disk_growth_60x20", shot(&d, 60, 20));
    insta::assert_snapshot!("disk_mini_30x4", mini(&d));
}

#[test]
fn before_the_first_scan() {
    let mut d = Disk::default();
    assert!(d.waiting());
    assert!(shot(&d, 92, 26).contains("leyendo el último escaneo"));
    d.apply(Report::Found(None));
    assert!(!d.waiting());
    let text = shot(&d, 60, 20);
    assert!(text.contains("s para el primero"), "{text}");
    assert!(text.contains("— desde ayer"), "nobody knows: {text}");
    // nothing to choose, and nothing breaks
    for c in [KeyCode::Down, KeyCode::Enter, KeyCode::End] {
        assert_eq!(d.on_key(c), Action::None);
    }
    assert_eq!(d.on_key(KeyCode::Esc), Action::Ignored, "to Home");
}

#[test]
fn in_and_out_of_folders() {
    let mut d = disk();
    assert_eq!(selected(&d), "home/");
    keys(&mut d, &[KeyCode::Enter, KeyCode::Enter]);
    assert_eq!(selected(&d), "Steam/", "the largest first");
    keys(&mut d, &[KeyCode::Down, KeyCode::Enter]);
    assert_eq!(selected(&d), "windows.qcow2");
    assert_eq!(
        d.on_key(KeyCode::Enter),
        Action::None,
        "a file has no inside"
    );
    keys(&mut d, &[KeyCode::Esc]);
    assert_eq!(selected(&d), "vm/", "where it came from");
    keys(&mut d, &[KeyCode::Backspace, KeyCode::Esc]);
    assert_eq!(selected(&d), "home/");
    assert_eq!(d.on_key(KeyCode::Esc), Action::Ignored, "to Home");
}

#[test]
fn a_folder_that_did_not_open_and_what_is_left_have_no_inside() {
    let mut d = disk();
    keys(&mut d, &[KeyCode::End]);
    assert_eq!(selected(&d), "lo demás");
    assert_eq!(d.on_key(KeyCode::Enter), Action::None);
    keys(&mut d, &[KeyCode::Up]);
    assert_eq!(selected(&d), "root/");
    assert_eq!(d.on_key(KeyCode::Enter), Action::None);
    assert!(shot(&d, 92, 26).contains("sin acceso"));
}

#[test]
fn what_grew_leads_to_its_folder() {
    let mut d = disk();
    d.view = View::Growth;
    assert_eq!(selected(&d), "/home/ana/Steam/common/New Game/ · nueva");
    keys(&mut d, &[KeyCode::Down]);
    assert_eq!(selected(&d), "/home/ana/vm/windows.qcow2");
    keys(&mut d, &[KeyCode::Enter]);
    assert_eq!(d.view, View::Folders);
    assert_eq!(selected(&d), "windows.qcow2", "on the file, in its folder");
    keys(&mut d, &[KeyCode::Esc]);
    assert_eq!(selected(&d), "vm/");
}

#[test]
fn the_period_is_chosen_with_t_w_m() {
    let mut d = disk();
    assert_eq!(d.on_key(KeyCode::Char('t')), Action::Ignored, "not there");
    d.view = View::Growth;
    keys(&mut d, &[KeyCode::Char('t')]);
    assert!(shot(&d, 92, 26).contains("hace falta otro escaneo"));
    keys(&mut d, &[KeyCode::Char('m')]);
    assert!(shot(&d, 92, 26).contains("sáb 5 dic"), "the real date");
    assert!(click(&mut d, "día", false));
    assert!(shot(&d, 92, 26).contains("hace falta otro escaneo"));
}

#[test]
fn the_mouse_does_what_the_keys_do() {
    let mut d = disk();
    for _ in 0..2 {
        assert!(click(&mut d, "home/", false));
        assert!(click(&mut d, "home/", true));
        assert_eq!(selected(&d), "ana/");
        // the path is the way back
        assert!(click(&mut d, "/ › home", false));
        assert_eq!(selected(&d), "home/");
    }
    assert!(click(&mut d, "Tipos", false));
    assert_eq!(d.view, View::Kinds);
    assert!(click(&mut d, "Qué creció", false));
    assert_eq!(d.view, View::Growth);
    assert!(click(&mut d, "s escanear", false));
    assert_eq!(d.order(), Some(Ask::Scan));
    assert!(!d.on_click(0, 0, false), "the frame");
    assert_eq!(d.on_wheel(true), Action::Redraw);
}

#[test]
fn a_scan_from_its_start_to_its_end() {
    let mut d = disk();
    keys(&mut d, &[KeyCode::Char('s')]);
    assert_eq!((d.order(), d.order()), (Some(Ask::Scan), None));
    assert!(d.scanning());
    d.apply(Report::Walking(Walking {
        files: 1_000_000,
        bytes: 207 * GIB,
        used: 400 * GIB,
    }));
    // against what the last one counted (414 GiB), not what is in use
    insta::assert_snapshot!("disk_scanning_92x26", shot(&d, 92, 26));
    assert!(mini(&d).contains("~50 %"), "{}", mini(&d));

    keys(&mut d, &[KeyCode::Char('s')]);
    assert_eq!(d.order(), Some(Ask::Cancel));
    d.apply(Report::Ended(End::Cancelled));
    assert!(!d.scanning());
    assert!(shot(&d, 92, 26).contains("escaneo cancelado"));
    assert_eq!(selected(&d), "home/", "the last one is still there");
    // the next key takes the message away, whatever it does
    assert_eq!(d.on_key(KeyCode::Left), Action::Redraw);
    assert!(shot(&d, 92, 26).contains("escaneo: hoy 19:36"));

    d.apply(Report::Ended(End::Unsaved(Unsaved::Full)));
    keys(&mut d, &[KeyCode::Down]);
    let text = shot(&d, 92, 26);
    assert!(text.contains("no se guardó: el disco está lleno"), "{text}");
}

#[test]
fn a_new_scan_keeps_the_place() {
    let mut d = disk();
    keys(&mut d, &[KeyCode::Enter, KeyCode::Enter, KeyCode::Down]);
    assert_eq!(selected(&d), "vm/");
    let tree = [
        (0, "/", 500_000, 5),
        (1, "home", 500_000, 5),
        (2, "ana", 500_000, 5),
        (3, "Steam", 10, 1),
        (3, "big", 400_000, 1),
        (3, "vm", 90_000, 1),
    ];
    let again = |tree: &[_]| {
        let scan = scan(now(), 400 * GIB, tree);
        Report::Found(Some(Arc::new(Found {
            scan,
            growth: [None, None, None],
            kept: (1, 1),
        })))
    };
    d.apply(again(&tree));
    assert_eq!(selected(&d), "vm/", "the same folder, in another line");
    d.apply(again(&tree[..2]));
    assert_eq!(selected(&d), "lo demás", "as deep as it still exists");
    keys(&mut d, &[KeyCode::Esc]);
    assert_eq!(selected(&d), "home/");
}

/// The box that says `text` on the map, at 92×26.
fn click_box(d: &mut Disk, text: &str, double: bool) -> bool {
    let shot = shot(d, 92, 26);
    let find = |l: &str| Some(l[..l.rfind(text)?].chars().count());
    let hit = shot
        .lines()
        .enumerate()
        .skip(7)
        .find_map(|(y, l)| Some((find(l).filter(|&x| x > 42)?, y)));
    let (x, y) = hit.unwrap_or_else(|| panic!("no box {text:?} in\n{shot}"));
    d.on_click(x as u16, y as u16, double)
}

#[test]
fn a_click_on_a_box_is_one_on_its_line() {
    let mut d = disk();
    assert!(click_box(&mut d, "usr/", false));
    assert_eq!(selected(&d), "usr/");
    assert!(click_box(&mut d, "home/", false));
    assert!(click_box(&mut d, "home/", true));
    assert_eq!(selected(&d), "ana/", "twice goes in");
}

/// Runs what moves, drawing each frame; returns them.
fn frames(d: &mut Disk) -> Vec<String> {
    let mut all = Vec::new();
    for i in 0..60 {
        if d.frames().is_none() {
            return all;
        }
        d.animate(100.0 + f64::from(i) * 0.05);
        all.push(shot(d, 92, 26));
    }
    panic!("it never ends");
}

#[test]
fn the_map_moves_from_one_folder_to_the_next_and_stops() {
    let mut d = disk();
    let root = shot(&d, 92, 26);
    assert_eq!(d.frames(), None, "still until something changes");
    keys(&mut d, &[KeyCode::Enter]);
    let end = shot(&d, 92, 26);
    let seen = frames(&mut d);
    assert!((3..=9).contains(&seen.len()), "{}", seen.len());
    assert_ne!(seen[0], end);
    assert_eq!(seen.last(), Some(&end));
    keys(&mut d, &[KeyCode::Esc]);
    assert_eq!(frames(&mut d).last(), Some(&root), "and back");
    keys(&mut d, &[KeyCode::Down]);
    assert_eq!(d.frames(), None, "choosing a line is not a change of map");
    keys(&mut d, &[KeyCode::Right]);
    assert!(d.frames().is_some());
}

#[test]
fn only_a_running_scan_keeps_moving() {
    let mut d = disk();
    keys(&mut d, &[KeyCode::Char('s')]);
    d.animate(1.0);
    let one = shot(&d, 92, 26);
    d.animate(1.3);
    assert_ne!(shot(&d, 92, 26), one);
    assert!(d.frames().is_some());
    d.apply(Report::Ended(End::Cancelled));
    assert_eq!(d.frames(), None);
}

/// A scan ends at once, often from its half: the floppy fills in what was
/// left before the map is back, and that takes no more than 0.2 s.
#[test]
fn the_end_of_a_scan_can_be_seen() {
    let mut d = disk();
    keys(&mut d, &[KeyCode::Char('s')]);
    d.apply(Report::Walking(Walking {
        files: 1_000_000,
        bytes: 207 * GIB,
        used: 400 * GIB,
    }));
    for i in 0..20 {
        d.animate(1.0 + f64::from(i) * 0.1);
    }
    assert!(shot(&d, 92, 26).contains("~50 %"));
    d.apply(Report::Ended(End::Saved));
    assert!(!d.scanning(), "another can start already");
    let mut seen = Vec::new();
    for i in 0..=6 {
        d.animate(3.0 + f64::from(i) * 0.033);
        let text = shot(&d, 92, 26);
        let percent = text.split('~').nth(1).and_then(|t| t.split(' ').next());
        seen.extend(percent.and_then(|p| p.parse::<u32>().ok()));
    }
    assert!(seen.len() >= 5 && seen.is_sorted(), "{seen:?}");
    assert!(seen.last() > Some(&90), "{seen:?}");
    d.animate(3.21);
    assert!(shot(&d, 92, 26).contains("escaneo: hoy"), "and it is over");
    assert!(frames(&mut d).last().unwrap().contains("home/"));
    assert_eq!(d.frames(), None);

    // a cancelled one has no such end
    keys(&mut d, &[KeyCode::Char('s')]);
    d.apply(Report::Ended(End::Cancelled));
    assert_eq!(d.frames(), None);
}

/// Every size from the smallest up draws, whatever is on screen.
#[test]
fn it_draws_at_any_size() {
    let mut d = disk();
    for view in [View::Folders, View::Kinds, View::Growth] {
        d.view = view;
        for w in 60..=130 {
            for h in [20, 21, 23, 24, 40] {
                let text = shot(&d, w, h);
                assert!(text.contains("esc "), "{w}×{h}\n{text}");
            }
        }
    }
}

#[test]
#[ignore = "writes pictures to look at"]
fn pictures() {
    let save = |name: &str, d: &Disk, size: (u16, u16)| {
        pixels::save(name, size, |theme, f| {
            let ctx = FrameCtx {
                theme,
                tariff: &Tariff::default(),
                now: Utc.timestamp_opt(now(), 0).unwrap(),
                tz: chrono_tz::UTC,
                price: Price::default(),
            };
            let mut hw = Hardware::default();
            hw.apply(Sample {
                t: now(),
                space: Some(space(25 * GIB)),
                ..Sample::default()
            });
            d.render(f, f.area(), &ctx, &hw);
        });
    };
    let mut d = disk();
    // a week, with the PC off for a day
    let week = (0..1008).map(|i| space::Row {
        t: now() - 7 * DAY + i * 600,
        space: space((39 - (i as u64 / 130) * 2 + u64::from(i > 500) * 3) * GIB),
    });
    let week = week.filter(|r| !(3..4).contains(&((now() - r.t + DAY / 2) / DAY)));
    d.apply(Report::Space(week.collect()));
    save("disk-folders", &d, (112, 34));
    // the scans of this PC, when asked for: they name its folders
    if let Ok(data) = std::env::var("AEGIS_DATA") {
        let saved = aegis::disk::store::list(std::path::Path::new(&data));
        let real = Found::newest(&saved, i64::MAX).map(Arc::new);
        let mut d = disk();
        d.apply(Report::Found(real));
        save("real", &d, (112, 34));
        keys(&mut d, &[KeyCode::Enter, KeyCode::Enter]);
        save("real-inside", &d, (200, 55));
    }
    save("disk-folders-min", &d, (60, 20));
    save("disk-folders-92", &d, (92, 26));
    save("disk-folders-full", &d, (200, 55));
    keys(&mut d, &[KeyCode::Enter, KeyCode::Enter]);
    save("disk-inside", &d, (112, 34));
    keys(&mut d, &[KeyCode::Down, KeyCode::Enter]);
    for (i, t) in [0.0, 0.05, 0.12].into_iter().enumerate() {
        d.animate(t);
        save(&format!("disk-in-{i}"), &d, (112, 34));
    }
    d.animate(9.0);
    save("disk-in-3", &d, (112, 34));
    d.view = View::Kinds;
    save("disk-kinds", &d, (112, 34));
    d.view = View::Growth;
    save("disk-growth", &d, (112, 34));
    keys(&mut d, &[KeyCode::Char('s')]);
    d.apply(Report::Walking(Walking {
        files: 1_000_000,
        bytes: 207 * GIB,
        used: 400 * GIB,
    }));
    for i in 0..9 {
        d.animate(10.0 + f64::from(i) * 0.1);
    }
    save("disk-scan", &d, (112, 34));
    save("disk-scan-full", &d, (200, 55));
    d.apply(Report::Ended(End::Saved));
    for i in 0..9 {
        d.animate(10.83 + f64::from(i) * 0.05);
        save(&format!("disk-end-{i}"), &d, (112, 34));
    }
}

/// `cargo test --release --test disk_screen -- --ignored --nocapture costs`
#[test]
#[ignore = "a measure, not a check"]
fn what_moving_costs() {
    for (w, h) in [(112, 34), (281, 63)] {
        let mut d = disk();
        let run = |what: &str, d: &mut Disk, step: f64| {
            let theme = Theme::load("/nonexistent/aegis-test/dms-colors.json");
            let ctx = FrameCtx {
                theme: &theme,
                tariff: &Tariff::default(),
                now: Utc.timestamp_opt(now(), 0).unwrap(),
                tz: chrono_tz::UTC,
                price: Price::default(),
            };
            let hw = Hardware::default();
            let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
            let began = std::time::Instant::now();
            for i in 0..200 {
                if what == "map" && i % 8 == 0 {
                    let k = if i % 16 == 0 {
                        KeyCode::Enter
                    } else {
                        KeyCode::Esc
                    };
                    d.on_key(k);
                }
                d.animate(f64::from(i) * step);
                term.draw(|f| d.render(f, f.area(), &ctx, &hw)).unwrap();
            }
            println!("{what} {w}x{h}: {:?} a frame", began.elapsed() / 200);
        };
        run("map", &mut d, 0.05);
        d.on_key(KeyCode::Char('s'));
        d.apply(Report::Walking(Walking {
            files: 1,
            bytes: 207 * GIB,
            used: 400 * GIB,
        }));
        run("scan", &mut d, 0.1);
    }
}
