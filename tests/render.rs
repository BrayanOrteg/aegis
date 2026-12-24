//! The live panel: CUJ 1 and CUJ 4 at the panel's sizes. Numeric and
//! semantic facts are read from `live.data(&ctx)`; rendering facts are
//! checked against the text buffer; a handful of frames are pinned as
//! snapshots. `TestBackend` + explicit `now`, so nothing touches a terminal,
//! the wall clock or a real CSV.

use aegis::app::{FrameCtx, ModuleEvent};
use aegis::data::bucket::Bucket;
use aegis::data::csv::Sample;
use aegis::modules::energy::live::{self, Live};
use aegis::modules::energy::panel::{Feed, Hit, PanelData};
use aegis::screen::Range;
use aegis::tariff::{Price, Tariff};
use aegis::theme::palette::FIXED;
use aegis::theme::{Role, Theme};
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
    l.tz = Madrid;
    l.apply(ModuleEvent::Samples(samples));
    l
}

fn live_failed(msg: &str) -> Live {
    let mut l = Live::default();
    l.apply(ModuleEvent::LoadFailed(msg.to_string()));
    l
}

fn theme() -> Theme {
    // No dms file: the fixed palette, so colors are stable.
    Theme::load("/nonexistent/aegis-test/dms-colors.json")
}

fn ctx<'a>(theme: &'a Theme, tariff: &'a Tariff, now: i64, price: Price) -> FrameCtx<'a> {
    let now = Utc.timestamp_opt(now, 0).single().unwrap();
    FrameCtx {
        theme,
        tariff,
        now,
        tz: Madrid,
        price,
    }
}

/// The numbers the panel shows, computed from module state only.
fn data(live: &Live, now: i64, tariff: &Tariff, price: Price) -> PanelData {
    let theme = theme();
    live.data(&ctx(&theme, tariff, now, price))
}

fn draw_at(live: &Live, w: u16, h: u16, now: i64, tariff: &Tariff) -> (String, Buffer) {
    let theme = theme();
    let c = ctx(&theme, tariff, now, Price::default());
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| live.render(f, f.area(), &c)).unwrap();
    let buf = term.backend().buffer().clone();
    (to_text(&buf), buf)
}

