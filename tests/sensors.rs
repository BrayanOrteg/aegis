//! The Sensors screen: wide, narrow, without data and with a gap. Drawn from
//! made-up readings and a fixed clock.

mod pixels;

use aegis::app::{FrameCtx, ModuleEvent};
use aegis::data::csv;
use aegis::hw::{Core, Cpu, DiskIo, Gpu, Hardware, KEPT, Ram, Sample};
use aegis::modules::energy::live::Live;
use aegis::modules::sensors::{self, Sensors};
use aegis::tariff::{Price, Tariff};
use aegis::theme::{Role, Theme};
use chrono::{TimeZone, Utc};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;

const GIB: u64 = 1 << 30;

fn now() -> i64 {
    Utc.with_ymd_and_hms(2026, 12, 9, 18, 30, 0)
        .unwrap()
        .timestamp()
}

/// The `i`-th reading of ten minutes in which the PC goes from idle to busy.
fn reading(i: usize) -> Sample {
    let x = i as f64 / KEPT as f64;
    Sample {
        t: now() - 2 * (KEPT - 1 - i) as i64,
        cpu: Cpu {
            name: Some("Ryzen 7 5700X".into()),
            load: Some(100.0 * x),
            temp: Some(40.0 + 45.0 * x),
        },
        cores: (0..16)
            .map(|k| Core {
                load: Some(100.0 * f64::from(k) / 15.0),
                mhz: Some(3400.0 + 80.0 * f64::from(k)),
            })
            .collect(),
        ram: Ram {
            used: Some(6 * GIB + (10.0 * x) as u64 * GIB),
            total: Some(32 * GIB),
            swap: Some(0),
        },
        gpu: Gpu {
            name: Some("Radeon RX 9060 XT".into()),
            load: Some(99.0 * x),
            core_mhz: Some(100.0 + 2900.0 * x),
            mem_mhz: Some(2516.0),
            mem_load: Some(46.0),
            mem_peak: Some(322e9),
            vram_used: Some(2 * GIB + (12.0 * x) as u64 * GIB),
            vram_total: Some(16 * GIB),
            edge: Some(45.0 + 20.0 * x),
            junction: Some(50.0 + 35.0 * x),
            mem_temp: Some(94.0),
            fan: Some(1250.0),
            mv: Some(980.0),
            cap_w: Some(170.0),
        },
        disk_io: Some(DiskIo::default()),
        space: None,
    }
}

/// The readings that `keep` lets through, and the same minutes of power.
fn hardware(keep: impl Fn(usize) -> bool) -> (Hardware, Live) {
    let mut hw = Hardware::default();
    for i in (0..KEPT).filter(|&i| keep(i)) {
        hw.apply(reading(i));
    }
    let mut live = Live::default();
    let rows = (0..KEPT).step_by(2).filter(|&i| keep(i)).map(|i| {
        let x = i as f64 / KEPT as f64;
        csv::Sample {
            t_utc: reading(i).t,
            cpu_w: Some(30.0 + 60.0 * x),
            gpu_w: Some(20.0 + 140.0 * x),
            profile: None,
        }
    });
    live.apply(ModuleEvent::Samples(rows.collect()));
    (hw, live)
}

fn draw(s: &Sensors, hw: &Hardware, live: &Live, at: i64, w: u16, h: u16) -> Buffer {
    let theme = Theme::load("/nonexistent/aegis-test/dms-colors.json");
    let tariff = Tariff::default();
    let ctx = FrameCtx {
        theme: &theme,
        tariff: &tariff,
        now: Utc.timestamp_opt(at, 0).unwrap(),
        tz: chrono_tz::UTC,
        price: Price::default(),
    };
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| s.render(f, f.area(), &ctx, hw, live))
        .unwrap();
    term.backend().buffer().clone()
}

fn text(buf: &Buffer) -> String {
    let a = buf.area;
    (0..a.height)
        .map(|y| (0..a.width).map(|x| buf[(x, y)].symbol()).collect())
        .collect::<Vec<String>>()
        .join("\n")
}

#[test]
fn snapshots() {
    let s = Sensors::default();
    let (hw, live) = hardware(|_| true);
    let shot = |w, h| text(&draw(&s, &hw, &live, now(), w, h));
    insta::assert_snapshot!("sensors_wide_112x34", shot(112, 34));
    insta::assert_snapshot!("sensors_min_wide_92x26", shot(92, 26));
    insta::assert_snapshot!("sensors_cpu_60x20", shot(60, 20));
}

