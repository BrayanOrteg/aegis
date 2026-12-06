//! Phase 3 acceptance: CUJ 1 and CUJ 4 at the scope's sizes. Numeric and
//! semantic facts are read from `live.reading(&ctx)`; rendering facts are
//! checked against the text buffer; a handful of frames are pinned as
//! snapshots. `TestBackend` + explicit `now`, so nothing touches a terminal,
//! the wall clock or a real CSV.

use aegis::app::{FrameCtx, ModuleEvent};
use aegis::data::bucket::Bucket;
use aegis::data::csv::Sample;
use aegis::modules::energy::live::{self, Live};
use aegis::scope::palette::ORIGINAL;
use aegis::scope::tube::key;
use aegis::scope::view::{self, Status};
use aegis::tariff::{Price, Tariff};
use aegis::theme::Theme;
use chrono::{Datelike, TimeZone, Utc};
use chrono_tz::Europe::Madrid;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;

fn sample(t: i64, cpu: Option<f64>, gpu: Option<f64>, profile: &str) -> Sample {
    Sample {
        t_utc: t,
        cpu_w: cpu,
        gpu_w: gpu,
        profile: (!profile.is_empty()).then(|| profile.to_string()),
    }
}

fn live_with(samples: Vec<Sample>) -> Live {
    let mut l = Live::default();
    l.apply(ModuleEvent::Samples(samples));
    l
}

fn live_failed(msg: &str) -> Live {
    let mut l = Live::default();
    l.apply(ModuleEvent::LoadFailed(msg.to_string()));
    l
}

fn theme() -> Theme {
    // Fixed mode: the scope palette is the original's, so colors are stable.
    Theme::load("/nonexistent/aegis-test/dms-colors.json")
}

fn ctx<'a>(theme: &'a Theme, tariff: &'a Tariff, now: i64, price: Price) -> FrameCtx<'a> {
    let now = Utc.timestamp_opt(now, 0).single().unwrap();
    FrameCtx {
        theme,
        tariff,
        now,
        tz: Madrid,
        phase: 0,
        price,
    }
}

/// The numbers the scope shows, computed from module state only.
fn reading(live: &Live, now: i64, tariff: &Tariff, price: Price) -> view::Reading {
    let theme = theme();
    live.reading(&ctx(&theme, tariff, now, price))
}

fn draw_at_price(
    live: &Live,
    w: u16,
    h: u16,
    now: i64,
    tariff: &Tariff,
    price: Price,
) -> (String, Buffer) {
    let theme = theme();
    let c = ctx(&theme, tariff, now, price);
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| live.render(f, f.area(), &c)).unwrap();
    let buf = term.backend().buffer().clone();
    (to_text(&buf), buf)
}

fn draw(live: &Live, w: u16, h: u16, now: i64) -> (String, Buffer) {
    draw_at_price(live, w, h, now, &Tariff::default(), Price::default())
}

fn draw_at(live: &Live, w: u16, h: u16, now: i64, tariff: &Tariff) -> (String, Buffer) {
    draw_at_price(live, w, h, now, tariff, Price::default())
}

