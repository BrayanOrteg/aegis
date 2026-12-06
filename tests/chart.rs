//! The chart: the running total adds up to the fold's energy, time without
//! records is not part of the line, and every key stays on this chart.

use aegis::app::{FrameCtx, ModuleEvent};
use aegis::data::bucket::Bucket;
use aegis::modules::energy::calendar::Span;
use aegis::modules::energy::chart::{Chart, DRAW_S, MIN_H, MIN_W, milestones, plot};
use aegis::tariff::{Price, Tariff};
use aegis::theme::Theme;
use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use chrono_tz::Europe::Madrid;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::KeyCode;

const H: i64 = 3600;

/// Thursday 2026-01-15, 10:30 in Madrid.
fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 1, 15, 9, 30, 0).unwrap()
}

fn day(m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, m, d).unwrap()
}

fn at(d: NaiveDate, hour: u32) -> i64 {
    let t = d.and_hms_opt(hour, 0, 0).unwrap();
    Madrid.from_local_datetime(&t).unwrap().timestamp()
}

/// `secs` of `watts`, split 2:1 between CPU and GPU.
fn bucket(hour_utc: i64, watts: u64, secs: u32) -> Bucket {
    let uj = watts * u64::from(secs) * 1_000_000;
    Bucket {
        hour_utc,
        cpu_uj: uj / 3 * 2,
        gpu_uj: uj / 3,
        cpu_covered_s: secs,
        gpu_covered_s: secs,
        dropped_gaps: 0,
    }
}

fn record() -> Vec<Bucket> {
    let mut v = Vec::new();
    for (d, hours, w) in [(12, 18..23, 90), (13, 20..22, 210), (15, 0..10, 60)] {
        v.extend(hours.map(|h| bucket(at(day(1, d), h), w, 3600)));
    }
    v.push(bucket(at(day(1, 15), 10), 60, 1800)); // the hour in progress
    v
}

fn chart(scope: Option<Span>, d: NaiveDate) -> Chart {
    let mut c = Chart::default();
    c.apply(ModuleEvent::Buckets(record()));
    c.open(scope, d);
    c
}

fn drawn(scope: Option<Span>, d: NaiveDate) -> Chart {
    let mut c = chart(scope, d);
    c.animate(5.0);
    c.animate(5.0 + DRAW_S);
    c
}

fn text(c: &Chart, w: u16, h: u16, priced: bool) -> String {
    let theme = Theme::load("/nonexistent/aegis-test/dms-colors.json");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tariff");
    if priced {
        std::fs::write(&path, "cop_per_kwh = 1000\n").unwrap();
    }
    let ctx = FrameCtx {
        theme: &theme,
        tariff: &Tariff::load(&path),
        now: now(),
        tz: Madrid,
        price: Price::default(),
    };
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| c.render(f, f.area(), &ctx)).unwrap();
    let buf = term.backend().buffer();
    (0..h)
        .map(|y| {
            let line: String = (0..w).map(|x| buf[(x, y)].symbol()).collect();
            line.trim_end().to_string() + "\n"
        })
        .collect()
}

#[test]
fn the_line_ends_at_the_energy_of_the_range_at_any_width() {
    let range = (at(day(1, 12), 0), at(day(1, 19), 0));
    for n in [7, 50, 168, 271, 1000] {
        let p = plot(&record(), range, now().timestamp(), n);
        assert!((p.total - 1.5).abs() < 1e-9, "{}", p.total);
        let last = p.cols.last().unwrap();
        assert!((last.total - p.total).abs() < 1e-9, "{n}: {}", last.total);
        assert_eq!(last.end, now().timestamp(), "nothing past now");
        assert!(p.cols.windows(2).all(|c| c[0].total <= c[1].total));
    }
}

#[test]
fn time_without_records_is_flat_and_marked() {
    let range = (at(day(1, 13), 0), at(day(1, 14), 0));
    let p = plot(&record(), range, now().timestamp(), 24);
    assert_eq!(p.cols.len(), 24);
    for (h, c) in p.cols.iter().enumerate() {
        assert_eq!(c.rate.is_some(), (20..22).contains(&h), "hour {h}");
    }
    assert!((p.cols[20].rate.unwrap() - 0.21).abs() < 1e-9);
    assert_eq!(p.cols[19].total, 0.0);
    assert_eq!(p.cols[21].total, p.cols[23].total);
}

#[test]
fn the_hour_in_progress_ends_now() {
    let range = (at(day(1, 15), 0), at(day(1, 16), 0));
    let p = plot(&record(), range, now().timestamp(), 48);
    assert_eq!(p.cols.len(), 21, "10:30 is 21 half hours in");
    // half an hour measured at 60 W is a rate of 60 W, not 30
    assert!((p.cols[20].rate.unwrap() - 0.06).abs() < 1e-9);
}

