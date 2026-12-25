//! The README's pictures (`docs/media`), made again with
//! `bash tools/readme-media.sh`: the real app, drawn as its window draws it, on
//! a made-up PC. Never on the author's: a capture would show their folders and
//! what they run.
#![cfg(target_os = "linux")]

use aegis::app::{App, Host, ModuleEvent, Threads};
use aegis::data::bucket::Bucket;
use aegis::data::clock::{Clock, SystemClock};
use aegis::data::csv;
use aegis::data::space;
use aegis::disk::growth::growth;
use aegis::disk::run::{Found, Report};
use aegis::disk::{Node, Scan, What};
use aegis::hw::apps::{Rules, Totals, group_as};

/// Made-up processes shaped as on Linux, grouped by its rules on any system.
fn group(procs: &[aegis::hw::proc::Proc], totals: &Totals) -> Vec<aegis::hw::apps::App> {
    group_as(Rules::Linux, procs, totals)
}
use aegis::hw::proc::{GpuUse, Proc};
use aegis::hw::{Core, Cpu, DiskIo, Gpu, KEPT, Ram, Sample, Space};
use aegis::screen::{Screen, Tab};
use aegis::tariff::Tariff;
use aegis::theme::Theme;
use aegis::ui::wave::Bands;
use aegis::visibility::Seen;
use aegis::window::surface::{Cells, Surface};
use ratatui::Terminal;
use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind,
};
use std::io::{self, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const GIB: u64 = 1 << 30;
const MIB: u64 = 1 << 20;
const DAY: i64 = 86_400;
const FPS: u32 = 20;

struct Window;

impl Host for Window {
    fn poll(&mut self, _: Duration) -> io::Result<Option<Event>> {
        Ok(None)
    }
    fn seen(&self) -> Seen {
        Seen::Visible
    }
}

/// Between 0 and 1, without a visible period.
fn noise(t: f64, seed: f64) -> f64 {
    let s = (t * 0.11 + seed).sin() + (t * 0.047 + 2.3 * seed).sin() + (t * 0.31 + seed).sin();
    (s / 3.0 + 1.0) / 2.0
}

/// How much of a game is on, `t` seconds from now.
fn game(t: f64) -> f64 {
    ((t + 330.0) / 25.0).clamp(0.0, 1.0)
}

fn cpu_load(t: f64) -> f64 {
    5.0 + 9.0 * noise(t, 1.0) + game(t) * (18.0 + 26.0 * noise(t, 4.0))
}

fn gpu_load(t: f64) -> f64 {
    3.0 + 6.0 * noise(t, 2.0) + game(t) * (70.0 + 18.0 * noise(t, 5.0))
}

/// The free space, today and the last seven days.
fn free(days_ago: i64) -> Space {
    let free = [212, 218, 221, 219, 247, 251, 264, 266][days_ago as usize] * GIB;
    Space {
        total: 931 * GIB,
        free,
        available: free - 2 * GIB,
    }
}

fn reading(now: i64, t: f64) -> Sample {
    let (cpu, gpu, on) = (cpu_load(t), gpu_load(t), game(t));
    let warm = (((t + 330.0) / 160.0).clamp(0.0, 1.0)).sqrt();
    let vram = (1.4 + 7.8 * on + 0.3 * noise(t, 8.0)) * GIB as f64;
    let busy = |seed: f64| (noise(3.0 * t, seed) - 0.55).max(0.0) * 2.2;
    Sample {
        t: now + t as i64,
        cpu: Cpu {
            name: Some("Ryzen 7 5700X".into()),
            load: Some(cpu),
            temp: Some(41.0 + 25.0 * warm + 3.0 * noise(t, 6.0)),
        },
        cores: (0..16)
            .map(|k| {
                let own = noise(2.0 * t, 1.7 * f64::from(k));
                Core {
                    load: Some((cpu * 2.0 * own).min(100.0)),
                    mhz: Some(3400.0 + 1200.0 * own),
                }
            })
            .collect(),
        ram: Ram {
            used: Some(((7.2 + 5.5 * on + 0.2 * noise(t, 7.0)) * GIB as f64) as u64),
            total: Some(32 * GIB),
            swap: Some(0),
        },
        gpu: Gpu {
            name: Some("Radeon RX 9060 XT".into()),
            load: Some(gpu),
            core_mhz: Some(400.0 + 2600.0 * on),
            mem_mhz: Some(2516.0),
            mem_load: Some(4.0 + 42.0 * on),
            mem_peak: Some(322e9),
            vram_used: Some(vram as u64),
            vram_total: Some(16 * GIB),
            edge: Some(39.0 + 20.0 * warm + 2.0 * noise(t, 9.0)),
            junction: Some(43.0 + 31.0 * warm + 4.0 * noise(t, 9.0)),
            mem_temp: Some(52.0 + 26.0 * warm),
            fan: Some(1250.0 * warm),
            mv: Some(720.0 + 260.0 * on),
            cap_w: Some(170.0),
        },
        disk_io: Some(DiskIo {
            read: 90e6 * busy(3.0),
            written: 35e6 * busy(9.0),
        }),
        space: Some(free(0)),
    }
}

fn power(now: i64, t: f64) -> csv::Sample {
    csv::Sample {
        t_utc: now + t as i64,
        cpu_w: Some(22.0 + 0.95 * cpu_load(t)),
        gpu_w: Some(11.0 + 1.35 * gpu_load(t)),
        profile: Some("balanced".into()),
    }
}

/// Ten weeks: mornings of work, evenings with games, the weekends longer.
fn history(now: i64) -> Vec<Bucket> {
    let hour = now - now.rem_euclid(3600);
    let hours = (0..70 * 24).rev().map(|i| hour - 3600 * i);
    let used = hours.filter_map(|h| {
        let (day, at) = (h.div_euclid(DAY), h.rem_euclid(DAY) / 3600);
        let free_day = (day + 4) % 7 % 6 == 0;
        let mood = noise(day as f64 * 9.0, 3.0);
        let watts = match at {
            2..=7 => return None,
            18..=23 if mood > 0.35 || free_day => 120.0 + 110.0 * mood,
            10..=17 if free_day => 90.0 + 80.0 * mood,
            _ => 48.0 + 25.0 * mood,
        };
        let s = if h == hour { (now - h) as u32 } else { 3600 };
        let uj = |w: f64| (w * f64::from(s) * 1e6) as u64;
        Some(Bucket {
            hour_utc: h,
            cpu_uj: uj(watts * 0.38),
            gpu_uj: uj(watts * 0.62),
            cpu_covered_s: s,
            gpu_covered_s: s,
            dropped_gaps: 0,
        })
    });
    used.collect()
}

/// Programs: name, processes, CPU, MiB, GPU, MiB of VRAM, kB/s.
const RUNNING: &[(&str, i32, f64, u64, f64, u64, f64)] = &[
    ("blender", 2, 0.5, 2900, 0.86, 6900, 9000.0),
    ("firefox", 9, 0.14, 2350, 0.05, 610, 300.0),
    ("code", 6, 0.09, 1480, 0.02, 240, 120.0),
    ("obs", 1, 0.08, 420, 0.06, 380, 2400.0),
    ("spotify", 4, 0.03, 510, 0.01, 130, 40.0),
    ("telegram", 1, 0.01, 290, 0.0, 90, 0.0),
    ("kitty", 1, 0.01, 110, 0.0, 48, 0.0),
    ("nautilus", 1, 0.0, 96, 0.0, 34, 0.0),
    ("pipewire", 1, 0.01, 24, 0.0, 0, 0.0),
    ("syncthing", 1, 0.01, 130, 0.0, 0, 600.0),
    ("obsidian", 5, 0.02, 380, 0.0, 95, 0.0),
    ("waybar", 1, 0.01, 62, 0.0, 22, 0.0),
    ("mako", 1, 0.0, 18, 0.0, 0, 0.0),
    ("easyeffects", 1, 0.02, 88, 0.0, 12, 0.0),
    ("thunderbird", 3, 0.02, 640, 0.0, 70, 80.0),
    ("wireplumber", 1, 0.0, 16, 0.0, 0, 0.0),
];

const CHILDREN: [&str; 4] = ["Web Content", "GPU Process", "Utility", "Renderer"];

fn processes(t: f64) -> Vec<Proc> {
    let mut all = Vec::new();
    for (i, &(name, n, cpu, mem, gpu, vram, read)) in RUNNING.iter().enumerate() {
        for k in 0..n {
            let part = if n == 1 {
                1.0
            } else if k == 0 {
                0.6
            } else {
                0.4 / f64::from(n - 1)
            };
            let pid = 1000 + 100 * i as i32 + k;
            let own = 0.85 + 0.15 * noise(t, i as f64);
            all.push(Proc {
                pid,
                pgrp: pid,
                session: pid,
                start: pid as u64,
                name: if k == 0 {
                    name
                } else {
                    CHILDREN[k as usize % 4]
                }
                .into(),
                unit: format!("/app.slice/app-{name}-1.scope"),
                cpu: Some(cpu_load(t) * cpu * part * own),
                time: 900.0 * cpu * part + 12.0,
                mem: Some((mem as f64 * part) as u64 * MIB),
                gpu: Some(GpuUse {
                    engines: Some([gpu_load(t) * gpu * part * own, 0.0, 0.0, 0.0]),
                    vram: (vram as f64 * part) as u64 * MIB,
                }),
                io: Some(DiskIo {
                    read: read * 1e3 * part * own,
                    written: 0.0,
                }),
                ..Proc::default()
            });
        }
    }
    all
}

/// `depth name GiB files`; `-1` files is a file.
type Tree = [(u16, &'static str, f64, i64)];

const TREE: &Tree = &[
    (0, "/", 706.0, 2_104_000),
    (1, "home", 618.0, 1_480_000),
    (2, "ana", 618.0, 1_480_000),
    (3, "Juegos", 291.0, 212_000),
    (4, "Hollow Knight", 9.0, 1_900),
    (4, "Elden Ring", 58.0, 4_100),
    (4, "Baldur's Gate 3", 146.0, 38_000),
    (4, "Cyberpunk 2077", 78.0, 5_200),
    (3, "Vídeos", 148.0, 940),
    (4, "Viaje a la costa", 61.0, 310),
    (4, "Cumpleaños", 34.0, 120),
    (4, "concierto.mkv", 28.0, -1),
    (3, "Modelos", 74.0, 60),
    (4, "qwen-27b.gguf", 17.0, -1),
    (4, "llama-70b.gguf", 42.0, -1),
    (3, "Proyectos", 52.0, 610_000),
    (4, "tienda", 21.0, 240_000),
    (4, "apuntes", 6.0, 9_000),
    (4, "motor", 19.0, 180_000),
    (3, "Fotos", 31.0, 18_400),
    (3, ".cache", 16.0, 210_000),
    (1, "usr", 41.0, 402_000),
    (2, "lib", 27.0, 160_000),
    (2, "share", 11.0, 220_000),
    (1, "var", 38.0, 96_000),
    (2, "lib", 31.0, 80_000),
    (1, "opt", 7.0, 12_000),
    (1, "boot", 0.4, 60),
];

const KINDS: [u64; 10] = [291, 74, 151, 34, 49, 22, 52, 13, 9, 11];

fn scan(at: i64, used: u64, tree: &Tree) -> Scan {
    let nodes = tree.iter().map(|&(depth, name, gib, files)| Node {
        depth,
        bytes: (gib * GIB as f64) as u64,
        what: match files {
            -1 => What::File,
            n => What::Folder { files: n as u64 },
        },
        name: name.into(),
    });
    Scan {
        at,
        used,
        files: 2_104_000,
        denied: 0,
        kinds: KINDS.map(|k| k * GIB),
        nodes: nodes.collect(),
    }
}

/// The scan of an hour ago, and what it grew in a day, a week and a month.
fn found(now: i64) -> Found {
    let new = scan(now - 3600, 719 * GIB, TREE);
    let since = |days: i64, less: f64| {
        let mut old = TREE.to_vec();
        // each folder on the way to what is new had that much less
        for (name, gib) in [
            ("Cyberpunk 2077", 78.0),
            ("Viaje a la costa", 41.0),
            ("motor", 7.0),
        ] {
            let gib = gib * less;
            let i = old.iter().position(|n| n.1 == name).unwrap();
            let mut depth = old[i].0 + 1;
            for j in (0..=i).rev() {
                if old[j].0 < depth {
                    depth = old[j].0;
                    old[j].2 -= gib;
                }
            }
        }
        old.retain(|n| n.2 > 0.0);
        Some(growth(&scan(now - days * DAY, 640 * GIB, &old), &new))
    };
    Found {
        growth: [since(1, 0.1), since(7, 1.0), since(30, 1.0)],
        scan: new,
        kept: (12, 5_300_000),
    }
}

/// The app in its window, at `scale`, and the clip that is being made of it.
struct Film {
    app: App,
    term: Terminal<Cells<fn(&mut Surface)>>,
    surface: &'static Mutex<Surface>,
    ffmpeg: Child,
    start: i64,
    begun: Instant,
    frame: u32,
    /// The last reading fed, in seconds from the start.
    fed: f64,
    mini: bool,
}

impl Film {
    /// `None` when nobody asked for pictures.
    fn new(name: &str, (w, h): (usize, usize), scale: f32, mini: bool) -> Option<Film> {
        let folder = std::env::var("AEGIS_SHOTS").ok()?;
        let surface: &'static Mutex<Surface> = Box::leak(Box::new(Mutex::new(Surface::new(1.0))));
        let (pw, ph) = Surface::size_for((w, h), scale, mini);
        let mut s = surface.lock().unwrap();
        s.make_solid();
        s.layout(pw as usize, ph as usize, scale, mini);
        drop(s);
        let ffmpeg = Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "bgra"])
            .args([
                "-s",
                &format!("{pw}x{ph}"),
                "-r",
                &FPS.to_string(),
                "-i",
                "-",
            ])
            .args(["-c:v", "libx264rgb", "-crf", "0", "-preset", "ultrafast"])
            .arg(format!("{folder}/{name}.mkv"))
            .stdin(Stdio::piped())
            .spawn()
            .expect("ffmpeg");
        let tx = || channel().0;
        let (kick, _) = channel();
        let (ask, _) = channel();
        let (close, _) = channel();
        let threads = Threads {
            kick,
            ask,
            close,
            disk: tx(),
        };
        let theme = Theme::load("/nonexistent/aegis-test/dms-colors.json");
        let tariff = Tariff::load(Path::new("config/tariff.example"));
        let mut app = App::new(theme, tariff, Bands::default(), chrono_tz::UTC, threads);
        let start = SystemClock.now().timestamp();
        for i in 0..KEPT {
            let t = -2.0 * (KEPT - 1 - i) as f64;
            app.feed(ModuleEvent::Hardware(Box::new(reading(start, t))));
        }
        app.feed(ModuleEvent::Samples(watts(start, 0.0)));
        // today since midnight, but for the hours it was off
        let night = -(start.rem_euclid(DAY)) as f64;
        let today = (0..).map(|i| night + 5.0 * f64::from(i));
        let today = today.take_while(|&t| t <= 0.0);
        let on = today.filter(|t| !(2.0..8.0).contains(&((t - night) / 3600.0)));
        let rows = on.map(|t| power(start, t)).collect();
        app.feed(ModuleEvent::Backfill(rows));
        app.feed(ModuleEvent::Buckets(history(start)));
        let rows = (0..8).rev().map(|d| space::Row {
            t: start - d * DAY,
            space: free(d),
        });
        app.feed(ModuleEvent::Scan(Report::Space(rows.collect())));
        app.feed(ModuleEvent::Scan(Report::Found(Some(Arc::new(found(
            start,
        ))))));
        let cells = Cells {
            surface,
            flush: (|_| {}) as fn(&mut Surface),
        };
        Some(Film {
            app,
            term: Terminal::new(cells).unwrap(),
            surface,
            ffmpeg,
            start,
            begun: Instant::now(),
            frame: 0,
            fed: 0.0,
            mini,
        })
    }

    /// Lets `seconds` pass, at the pace of the clock: the app reads it.
    fn wait(&mut self, seconds: f64) {
        for _ in 0..(seconds * f64::from(FPS)).round() as u32 {
            self.frame += 1;
            let due = self.begun + Duration::from_secs(1) * self.frame / FPS;
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            self.shoot();
        }
    }

    fn shoot(&mut self) {
        let (app, start) = (&mut self.app, self.start);
        app.seen(Seen::Visible);
        app.ask(self.mini);
        let now = SystemClock.now();
        let t = (now.timestamp() - start) as f64;
        if t >= self.fed + 2.0 || self.frame == 1 {
            self.fed = t;
            app.feed(ModuleEvent::Hardware(Box::new(reading(start, t))));
            app.feed(ModuleEvent::Samples(watts(start, t)));
        }
        if app.system.waiting() || t == self.fed {
            let apps = group(
                &processes(self.fed),
                &Totals::from(&reading(start, self.fed)),
            );
            app.feed(ModuleEvent::Processes(apps));
        }
        let clock = app.t();
        match (app.nav.tab(), app.nav.current()) {
            _ if self.mini => {}
            (Tab::Home, _) => {
                app.home.animate(clock);
            }
            (Tab::Disk, _) => app.disk.animate(clock),
            (Tab::Sensors, _) => app.sensors.animate(clock, &app.hw, now.timestamp()),
            (Tab::System, _) => app.system.animate(clock),
            (_, Screen::Live) => app.live.animate(clock),
            (_, Screen::Calendar) => app.calendar.animate(clock),
            (_, Screen::Chart) => app.chart.animate(clock),
        }
        let mini = self.mini;
        self.term.draw(|f| app.draw(f, now, mini)).unwrap();
        let s = self.surface.lock().unwrap();
        let bytes: Vec<u8> = s.px.iter().flat_map(|p| p.to_le_bytes()).collect();
        self.ffmpeg
            .stdin
            .as_mut()
            .unwrap()
            .write_all(&bytes)
            .unwrap();
    }

    fn key(&mut self, code: KeyCode, then: f64) {
        let key = KeyEvent::new(code, KeyModifiers::NONE);
        self.app.on_event(Event::Key(key), &mut Window);
        self.wait(then);
    }

    fn write(&mut self, text: &str) {
        text.chars().for_each(|c| self.key(KeyCode::Char(c), 0.15));
    }

    fn mouse(&mut self, kind: MouseEventKind, (column, row): (u16, u16)) {
        let modifiers = KeyModifiers::NONE;
        let m = MouseEvent {
            kind,
            column,
            row,
            modifiers,
        };
        self.app.on_event(Event::Mouse(m), &mut Window);
    }

    fn end(mut self) {
        drop(self.ffmpeg.stdin.take());
        assert!(self.ffmpeg.wait().unwrap().success());
    }
}

fn watts(start: i64, until: f64) -> Vec<csv::Sample> {
    let last = (until / 5.0).floor() * 5.0;
    (0..240)
        .rev()
        .map(|i| power(start, last - 5.0 * f64::from(i)))
        .collect()
}

const SIZE: (usize, usize) = (120, 35);

#[test]
#[ignore = "makes the README's pictures"]
fn home() {
    let Some(mut film) = Film::new("home", SIZE, 1.0, false) else {
        return;
    };
    film.app.home.sleep();
    film.wait(3.8);
    // the pointer goes around the eye
    for i in 0..=50 {
        let a = std::f64::consts::TAU * f64::from(i) / 50.0;
        let at = (60.0 + 40.0 * a.cos(), 17.0 + 13.0 * a.sin());
        film.mouse(MouseEventKind::Moved, (at.0 as u16, at.1 as u16));
        film.wait(0.05);
    }
    for _ in 0..4 {
        film.mouse(MouseEventKind::ScrollDown, (60, 17));
        film.wait(0.8);
    }
    film.end();
}

#[test]
#[ignore = "makes the README's pictures"]
fn energy() {
    let Some(mut film) = Film::new("energy", SIZE, 1.0, false) else {
        return;
    };
    film.key(KeyCode::Char('1'), 3.0);
    film.key(KeyCode::Char('m'), 1.0);
    film.key(KeyCode::Char('w'), 1.0);
    film.key(KeyCode::Char('x'), 1.0);
    film.key(KeyCode::Enter, 3.8);
    film.end();
}

/// A price in dollars, on a PC that has none.
#[test]
#[ignore = "makes the README's pictures"]
fn price() {
    let Some(mut film) = Film::new("price", SIZE, 1.0, false) else {
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    film.app.tariff = Tariff::default();
    film.app.tariff_file = folder.path().join("tariff");
    film.key(KeyCode::Char('1'), 1.2);
    film.key(KeyCode::Char('e'), 1.2);
    film.key(KeyCode::Right, 0.9);
    film.key(KeyCode::Down, 0.5);
    for c in "0.28".chars() {
        film.key(KeyCode::Char(c), 0.2);
    }
    film.wait(0.8);
    film.key(KeyCode::Down, 0.6);
    film.key(KeyCode::Down, 0.7);
    film.key(KeyCode::Enter, 2.5);
    film.end();
}

#[test]
#[ignore = "makes the README's pictures"]
fn system() {
    let Some(mut film) = Film::new("system", SIZE, 1.0, false) else {
        return;
    };
    film.key(KeyCode::Char('2'), 1.8);
    film.key(KeyCode::Right, 1.1);
    film.key(KeyCode::Right, 1.1);
    film.key(KeyCode::Char('/'), 0.4);
    film.write("fire");
    film.key(KeyCode::Enter, 0.6);
    film.key(KeyCode::Enter, 1.3);
    film.key(KeyCode::Char('x'), 1.8);
    film.end();
}

#[test]
#[ignore = "makes the README's pictures"]
fn sensors() {
    let Some(mut film) = Film::new("sensors", SIZE, 1.0, false) else {
        return;
    };
    film.key(KeyCode::Char('3'), 6.0);
    film.end();
}

#[test]
#[ignore = "makes the README's pictures"]
fn disk() {
    let Some(mut film) = Film::new("disk", SIZE, 1.0, false) else {
        return;
    };
    film.key(KeyCode::Char('4'), 1.6);
    film.key(KeyCode::Enter, 1.0);
    film.key(KeyCode::Enter, 1.6);
    film.key(KeyCode::Right, 1.8);
    film.key(KeyCode::Right, 2.0);
    film.end();
}

/// One second of each view: the script takes a picture of each.
#[test]
#[ignore = "makes the README's pictures"]
fn mini() {
    let Some(mut film) = Film::new("mini", (30, 4), 2.0, true) else {
        return;
    };
    film.wait(1.0);
    for _ in 0..3 {
        film.mouse(MouseEventKind::ScrollDown, (0, 0));
        film.wait(1.0);
    }
    film.end();
}