fn to_text(buf: &Buffer) -> String {
    let mut out = String::new();
    for y in 0..buf.area.height {
        let mut line = String::new();
        for x in 0..buf.area.width {
            line.push_str(buf[(x, y)].symbol());
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

/// First cell of `needle`, cell-by-cell so wide glyphs cannot shift the index.
fn find_cell(buf: &Buffer, needle: &str) -> Option<(u16, u16)> {
    let first = needle.chars().next()?;
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            if buf[(x, y)].symbol() != first.to_string() {
                continue;
            }
            let mut acc = String::new();
            let mut cx = x;
            while acc.len() < needle.len() && cx < buf.area.width {
                acc.push_str(buf[(cx, y)].symbol());
                cx += 1;
            }
            if acc == needle {
                return Some((x, y));
            }
        }
    }
    None
}

const T0: i64 = 1_800_000_000;

fn healthy() -> Live {
    live_with(vec![
        sample(T0 - 5, Some(120.0), Some(52.0), "balanced"),
        sample(T0, Some(132.0), Some(55.0), "balanced"),
    ])
}

#[test]
fn reading_reports_values_and_age() {
    let r = reading(&healthy(), T0 + 3, &Tariff::default(), Price::default());
    assert_eq!(r.cpu, Some(132.0));
    assert_eq!(r.gpu, Some(55.0));
    assert_eq!(r.total, Some(187.0), "total = cpu + gpu");
    assert_eq!(r.avg, Some(179.5));
    assert_eq!(r.peak, Some(187.0));
    assert_eq!(r.status, Status::Live(3));
}

#[test]
fn scope_side_100x30() {
    let (text, buf) = draw(&healthy(), 100, 30, T0 + 3);
    insta::assert_snapshot!("scope_side_100x30", text);
    assert!(text.contains("CH1 CPU"), "{text}");
    assert!(text.contains("132 W"), "{text}");
    assert!(text.contains("3 s ago"), "{text}");
    // Fresh values are at full display brightness.
    let (x, y) = find_cell(&buf, "132 W").expect("cpu value drawn");
    assert_eq!(buf[(x, y)].fg, ORIGINAL[key::DISPLAY as usize]);
}

#[test]
fn scope_below_70x24() {
    let (text, _) = draw(&healthy(), 70, 24, T0 + 3);
    insta::assert_snapshot!("scope_below_70x24", text);
    assert!(text.contains("TOTAL 187 W"), "{text}");
}

#[test]
fn scope_compact_44x12() {
    let (text, _) = draw(&healthy(), 44, 12, T0 + 3);
    insta::assert_snapshot!("scope_compact_44x12", text);
    assert!(text.contains("187 W"), "{text}");
    assert!(text.contains("132 W"), "{text}");
}

#[test]
fn scope_no_source_120x40() {
    let (text, _) = draw(&live_failed(live::NO_SOURCE), 120, 40, T0);
    insta::assert_snapshot!("scope_no_source_120x40", text);
    assert!(text.contains("NO SIGNAL"), "{text}");
    assert!(
        text.contains("no data source — is power-meter running?"),
        "{text}"
    );
}

#[test]
fn scope_refuse_39x9() {
    let (text, _) = draw(&healthy(), 39, 9, T0 + 3);
    insta::assert_snapshot!("scope_refuse_39x9", text);
    assert!(
        text.contains("aegis needs at least 40×10 (now 39×9)"),
        "{text}"
    );
    assert!(!text.contains("187 W"), "no half-drawn panel when refusing");
}

#[test]
fn kind_thresholds() {
    use aegis::modules::energy::live::Kind;
    assert_eq!(live::kind(39, 9), Kind::Refuse);
    assert_eq!(live::kind(40, 10), Kind::Compact);
    assert_eq!(live::kind(49, 30), Kind::Compact);
    assert_eq!(live::kind(50, 22), Kind::Below);
    assert_eq!(live::kind(89, 40), Kind::Below);
    assert_eq!(live::kind(90, 24), Kind::Side);
    assert_eq!(live::kind(100, 30), Kind::Side);
}

#[test]
fn unknown_gpu_leaves_total_unknown() {
    let live = live_with(vec![sample(T0, Some(132.0), None, "balanced")]);
    let r = reading(&live, T0 + 2, &Tariff::default(), Price::default());
    assert_eq!(r.cpu, Some(132.0));
    assert_eq!(r.gpu, None);
    assert_eq!(r.total, None, "a partial sum is not a total");

    let (text, _) = draw(&live, 70, 24, T0 + 2);
    assert!(text.contains("GPU —"), "unknown gpu renders as —:\n{text}");
    assert!(text.contains("TOTAL —"), "{text}");
    assert!(
        text.contains("CPU 132 W"),
        "the known component still shows:\n{text}"
    );
}

#[test]
fn zero_watts_is_a_real_measurement() {
    let live = live_with(vec![sample(T0, Some(0.0), Some(0.0), "")]);
    let r = reading(&live, T0 + 1, &Tariff::default(), Price::default());
    assert_eq!(r.cpu, Some(0.0));
    assert_eq!(r.total, Some(0.0), "0.0 is a real measurement, not unknown");
    assert_eq!(
        r.profile.as_deref(),
        None,
        "empty profile column is unknown"
    );
}

#[test]
fn stale_values_dim_and_say_so() {
    let r = reading(&healthy(), T0 + 45, &Tariff::default(), Price::default());
    assert_eq!(r.status, Status::Live(45));

    let (text, buf) = draw(&healthy(), 100, 30, T0 + 45);
    assert!(text.contains("45 s ago — stale"), "{text}");
    let (x, y) = find_cell(&buf, "132 W").expect("cpu value drawn");
    assert_eq!(
        buf[(x, y)].fg,
        ORIGINAL[key::LABEL as usize],
        "stale numbers go dim"
    );
    let (x, y) = find_cell(&buf, "45 s ago — stale").expect("age drawn");
    assert_eq!(buf[(x, y)].fg, ORIGINAL[key::WARN as usize]);
}

#[test]
fn age_warn_between_15_and_30s() {
    let (_, buf) = draw(&healthy(), 100, 30, T0 + 16);
    let (x, y) = find_cell(&buf, "16 s ago").expect("age drawn");
    assert_eq!(buf[(x, y)].fg, ORIGINAL[key::WARN as usize]);
}

#[test]
fn no_source_and_collecting() {
    let r = reading(
        &live_failed(live::NO_SOURCE),
        T0,
        &Tariff::default(),
        Price::default(),
    );
    assert_eq!(r.status, Status::NoSource(live::NO_SOURCE.to_string()));

    let r = reading(
        &live_with(Vec::new()),
        T0,
        &Tariff::default(),
        Price::default(),
    );
    assert_eq!(r.status, Status::Collecting);
}

#[test]
fn late_tail_uses_the_newest_row_not_the_last_written() {
    // the file is append-only, but a rewrite can reorder; trust the timestamp
    let mut l = live_with(vec![sample(T0, Some(10.0), Some(1.0), "")]);
    l.apply(ModuleEvent::Samples(vec![
        sample(T0 + 5, Some(20.0), Some(2.0), ""),
        sample(T0, Some(10.0), Some(1.0), ""),
    ]));
    assert_eq!(l.age_s(T0 + 9), Some(4));
    assert_eq!(l.latest().unwrap().cpu_w, Some(20.0));
}

/// One folded hour of `cpu_w` + `gpu_w` at `hour` of `now`'s local Madrid day.
fn hour_bucket(now: i64, hour: u32, cpu_w: f64, gpu_w: f64) -> Bucket {
    let dt = Utc
        .timestamp_opt(now, 0)
        .single()
        .unwrap()
        .with_timezone(&Madrid);
    let start = Madrid
        .with_ymd_and_hms(dt.year(), dt.month(), dt.day(), 0, 0, 0)
        .earliest()
        .unwrap()
        .timestamp()
        + i64::from(hour) * 3600;
    Bucket {
        hour_utc: start,
        cpu_uj: (cpu_w * 3600.0 * 1e6) as u64,
        gpu_uj: (gpu_w * 3600.0 * 1e6) as u64,
        cpu_covered_s: 3600,
        gpu_covered_s: 3600,
        dropped_gaps: 0,
    }
}

fn tariff_from(content: &str) -> Tariff {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tariff");
    std::fs::write(&path, content).unwrap();
    Tariff::load(&path)
}

fn tariff_at(rate: f64) -> Tariff {
    tariff_from(&format!(
        "cop_per_kwh = {rate}\nlabel = Sample utility A, subsistencia (nov-2026)\n"
    ))
}

#[test]
fn today_running_total_and_hours() {
    let mut live = Live::default();
    live.apply(ModuleEvent::Samples(vec![sample(
        T0,
        Some(132.0),
        Some(55.0),
        "balanced",
    )]));
    live.apply(ModuleEvent::Buckets(vec![
        hour_bucket(T0, 8, 100.0, 50.0),
        hour_bucket(T0, 9, 100.0, 50.0),
        hour_bucket(T0, 10, 100.0, 50.0),
    ]));
    let r = reading(&live, T0 + 3, &tariff_at(535.71), Price::Subsistence);
    // 3 h x (100 + 50) W = 0.45 kWh; x 535.71 = $241.07
    assert_eq!(r.today_kwh, Some(0.45));
    assert_eq!(r.today_hours, 3);
    assert_eq!(r.money.as_deref(), Some("$241"));
}

#[test]
fn today_is_a_dash_until_an_hour_is_folded() {
    let r = reading(&healthy(), T0 + 3, &tariff_at(535.71), Price::default());
    assert_eq!(r.today_kwh, None, "no folded hour is not zero");
    assert_eq!(r.today_hours, 0);
}

#[test]
fn two_price_readings() {
    let tariff = tariff_from(
        "cop_per_kwh = 535.71\nlabel = Sample utility A, subsistencia (nov-2026)\n\
         cop_per_kwh_above = 960.38\nlabel_above = Sample utility A, tarifa plena (nov-2026)\n",
    );
    assert!(tariff.two_rates());

    let mut live = Live::default();
    live.apply(ModuleEvent::Samples(vec![sample(
        T0,
        Some(132.0),
        Some(55.0),
        "balanced",
    )]));
    live.apply(ModuleEvent::Buckets(vec![
        hour_bucket(T0, 8, 100.0, 50.0),
        hour_bucket(T0, 9, 100.0, 50.0),
        hour_bucket(T0, 10, 100.0, 50.0),
    ]));

    let avg = reading(&live, T0 + 3, &tariff, Price::Subsistence);
    let marg = reading(&live, T0 + 3, &tariff, Price::Full);
    assert_eq!(avg.money.as_deref(), Some("$241"));
    assert_eq!(marg.money.as_deref(), Some("$432"));
    assert_eq!(avg.rate.as_deref(), Some("@ $536/kWh media"));
    assert_eq!(marg.rate.as_deref(), Some("@ $960/kWh marginal"));
    assert_eq!(
        marg.label.as_deref(),
        Some("Sample utility A, tarifa plena (nov-2026)"),
        "the label follows the rate"
    );
}

#[test]
fn the_longest_allowed_label_is_never_clipped() {
    let tariff = tariff_from(&format!(
        "cop_per_kwh = 535.71\nlabel = {}\n",
        "e".repeat(60)
    ));
    let mut live = Live::default();
    live.apply(ModuleEvent::Samples(vec![sample(
        T0,
        Some(132.0),
        Some(55.0),
        "balanced",
    )]));
    live.apply(ModuleEvent::Buckets(vec![hour_bucket(T0, 8, 100.0, 50.0)]));
    let (text, _) = draw_at(&live, 100, 30, T0 + 3, &tariff);
    // The loader caps at 48; the side panel wraps it to two 24-column rows, so
    // the whole label lands and no run overflows.
    assert_eq!(
        text.matches(&"e".repeat(24)).count(),
        2,
        "the 48 'e' label lands whole, as two 24-column rows:\n{text}"
    );
    assert!(!text.contains(&"e".repeat(49)), "never a 49-run:\n{text}");
}