#[test]
fn a_dst_day_keeps_its_23_hours() {
    let d = day(3, 29);
    let range = (at(d, 0), at(day(3, 30), 0));
    assert_eq!((range.1 - range.0) / H, 23);
    let p = plot(&[bucket(at(d, 23), 90, 3600)], range, i64::MAX / 4, 23);
    assert!(p.cols[22].rate.is_some() && p.cols[21].rate.is_none());
}

#[test]
fn milestones_are_the_last_three_round_numbers() {
    let near = |got: Vec<f64>, want: &[f64]| {
        assert_eq!(got.len(), want.len(), "{got:?}");
        assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9 * b));
    };
    near(milestones(0.52), &[0.1, 0.25, 0.5]);
    near(milestones(2759.0), &[500.0, 1000.0, 2500.0]);
    near(milestones(1.0), &[0.25, 0.5, 1.0]);
    near(milestones(0.0), &[]);
}

#[test]
fn it_draws_itself_once_and_space_draws_it_again() {
    let mut c = chart(Some(Span::Day), day(1, 12));
    assert!(c.animated());
    c.animate(100.0); // the clock's origin does not matter
    let start = text(&c, 120, 36, false);
    c.animate(100.0 + DRAW_S / 2.0);
    assert!(c.animated());
    let mid = text(&c, 120, 36, false);
    c.animate(100.0 + DRAW_S);
    assert!(!c.animated(), "still: no more frames");
    let end = text(&c, 120, 36, false);
    let ink = |s: &str| s.matches('●').count();
    assert!(ink(&start) <= ink(&mid) && ink(&mid) < ink(&end));
    assert!(c.on_key(KeyCode::Char(' '), day(1, 15)));
    assert!(c.animated());
}

/// The old bars hung off these keys; they must all land on this chart.
#[test]
fn every_range_key_stays_on_the_chart() {
    let today = day(1, 15);
    let mut c = drawn(None, today);
    for (key, scope, tab) in [
        ('w', Some(Span::Week), "12 ene – 18 ene"),
        ('m', Some(Span::Month), "enero 2026"),
        ('t', Some(Span::Day), "jue 15 ene"),
        ('a', None, "desde 12 ene 2026"),
    ] {
        assert!(c.on_key(KeyCode::Char(key), today), "{key}");
        assert_eq!(c.scope(), scope);
        assert!(c.animated(), "{key} draws the new range");
        c.animate(1.0);
        c.animate(9.0);
        let t = text(&c, 120, 36, false);
        assert!(t.contains("aegis · gráfica") && t.contains(tab), "{t}");
    }
}

#[test]
fn arrows_walk_ranges_up_to_today_and_the_same_key_comes_back() {
    let today = day(1, 15);
    let mut c = drawn(Some(Span::Week), today);
    assert!(!c.on_key(KeyCode::Right, today), "no future");
    assert!(c.on_key(KeyCode::Left, today));
    assert_eq!(c.anchor(today), day(1, 8));
    assert!(c.on_key(KeyCode::Char('t'), today));
    assert_eq!(c.anchor(today), day(1, 8), "another length, same place");
    assert!(c.on_key(KeyCode::Char('t'), today));
    assert_eq!(c.anchor(today), today);
    let mut all = drawn(None, today);
    assert!(!all.on_key(KeyCode::Left, today));
}

#[test]
fn clicks_pick_a_tab_or_ask_about_an_hour() {
    let today = day(1, 15);
    let mut c = drawn(Some(Span::Day), day(1, 12));
    let t = text(&c, 120, 36, true);
    let find = |row: usize, s: &str| {
        let line = t.lines().nth(row).unwrap();
        line[..line.find(s).unwrap()].chars().count() as u16
    };
    let hour = find(32, "18:00"); // under its tick
    assert!(c.on_click(hour + 2, 20, today));
    let t2 = text(&c, 120, 36, true);
    assert!(t2.contains("lun 12 ene 18:00 0.09 kWh   Costo $90"), "{t2}");
    assert!(c.on_click(find(1, "Mes"), 1, today));
    assert_eq!(c.scope(), Some(Span::Month));
}

#[test]
fn an_empty_range_says_so() {
    let t = text(&drawn(Some(Span::Day), day(1, 14)), 120, 36, false);
    assert!(t.contains("sin datos en este periodo"), "{t}");
    let mut c = Chart::default();
    c.apply(ModuleEvent::HistoryUnavailable);
    c.open(None, day(1, 15));
    assert!(text(&c, 120, 36, false).contains("historial no disponible"));
}

#[test]
fn snapshots() {
    let today = day(1, 15);
    let t = text(&drawn(Some(Span::Day), day(1, 12)), 120, 36, false);
    insta::assert_snapshot!("chart_day_120x36", t);
    let mut money = drawn(Some(Span::Week), today);
    money.money = true;
    insta::assert_snapshot!("chart_week_money_120x36", text(&money, 120, 36, true));
    let t = text(&drawn(Some(Span::Month), today), 100, 30, true);
    insta::assert_snapshot!("chart_month_100x30", t);
    let t = text(&drawn(None, today), MIN_W, MIN_H, false);
    insta::assert_snapshot!("chart_all_min", t);
}