fn draw(live: &Live, w: u16, h: u16, now: i64) -> (String, Buffer) {
    draw_at(live, w, h, now, &Tariff::default())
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

fn fg_of(buf: &Buffer, needle: &str) -> ratatui::style::Color {
    let (x, y) = find_cell(buf, needle).unwrap_or_else(|| panic!("{needle:?} not drawn"));
    buf[(x, y)].fg
}

const T0: i64 = 1_800_000_000;

fn healthy() -> Live {
    live_with(vec![
        sample(T0 - 5, Some(120.0), Some(52.0), "balanced"),
        sample(T0, Some(132.0), Some(55.0), "balanced"),
    ])
}

#[test]
fn data_reports_values_and_age() {
    let d = data(&healthy(), T0 + 3, &Tariff::default(), Price::default());
    assert_eq!(d.cpu, Some(132.0));
    assert_eq!(d.gpu, Some(55.0));
    assert_eq!(d.total, Some(187.0), "total = cpu + gpu");
    assert_eq!(d.feed, Feed::Live(3));
    assert_eq!(d.profile.as_deref(), Some("balanced"));
    assert_eq!(d.series.len(), 2);
}

#[test]
fn panel_full_100x30() {
    let (text, buf) = draw(&healthy(), 100, 30, T0 + 3);
    insta::assert_snapshot!("panel_full_100x30", text);
    for s in [
        "CPU",
        "132 W",
        "55.0 W",
        "187 W",
        "alto",
        "● hace 3 s",
        "Consumo",
        "Potencia ahora",
    ] {
        assert!(text.contains(s), "{s:?} missing:\n{text}");
    }
    // A fresh total wears its band's color: 187 W is "alto".
    assert_eq!(fg_of(&buf, "187 W"), FIXED.get(Role::Warn));
    assert_eq!(fg_of(&buf, "132 W"), FIXED.get(Role::Fg));
}

#[test]
fn panel_compact_70x20() {
    let (text, _) = draw(&healthy(), 70, 20, T0 + 3);
    insta::assert_snapshot!("panel_compact_70x20", text);
    assert!(text.contains("187 W"), "{text}");
    assert!(text.contains("Semana"), "{text}");
}

#[test]
fn panel_minimal_44x12() {
    let (text, _) = draw(&healthy(), 44, 12, T0 + 3);
    insta::assert_snapshot!("panel_minimal_44x12", text);
    assert!(text.contains("187 W"), "{text}");
    assert!(text.contains("132 W"), "{text}");
}

#[test]
fn panel_no_source_120x40() {
    let (text, buf) = draw(&live_failed(live::NO_SOURCE), 120, 40, T0);
    insta::assert_snapshot!("panel_no_source_120x40", text);
    assert!(
        text.contains("sin fuente de datos: ¿está corriendo power-meter?"),
        "{text}"
    );
    assert_eq!(fg_of(&buf, "● sin fuente"), FIXED.get(Role::Critical));
}

#[test]
fn panel_refuse_39x9() {
    let (text, _) = draw(&healthy(), 39, 9, T0 + 3);
    insta::assert_snapshot!("panel_refuse_39x9", text);
    assert!(text.contains("aegis necesita al menos 40×10"), "{text}");
    assert!(!text.contains("187 W"), "no half-drawn panel when refusing");
}

#[test]
fn kind_thresholds() {
    use aegis::modules::energy::live::Kind;
    assert_eq!(live::kind(39, 9), Kind::Refuse);
    assert_eq!(live::kind(40, 10), Kind::Minimal);
    assert_eq!(live::kind(59, 30), Kind::Minimal);
    assert_eq!(live::kind(60, 18), Kind::Compact);
    assert_eq!(live::kind(91, 40), Kind::Compact);
    assert_eq!(live::kind(92, 26), Kind::Full);
    assert_eq!(live::kind(283, 64), Kind::Full);
}

#[test]
fn unknown_gpu_leaves_total_unknown() {
    let live = live_with(vec![sample(T0, Some(132.0), None, "")]);
    let d = data(&live, T0 + 2, &Tariff::default(), Price::default());
    assert_eq!(d.cpu, Some(132.0));
    assert_eq!(d.gpu, None);
    assert_eq!(d.total, None, "a partial sum is not a total");
    let (text, _) = draw(&live, 100, 30, T0 + 2);
    assert!(text.contains("132 W"), "{text}");
    assert!(text.contains("│ —"), "unknown renders as —:\n{text}");
    assert!(!text.contains("132 W ·"), "no total from one part:\n{text}");
}

#[test]
fn zero_watts_is_a_real_measurement() {
    let live = live_with(vec![sample(T0, Some(0.0), Some(0.0), "")]);
    let d = data(&live, T0 + 1, &Tariff::default(), Price::default());
    assert_eq!(d.cpu, Some(0.0));
    assert_eq!(d.total, Some(0.0), "0.0 is a real measurement, not unknown");
    let (text, _) = draw(&live, 100, 30, T0 + 1);
    assert!(text.contains("0.0 W"), "{text}");
}

#[test]
fn stale_values_stay_dimmed_and_the_meter_says_so() {
    let d = data(&healthy(), T0 + 45, &Tariff::default(), Price::default());
    assert_eq!(d.feed, Feed::Live(45));
    let (text, buf) = draw(&healthy(), 100, 30, T0 + 45);
    assert!(text.contains("● sin datos hace 45 s"), "{text}");
    assert_eq!(fg_of(&buf, "● sin datos"), FIXED.get(Role::Critical));
    assert_eq!(
        fg_of(&buf, "132 W"),
        FIXED.get(Role::Dim),
        "stale = dim, not gone"
    );
    assert!(text.contains("sin datos frescos"), "{text}");
}

#[test]
fn age_warn_between_15_and_30s() {
    let (text, buf) = draw(&healthy(), 100, 30, T0 + 20);
    assert!(text.contains("● hace 20 s"), "{text}");
    assert_eq!(fg_of(&buf, "● hace 20 s"), FIXED.get(Role::Warn));
    assert_eq!(fg_of(&buf, "132 W"), FIXED.get(Role::Fg), "not stale yet");
}

#[test]
fn no_source_and_collecting() {
    let d = data(
        &live_failed(live::NO_SOURCE),
        T0,
        &Tariff::default(),
        Price::default(),
    );
    assert_eq!(d.feed, Feed::NoSource(live::NO_SOURCE.to_string()));
    let d = data(&live_with(vec![]), T0, &Tariff::default(), Price::default());
    assert_eq!(d.feed, Feed::Collecting);
    let (text, _) = draw(&live_with(vec![]), 100, 30, T0);
    assert!(text.contains("● esperando datos"), "{text}");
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
        "cop_per_kwh = {rate}\nlabel = Example utility, subsidized rate\n"
    ))
}

fn folded() -> Live {
    let mut live = live_with(vec![sample(T0, Some(132.0), Some(55.0), "balanced")]);
    live.apply(ModuleEvent::Buckets(vec![
        hour_bucket(T0, 8, 100.0, 50.0),
        hour_bucket(T0, 9, 100.0, 50.0),
        hour_bucket(T0, 10, 100.0, 50.0),
    ]));
    live
}