#[test]
fn the_gpu_alone() {
    let mut s = Sensors::default();
    let (hw, live) = hardware(|_| true);
    draw(&s, &hw, &live, now(), 60, 20);
    assert!(s.on_key(KeyCode::Right));
    let shot = text(&draw(&s, &hw, &live, now(), 60, 20));
    insta::assert_snapshot!("sensors_gpu_60x20", shot);
    assert!(!s.on_key(KeyCode::Enter), "not its key");
}

/// Nothing read yet: every value is a dash, and none is a zero.
#[test]
fn without_data_every_value_is_a_dash() {
    let shot = text(&draw(
        &Sensors::default(),
        &Hardware::default(),
        &Live::default(),
        now(),
        92,
        26,
    ));
    assert!(!shot.contains("0 %") && !shot.contains("0 °C"), "{shot}");
    insta::assert_snapshot!("sensors_no_data_92x26", shot);
}

/// The mini mode's view, with the widest values it must hold, and empty.
#[test]
fn the_mini_view() {
    let theme = Theme::load("/nonexistent/aegis-test/dms-colors.json");
    let tariff = Tariff::default();
    let ctx = FrameCtx {
        theme: &theme,
        tariff: &tariff,
        now: Utc.timestamp_opt(now(), 0).unwrap(),
        tz: chrono_tz::UTC,
        price: Price::default(),
    };
    let shot = |hw: &Hardware| {
        let mut term = Terminal::new(TestBackend::new(30, 4)).unwrap();
        term.draw(|f| Sensors::default().render_mini(f, f.area(), &ctx, hw))
            .unwrap();
        text(term.backend().buffer())
    };
    insta::assert_snapshot!("sensors_mini_30x4", shot(&hardware(|_| true).0));
    insta::assert_snapshot!("sensors_mini_no_data", shot(&Hardware::default()));
    let mut s = reading(KEPT - 1);
    s.cpu.temp = Some(100.0);
    s.ram.used = Some(100 * GIB);
    s.ram.total = Some(128 * GIB);
    let mut hw = Hardware::default();
    hw.apply(s);
    insta::assert_snapshot!("sensors_mini_widest", shot(&hw));
}

/// Four minutes asleep are blank in every curve, not a line or a zero.
#[test]
fn a_gap_is_drawn_as_a_gap() {
    let (hw, live) = hardware(|i| !(90..210).contains(&i));
    let shot = text(&draw(&Sensors::default(), &hw, &live, now(), 112, 34));
    insta::assert_snapshot!("sensors_gap_112x34", shot);
}

/// The GPU stopped answering: the last values stay, dimmed, and the box says
/// since when. The watts come from elsewhere and keep their colour.
#[test]
fn an_old_reading_says_how_old_it_is() {
    let (hw, mut live) = hardware(|_| true);
    let late = now() + 14;
    live.apply(ModuleEvent::Samples(vec![csv::Sample {
        t_utc: late,
        cpu_w: Some(90.0),
        gpu_w: Some(160.0),
        profile: None,
    }]));
    let buf = draw(&Sensors::default(), &hw, &live, late, 112, 34);
    let shot = text(&buf);
    assert!(
        shot.contains("no responde · último dato hace 14 s"),
        "{shot}"
    );
    let roles = Theme::load("/nonexistent/aegis-test/dms-colors.json").roles();
    let color = |what: &str| {
        let (y, line) = shot
            .lines()
            .enumerate()
            .find(|(_, l)| l.contains(what))
            .unwrap();
        let at = line.find(what).unwrap();
        let x = line[..at].chars().count();
        buf[(x as u16, y as u16)].fg
    };
    assert_eq!(color("100 %"), roles.get(Role::Dim));
    assert_ne!(color("90.0 W"), roles.get(Role::Dim));
}

#[test]
fn heat_warns_before_the_limit() {
    assert_eq!(sensors::heat(45.0, false), Role::Info);
    assert_eq!(sensors::heat(60.0, false), Role::Ok);
    assert_eq!(sensors::heat(70.0, false), Role::Highlight);
    assert_eq!(sensors::heat(85.0, false), Role::Warn);
    assert_eq!(
        sensors::heat(85.0, true),
        Role::Highlight,
        "a hot spot bears more"
    );
    assert_eq!(sensors::heat(95.0, false), Role::Critical);
}

