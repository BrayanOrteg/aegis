//! The calendar screen: bounds, the hourly fold, the selection's summary,
//! keys, clicks and the month grid's text. `TestBackend` with an explicit
//! `now` and the fixed palette, so nothing touches a terminal, the wall clock
//! or a real data file. The fixture is 2026-01-15 09:00 UTC (Thu, 10:00 local
//! in Madrid).

use aegis::app::{FrameCtx, ModuleEvent};
use aegis::data::bucket::Bucket;
use aegis::modules::energy::calendar::{Calendar, Go, MIN_H, MIN_W, Span, days, summarize};
use aegis::screen::Range;
use aegis::tariff::{Price, Tariff};
use aegis::theme::palette::FIXED;
use aegis::theme::{Role, Theme};
use chrono::{DateTime, Datelike, NaiveDate, TimeZone, Utc};
use chrono_tz::Europe::Madrid;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;

const TZ: chrono_tz::Tz = Madrid;

fn date(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

/// Thu 2026-01-15 09:00 UTC = 10:00 local in Madrid.
fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 1, 15, 9, 0, 0).unwrap()
}

fn today() -> NaiveDate {
    date(2026, 1, 15)
}

/// A full local hour at `cpu_w` + `gpu_w`, keyed by its UTC start.
fn bucket(local_date: NaiveDate, local_hour: u32, cpu_w: f64, gpu_w: f64) -> Bucket {
    let start = TZ
        .with_ymd_and_hms(
            local_date.year(),
            local_date.month(),
            local_date.day(),
            local_hour,
            0,
            0,
        )
        .earliest()
        .unwrap();
    Bucket {
        hour_utc: start.timestamp(),
        cpu_uj: (cpu_w * 3600.0 * 1e6) as u64,
        gpu_uj: (gpu_w * 3600.0 * 1e6) as u64,
        cpu_covered_s: 3600,
        gpu_covered_s: 3600,
        dropped_gaps: 0,
    }
}

fn fixtures() -> Vec<Bucket> {
    let mut v = Vec::new();
    for h in 18..=22 {
        v.push(bucket(date(2026, 1, 12), h, 60.0, 30.0));
    }
    for h in 20..=21 {
        v.push(bucket(date(2026, 1, 13), h, 100.0, 100.0));
    }
    // Jan 14 has no data at all: a gap, not a zero.
    for h in 0..=9 {
        v.push(bucket(today(), h, 30.0, 10.0));
    }
    v.push(bucket(date(2025, 12, 31), 12, 50.0, 0.0));
    v
}

fn calendar(span: Span) -> Calendar {
    let mut c = Calendar::default();
    assert!(c.apply(ModuleEvent::Buckets(fixtures())));
    c.open(span, today());
    c
}

fn theme() -> Theme {
    // No dms file: the fixed palette, so colors are stable.
    Theme::load("/nonexistent/aegis-test/dms-colors.json")
}

fn ctx<'a>(theme: &'a Theme, tariff: &'a Tariff) -> FrameCtx<'a> {
    FrameCtx {
        theme,
        tariff,
        now: now(),
        tz: TZ,
        price: Price::default(),
    }
}

fn draw_at(cal: &Calendar, w: u16, h: u16, tariff: &Tariff) -> Buffer {
    let theme = theme();
    let c = ctx(&theme, tariff);
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| cal.render(f, f.area(), &c)).unwrap();
    term.backend().buffer().clone()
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