#[test]
fn today_running_total_and_money() {
    let d = data(&folded(), T0 + 3, &tariff_at(500.0), Price::Subsistence);
    // 3 h x (100 + 50) W = 0.45 kWh; x 500 = $225
    let today = d.totals.today.unwrap();
    assert!((today - 0.45).abs() < 1e-9, "{today}");
    assert_eq!(d.money[0].as_deref(), Some("$225"));
    let (text, _) = draw_at(&folded(), 100, 30, T0 + 3, &tariff_at(500.0));
    assert!(text.contains("0.45 kWh"), "{text}");
}

#[test]
fn today_is_a_dash_until_an_hour_is_folded() {
    let d = data(&healthy(), T0 + 3, &tariff_at(500.0), Price::default());
    assert_eq!(d.totals.today, None, "no folded hour is not zero");
    assert_eq!(d.money[0], None);
}

#[test]
fn two_price_readings() {
    let tariff = tariff_from(
        "cop_per_kwh = 500\nlabel = Example utility, subsidized rate\n\
         cop_per_kwh_above = 900\nlabel_above = Example utility, full rate\n",
    );
    assert!(tariff.two_rates());
    let avg = data(&folded(), T0 + 3, &tariff, Price::Subsistence);
    let marg = data(&folded(), T0 + 3, &tariff, Price::Full);
    assert_eq!(avg.money[0].as_deref(), Some("$225"));
    assert_eq!(marg.money[0].as_deref(), Some("$405"));
    assert_eq!(avg.rate.as_deref(), Some("@ $500/kWh media"));
    assert_eq!(marg.rate.as_deref(), Some("@ $900/kWh marginal"));
    assert!(marg.two_rates);
}

#[test]
fn no_tariff_means_no_money_on_the_panel() {
    let (text, _) = draw(&folded(), 100, 30, T0 + 3);
    assert!(!text.contains('$'), "{text}");
    assert!(text.contains("sin tarifa"), "{text}");
}

#[test]
fn clicking_hoy_semana_mes_opens_that_range() {
    let live = folded();
    let (_, buf) = draw(&live, 100, 30, T0 + 3);
    for (word, range) in [
        ("Hoy ", Range::Today),
        ("Semana", Range::Week),
        ("Mes ", Range::Month),
    ] {
        let (x, y) = find_cell(&buf, word).unwrap_or_else(|| panic!("{word}"));
        assert_eq!(live.on_click(x + 6, y), Some(Hit::Open(range)), "{word}");
    }
    assert_eq!(live.on_click(0, 0), None);
}

#[test]
fn a_backfill_after_the_tail_still_counts_the_whole_day() {
    // Madrid midnight before T0, then a row every 5 s for an hour.
    let start = Madrid
        .with_ymd_and_hms(2027, 1, 15, 0, 0, 0)
        .unwrap()
        .timestamp();
    let rows: Vec<Sample> = (0..720)
        .map(|i| sample(start + i * 5, Some(30.0 + (i % 7) as f64), Some(10.0), ""))
        .collect();
    let mut live = live_with(rows[rows.len() - 240..].to_vec());
    live.apply(ModuleEvent::Backfill(rows.clone()));
    let d = data(&live, start + 3600, &Tariff::default(), Price::default());
    let cov = d.coverage.unwrap();
    assert!(cov > 0.99, "{cov}");
    assert_eq!(d.peak.as_ref().map(|p| p.0), Some(46.0));
}

/// The mini window's view: with a tariff and without it, at its widest, and
/// with nothing to show.
#[test]
fn the_mini_view() {
    let theme = theme();
    let says = |l: &Live, now: i64, tariff: &Tariff| {
        let view = l.mini(&ctx(&theme, tariff, now, Price::default()));
        assert_eq!(view.clash(), None);
        view.says()
    };
    let now = 1_765_000_000;
    let past = |watts: fn(i64) -> f64| {
        let row = |i| sample(now - 300 + 2 * i, Some(70.6), Some(watts(i)), "");
        live_with((0..=150).map(row).collect())
    };
    let paid = tariff_from("cop_per_kwh = 900\n");
    let l = past(|i| 20.0 + 1.15 * i as f64);
    assert_eq!(
        says(&l, now, &Tariff::default()),
        "CPU 71 W GPU 192 W\n263W\nHoy —"
    );
    assert_eq!(
        says(&l, now + 60, &paid),
        "CPU — GPU —\n—\nHoy —",
        "too old"
    );
    let small = past(|_| 4.2);
    assert!(says(&small, now, &paid).contains("74.8W"));
    let large = past(|_| 930.0);
    assert!(says(&large, now, &paid).contains("1001W"));
    assert!(says(&Live::default(), now, &paid).contains("esperando"));
    let why = "no such file: /var/log/power/a-very-long-name.csv";
    assert!(says(&live_failed(why), now, &paid).contains("…"));
}