/// The temperatures' curves move, more the hotter it is, and nothing else.
#[test]
fn the_temperatures_ripple_with_the_heat() {
    let moved = |temp: Option<f64>| {
        let (mut hw, live) = hardware(|_| true);
        let mut r = reading(KEPT - 1);
        r.cpu.temp = temp;
        r.gpu.edge = temp;
        hw.apply(r);
        let mut s = Sensors::default();
        assert_eq!(s.moves(&hw, now()), temp.is_some());
        let mut last = text(&draw(&s, &hw, &live, now(), 112, 48));
        let mut rows = std::collections::BTreeSet::new();
        let mut cells = 0;
        for k in 1..100 {
            s.animate(f64::from(k) * 0.05, &hw, now());
            let shot = text(&draw(&s, &hw, &live, now(), 112, 48));
            for (y, (a, b)) in last.lines().zip(shot.lines()).enumerate() {
                let n = a.chars().zip(b.chars()).filter(|(a, b)| a != b).count();
                cells += n;
                if n > 0 {
                    rows.insert(y);
                }
            }
            last = shot;
        }
        let title = last
            .lines()
            .position(|l| l.contains("Temperatura"))
            .unwrap();
        let end = last.lines().position(|l| l.contains("Hilos")).unwrap();
        assert!(rows.iter().all(|y| (title..end).contains(y)), "{rows:?}");
        cells
    };
    assert_eq!(moved(None), 0);
    let (cold, hot) = (moved(Some(40.0)), moved(Some(92.0)));
    assert!(cold > 0 && hot > 3 * cold, "{cold} {hot}");
}

#[test]
#[ignore = "pictures to look at: AEGIS_SHOTS=folder"]
fn pictures() {
    // busier some minutes ago
    let mut hw = Hardware::default();
    (0..KEPT).for_each(|i| {
        let x = i as f64;
        let wave = (x / 9.0).sin() * 30.0 + (x / 2.3).sin() * 14.0;
        let k = if i < 180 { x * 1.3 + 40.0 } else { 90.0 };
        let k = (k + wave).clamp(0.0, KEPT as f64 - 1.0) as usize;
        hw.apply(Sample {
            t: reading(i).t,
            ..reading(k)
        });
    });
    let mut live = Live::default();
    let rows = (0..KEPT).step_by(2).map(|i| {
        let x = i as f64;
        csv::Sample {
            t_utc: reading(i).t,
            cpu_w: Some(60.0 + 25.0 * (x / 11.0).sin() + 9.0 * (x / 3.0).sin()),
            gpu_w: Some(90.0 + 60.0 * (x / 40.0).sin() + 9.0 * (x / 3.0).sin()),
            profile: None,
        }
    });
    live.apply(ModuleEvent::Samples(rows.collect()));
    let save = |name: &str, s: &Sensors, hw: &Hardware, size: (u16, u16)| {
        pixels::save(name, size, |theme, f| {
            let ctx = FrameCtx {
                theme,
                tariff: &Tariff::default(),
                now: Utc.timestamp_opt(now(), 0).unwrap(),
                tz: chrono_tz::UTC,
                price: Price::default(),
            };
            s.render(f, f.area(), &ctx, hw, &live);
        });
    };
    let mut s = Sensors::default();
    let mut t = 0.0;
    let mut run = |s: &mut Sensors, hw: &Hardware, frames: u32| {
        for _ in 0..frames {
            t += 0.05;
            s.animate(t, hw, now());
        }
    };
    run(&mut s, &hw, 100);
    save("sensors", &s, &hw, (112, 34));
    save("sensors-92", &s, &hw, (92, 26));
    save("sensors-full", &s, &hw, (199, 53));
    save("sensors-min", &s, &hw, (60, 20));
    s.on_key(KeyCode::Right);
    save("sensors-min-gpu", &s, &hw, (60, 20));
    // the same minutes ending cold, and hot, with the ripple as it goes
    for (name, cpu, gpu) in [
        ("cold", 38.0, 36.0),
        ("warm", 72.0, 68.0),
        ("hot", 93.0, 88.0),
    ] {
        let mut hw = hw.clone();
        for i in 0..60 {
            let mut r = reading(KEPT - 1);
            r.t = now() - 118 + 2 * i;
            (r.cpu.temp, r.gpu.edge) = (Some(cpu), Some(gpu));
            hw.apply(r);
        }
        run(&mut s, &hw, 100);
        for k in 0..3 {
            save(&format!("wave-{name}-{k}"), &s, &hw, (112, 40));
            run(&mut s, &hw, 8);
        }
    }
}