/// First cell of `needle` from `from_row` down, row by row.
fn find_text(buf: &Buffer, needle: &str, from_row: u16) -> Option<(u16, u16)> {
    for y in from_row..buf.area.height {
        let line: String = (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect();
        if let Some(b) = line.find(needle) {
            return Some((line[..b].chars().count() as u16, y));
        }
    }
    None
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

#[test]
fn span_bounds_cover_the_selection() {
    let thu = date(2026, 1, 15);
    assert_eq!(
        Span::Week.bounds(thu),
        (date(2026, 1, 12), date(2026, 1, 18))
    );
    assert_eq!(
        Span::Month.bounds(thu),
        (date(2026, 1, 1), date(2026, 1, 31))
    );
    assert_eq!(
        Span::Month.bounds(date(2028, 2, 10)),
        (date(2028, 2, 1), date(2028, 2, 29))
    );
    assert_eq!(Span::Day.bounds(thu), (thu, thu));
    assert_eq!(Span::from_range(Range::Week), Some(Span::Week));
    assert_eq!(Span::from_range(Range::All), None);
}

#[test]
fn days_fold_local_hours_and_skip_empty_days() {
    let map = days(&fixtures(), now(), TZ);
    let mon = &map[&date(2026, 1, 12)];
    // 5 h x (60 + 30) W = 450 Wh = 0.45 kWh
    assert!((mon.kwh() - 0.45).abs() < 1e-9, "{}", mon.kwh());
    let (hour, _) = mon.peak.unwrap();
    assert!((18..=22).contains(&hour), "peak hour {hour}");
    assert!(!map.contains_key(&date(2026, 1, 14)));
    let t = &map[&today()];
    // 10:00 local: 10 h since local midnight.
    assert_eq!(t.expected_s, 36000);
    assert_eq!(t.covered_s, 10 * 3600);
}

#[test]
fn summarize_week_low_high_and_per_day() {
    let map = days(&fixtures(), now(), TZ);
    let s = summarize(&map, Span::Week.bounds(today()), now(), TZ);
    assert_eq!(s.with_data, 3);

    let (low_day, low_kwh) = s.low.unwrap();
    assert_eq!(low_day, date(2026, 1, 13));
    assert!((low_kwh - 0.4).abs() < 1e-9, "{low_kwh}");
    assert_ne!(low_day, today(), "today is not over: never the lightest");

    let (high_day, high_kwh) = s.high.unwrap();
    assert_eq!(high_day, date(2026, 1, 12));
    assert!((high_kwh - 0.45).abs() < 1e-9, "{high_kwh}");

    assert_eq!(s.per_day.len(), 7);
    for &(d, v) in &s.per_day[4..] {
        assert!(d > today() && v.is_none(), "{d} is a future day");
    }

    let per_day = s.per_day_kwh().unwrap();
    assert!((per_day - (0.45 + 0.4) / 2.0).abs() < 1e-9, "{per_day}");
}

#[test]
fn day_keys_walk_days_weeks_months() {
    let mut c = calendar(Span::Day);
    let t = today();
    assert_eq!(c.on_key(KeyCode::Left, t), Go::Redraw);
    assert_eq!(c.anchor(t), date(2026, 1, 14));
    assert_eq!(c.on_key(KeyCode::Right, t), Go::Redraw);
    assert_eq!(c.anchor(t), t);
    assert_eq!(c.on_key(KeyCode::Right, t), Go::None);
    assert_eq!(c.anchor(t), t, "there is no future to select");
    assert_eq!(c.on_key(KeyCode::Up, t), Go::Redraw);
    assert_eq!(c.anchor(t), date(2026, 1, 8), "up jumps a week");
    assert_eq!(c.on_key(KeyCode::Char(']'), t), Go::Redraw);
    assert_eq!(c.anchor(t), t, "a future month clamps to today");
    assert_eq!(c.on_key(KeyCode::Char('['), t), Go::Redraw);
    assert_eq!(c.anchor(t), date(2025, 12, 15));
}

#[test]
fn span_keys_keep_or_reset_the_anchor() {
    let mut c = calendar(Span::Day);
    let t = today();
    assert_eq!(c.on_key(KeyCode::Left, t), Go::Redraw);
    assert_eq!(c.on_key(KeyCode::Char('w'), t), Go::Redraw);
    assert_eq!(c.span(), Span::Week);
    assert_eq!(
        c.anchor(t),
        date(2026, 1, 14),
        "the span key keeps the anchor"
    );
    assert_eq!(c.on_key(KeyCode::Char('w'), t), Go::Redraw);
    assert_eq!(
        c.anchor(t),
        t,
        "the span's own key again goes back to today"
    );
    assert_eq!(c.on_key(KeyCode::Char('m'), t), Go::Redraw);
    assert_eq!(c.span(), Span::Month);
    assert_eq!(c.on_key(KeyCode::Left, t), Go::Redraw);
    assert_eq!(c.anchor(t), date(2025, 12, 15), "in Month, left is a month");
    assert_eq!(c.on_key(KeyCode::Enter, t), Go::Chart);
    assert_eq!(c.on_key(KeyCode::Char('x'), t), Go::Redraw);
    assert_eq!(c.on_key(KeyCode::Char('z'), t), Go::None);
}

#[test]
fn clicks_select_days_and_double_click_opens_chart() {
    let mut c = calendar(Span::Day);
    let t = today();
    let buf = draw_at(&c, 120, 36, &Tariff::default());
    let (x, y) = find_text(&buf, " 13 ", 4).expect("day 13 is in the grid");
    assert_eq!(c.on_click(x + 1, y, false, t), Go::Redraw);
    assert_eq!(c.anchor(t), date(2026, 1, 13));
    assert_eq!(c.on_click(x + 1, y, true, t), Go::Chart);

    let buf = draw_at(&c, 120, 36, &Tariff::default());
    let (fx, fy) = find_text(&buf, " 20 ", 4).expect("day 20 is in the grid");
    assert_eq!(c.on_click(fx + 1, fy, false, t), Go::None);
    assert_eq!(
        c.anchor(t),
        date(2026, 1, 13),
        "future days are not selectable"
    );
    assert_eq!(c.on_click(0, 0, false, t), Go::None);
    assert_eq!(
        c.anchor(t),
        date(2026, 1, 13),
        "a click outside keeps the anchor"
    );
}

#[test]
fn calendar_day_120x36() {
    let mut c = calendar(Span::Day);
    let t = today();
    c.on_key(KeyCode::Left, t);
    c.on_key(KeyCode::Left, t);
    assert_eq!(c.anchor(t), date(2026, 1, 13));
    let text = to_text(&draw_at(&c, 120, 36, &Tariff::default()));
    insta::assert_snapshot!("calendar_day_120x36", text);
}

#[test]
fn calendar_week_money_120x36() {
    let mut c = calendar(Span::Week);
    assert_eq!(c.on_key(KeyCode::Char('x'), today()), Go::Redraw);
    let text = to_text(&draw_at(&c, 120, 36, &tariff_at(900.0)));
    insta::assert_snapshot!("calendar_week_money_120x36", text);
}

#[test]
fn calendar_month_120x36() {
    let c = calendar(Span::Month);
    let text = to_text(&draw_at(&c, 120, 36, &Tariff::default()));
    insta::assert_snapshot!("calendar_month_120x36", text);
}

#[test]
fn calendar_narrow_70x24() {
    let c = calendar(Span::Day);
    let text = to_text(&draw_at(&c, 70, 24, &Tariff::default()));
    insta::assert_snapshot!("calendar_narrow_70x24", text);
}

#[test]
fn calendar_min_60x20() {
    let c = calendar(Span::Week);
    let text = to_text(&draw_at(&c, MIN_W, MIN_H, &Tariff::default()));
    insta::assert_snapshot!("calendar_min_60x20", text);
}

#[test]
fn today_cell_is_warn_coloured() {
    let c = calendar(Span::Day);
    let buf = draw_at(&c, 120, 36, &Tariff::default());
    let (x, y) = find_text(&buf, "15", 4).expect("today is in the grid");
    assert_eq!(
        buf[(x, y)].fg,
        FIXED.get(Role::Warn),
        "today is drawn in Warn"
    );
}

/// The cat moves only where it is drawn; without room the screen stays still
/// (and costs nothing).
#[test]
fn the_cat_animates_only_where_it_fits() {
    let mut c = calendar(Span::Day);
    assert!(!c.animated(), "nothing drawn yet");
    let first = draw_at(&c, 120, 36, &Tariff::default());
    assert!(c.animated());
    c.animate(2.1);
    assert_ne!(first, draw_at(&c, 120, 36, &Tariff::default()));
    let narrow = draw_at(&c, 70, 24, &Tariff::default());
    assert!(!c.animated());
    c.animate(4.0);
    assert_eq!(narrow, draw_at(&c, 70, 24, &Tariff::default()));
}

/// The day totals are cached between frames: new data must still show.
#[test]
fn new_buckets_replace_the_cached_days() {
    let mut c = calendar(Span::Day);
    let before = to_text(&draw_at(&c, 120, 36, &Tariff::default()));
    c.apply(ModuleEvent::Buckets(vec![bucket(today(), 1, 500.0, 500.0)]));
    let after = to_text(&draw_at(&c, 120, 36, &Tariff::default()));
    assert!(!before.contains("1.00 kWh") && after.contains("1.00 kWh"));
}

/// The side panel grows with the window: at no width may a line lose its end.
/// It is drawn wide too, where all fits, to know what each may say.
#[test]
fn the_side_panel_cuts_nothing_at_any_width() {
    const LONG: [&str; 4] = ["Proyección", "Menor", "Mayor", "Hora pico"];
    for span in [Span::Week, Span::Month] {
        let value = |w: u16, label: &str| {
            let text = to_text(&draw_at(&calendar(span), w, 36, &tariff_at(500.0)));
            let line = text.lines().find(|l| l.contains(label))?.to_string();
            let value = line.split(label).nth(1)?.trim_end_matches('│');
            Some(value.trim().to_string())
        };
        for label in LONG {
            let Some(full) = value(130, label) else {
                assert_eq!((label, span), ("Proyección", Span::Week));
                continue;
            };
            let words: Vec<&str> = full.split(' ').collect();
            for w in 84..130 {
                let text = value(w, label).unwrap();
                // whole words of the full line, and its unit with the figure
                assert!(text.split(' ').all(|t| words.contains(&t)), "{w}: {text}");
                let ends = ["kWh", "20:00"].iter().any(|e| text.ends_with(e));
                assert!(ends || text.contains('$'), "{w}: {text}");
            }
        }
    }
}
