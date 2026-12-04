//! Phase 4 acceptance: CUJ 2 (today by hour), CUJ 3 (week/month/all), CUJ 6
//! (history survives the raw data), plus the R5 ladder and the DST day shapes.
//! Nothing here touches a real file, clock or terminal.

use aegis::app::{FrameCtx, ModuleEvent};
use aegis::data::bucket::{self, Bucket};
use aegis::modules::energy::history::{History, pct_text};
use aegis::screen::Range;
use aegis::tariff::{Price, Tariff};
use aegis::theme::Theme;
use chrono::{DateTime, Datelike, NaiveDate, TimeZone, Utc};
use chrono_tz::Europe::Madrid;
use chrono_tz::Tz;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 30, 12, 0, 0).unwrap()
}

fn bucket_at(hour_utc: i64, cpu_w: f64, secs: u32) -> Bucket {
    Bucket {
        hour_utc,
        cpu_uj: (cpu_w * secs as f64 * 1e6) as u64,
        gpu_uj: 0,
        cpu_covered_s: secs,
        gpu_covered_s: secs,
        dropped_gaps: 0,
    }
}

fn local_midnight(date: NaiveDate, tz: Tz) -> i64 {
    tz.with_ymd_and_hms(date.year(), date.month(), date.day(), 0, 0, 0)
        .earliest()
        .unwrap()
        .timestamp()
}

/// A local day with one 100 W bucket per hour, minus the listed local hours.
fn day_with_holes(date: NaiveDate, tz: Tz, holes: &[u32]) -> Vec<Bucket> {
    let start = local_midnight(date, tz);
    (0..24)
        .filter(|h| !holes.contains(h))
        .map(|h| bucket_at(start + h as i64 * 3600, 100.0, 3600))
        .collect()
}

fn history(range: Range, buckets: Vec<Bucket>) -> History {
    let mut h = History::default();
    h.set_range(range);
    h.apply(ModuleEvent::Buckets(buckets));
    h
}

fn draw(h: &mut History, w: u16, hgt: u16, phase: u64) -> (String, Buffer) {
    draw_at(h, w, hgt, phase, &Tariff::default())
}

fn draw_at(h: &mut History, w: u16, hgt: u16, phase: u64, tariff: &Tariff) -> (String, Buffer) {
    let theme = Theme::load("/nonexistent/aegis-test/dms-colors.json");
    let ctx = FrameCtx {
        theme: &theme,
        tariff,
        now: now(),
        tz: Madrid,
        phase,
        price: Price::default(),
    };
    let mut term = Terminal::new(TestBackend::new(w, hgt)).unwrap();
    term.draw(|f| {
        let area = f.area();
        h.render(f, area, &ctx)
    })
    .unwrap();
    let buf = term.backend().buffer().clone();
    (to_text(&buf), buf)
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

#[test]
fn cuj2_today_by_hour_with_a_three_hour_gap_shows_87_5_percent() {
    let day = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
    let mut h = history(Range::Today, day_with_holes(day, Madrid, &[12, 13, 14]));
    let (text, _) = draw(&mut h, 100, 30, 0);
    insta::assert_snapshot!("cuj2_today_87_5", text);
    assert!(text.contains("Today — 24 hours, 2026-11-30"), "{text}");
    assert!(
        text.contains("coverage 87.5 %"),
        "the 3 h hole must be visible:\n{text}"
    );
    assert!(text.contains("total 2.1000 kWh"), "{text}");
}

#[test]
fn cuj2_selected_gap_says_no_data_and_is_not_a_zero_bar() {
    let day = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
    let mut h = history(Range::Today, day_with_holes(day, Madrid, &[20, 21, 22, 23]));
    // first draw caches the slot count; then walk left from the newest slot
    let _ = draw(&mut h, 100, 30, 0);
    for _ in 0..2 {
        h.on_key(ratatui::crossterm::event::KeyCode::Left);
    }
    let (text, _) = draw(&mut h, 100, 30, 0);
    insta::assert_snapshot!("cuj2_gap_selected", text);
    assert!(text.contains("no data"), "{text}");
    assert!(
        !text.contains("0.0000 kWh"),
        "a gap is not zero energy:\n{text}"
    );
}

#[test]
fn cuj2_tide_and_glitch_change_only_with_the_phase() {
    let day = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
    let mut h = history(Range::Today, day_with_holes(day, Madrid, &[5]));
    let (a, _) = draw(&mut h, 100, 30, 0);
    let (b, _) = draw(&mut h, 100, 30, 2);
    assert_ne!(a, b, "the crest/glitch pattern must move with the phase");
    // only glyphs move: totals, coverage and selection never do
    let keep = |t: &str| -> String {
        t.lines()
            .filter(|l| l.contains("total") || l.contains('▶') || l.starts_with(" 00:00"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert_eq!(keep(&a), keep(&b));
}

#[test]
fn cuj3_week_has_seven_day_slots_with_gaps() {
    let mut buckets = Vec::new();
    for back in [0i64, 1, 3, 6] {
        let date = NaiveDate::from_ymd_opt(2026, 11, 30)
            .unwrap()
            .checked_sub_days(chrono::Days::new(back as u64))
            .unwrap();
        buckets.extend(day_with_holes(date, Madrid, &[]));
    }
    let mut h = history(Range::Week, buckets);
    let (text, _) = draw(&mut h, 100, 30, 0);
    insta::assert_snapshot!("cuj3_week", text);
    assert!(text.contains("Week — 7 days"), "{text}");
    assert!(text.contains("2026-11-24 → 2026-11-30"), "{text}");
}

#[test]
fn cuj3_month_is_daily_bars() {
    let day = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
    let mut buckets = Vec::new();
    for d in 1..=30 {
        let date = NaiveDate::from_ymd_opt(2026, 11, d).unwrap();
        buckets.extend(day_with_holes(date, Madrid, &[]));
    }
    let _ = day;
    let mut h = history(Range::Month, buckets);
    let (text, _) = draw(&mut h, 100, 30, 0);
    insta::assert_snapshot!("cuj3_month", text);
    assert!(text.contains("Month — 30 days"), "{text}");
}

#[test]
fn cuj3_all_switches_to_months_past_48_days() {
    let mut buckets = Vec::new();
    for back in 0..60u64 {
        let date = NaiveDate::from_ymd_opt(2026, 11, 30)
            .unwrap()
            .checked_sub_days(chrono::Days::new(back))
            .unwrap();
        buckets.extend(day_with_holes(date, Madrid, &[]));
    }
    let mut h = history(Range::All, buckets);
    let (text, _) = draw(&mut h, 100, 30, 0);
    insta::assert_snapshot!("cuj3_all_monthly", text);
    assert!(text.contains("All — months since 2026-10"), "{text}");
}

#[test]
fn cuj6_pruned_raw_does_not_change_history() {
    // ten days of buckets, as if the raw rows were already deleted
    let mut buckets = Vec::new();
    for back in 0..10u64 {
        let date = NaiveDate::from_ymd_opt(2026, 11, 30)
            .unwrap()
            .checked_sub_days(chrono::Days::new(back))
            .unwrap();
        buckets.extend(day_with_holes(date, Madrid, &[]));
    }
    let same = buckets.clone();
    let mut h = history(Range::All, buckets);
    let (before, _) = draw(&mut h, 100, 30, 0);
    // the fold re-delivers the same buckets (a no-op ingest)
    h.apply(ModuleEvent::Buckets(same));
    let (after, _) = draw(&mut h, 100, 30, 0);
    assert_eq!(before, after);
    assert!(before.contains("total 24.0000 kWh"), "{before}");
}

#[test]
fn history_unavailable_is_a_state_not_a_panic() {
    let mut h = History::default();
    h.set_range(Range::All);
    h.apply(ModuleEvent::HistoryUnavailable);
    let (text, _) = draw(&mut h, 100, 30, 0);
    insta::assert_snapshot!("history_unavailable", text);
    assert!(text.contains("history unavailable — rebuilding"), "{text}");
}

#[test]
fn r5_ladder_thresholds() {
    let days = |n: usize| -> Vec<bucket::Slot> {
        (0..n)
            .map(|i| bucket::Slot {
                label: format!("2026-{:02}-{:02}", 1 + i / 28, 1 + i % 28),
                expected_s: 86_400,
                gap: false,
                ..Default::default()
            })
            .collect()
    };
    assert_eq!(bucket::resample(days(48)).len(), 48, "48 days stay daily");
    let months = bucket::resample(days(49));
    assert!(
        months.len() < 49 && months.len() >= 2,
        "49 days become months"
    );
    assert!(months[0].label.len() == 7, "monthly labels are YYYY-MM");
}

#[test]
fn hour_slots_follow_the_dst_day_length() {
    let spring = NaiveDate::from_ymd_opt(2026, 3, 29).unwrap();
    let autumn = NaiveDate::from_ymd_opt(2026, 10, 25).unwrap();
    let s = bucket::hour_slots(&[], spring, Madrid);
    let a = bucket::hour_slots(&[], autumn, Madrid);
    assert_eq!(s.len(), 23);
    assert_eq!(s.iter().map(|x| x.expected_s).sum::<u32>(), 82_800);
    assert_eq!(a.len(), 25);
    assert_eq!(a.iter().map(|x| x.expected_s).sum::<u32>(), 90_000);
    // every empty slot is a gap, never a zero bar
    assert!(s.iter().all(|x| x.gap));
}

#[test]
fn hour_slots_charge_a_bucket_to_the_hour_it_starts_in() {
    let day = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
    let start = local_midnight(day, Madrid);
    let b = vec![bucket_at(start + 5 * 3600, 100.0, 3600)];
    let slots = bucket::hour_slots(&b, day, Madrid);
    assert_eq!(slots.len(), 24);
    let hit: Vec<&bucket::Slot> = slots.iter().filter(|s| !s.gap).collect();
    assert_eq!(hit.len(), 1);
    assert_eq!(hit[0].label, "05:00");
    assert!((hit[0].kwh() - 0.1).abs() < 1e-9);
    assert!((hit[0].cpu_pct() - 100.0).abs() < 1e-9);
}

#[test]
fn day_slots_cover_the_span_and_keep_true_expected_seconds() {
    let to = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
    let from = NaiveDate::from_ymd_opt(2026, 10, 25).unwrap(); // the 25 h day
    let slots = bucket::day_slots(&[], from, to, Madrid);
    assert_eq!(slots.len(), 37);
    let autumn = slots.iter().find(|s| s.label == "2026-10-25").unwrap();
    assert_eq!(autumn.expected_s, 90_000);
    assert!(autumn.gap);
}

#[test]
fn pct_text_keeps_one_decimal_only_when_it_matters() {
    assert_eq!(pct_text(87.5), "87.5 %");
    assert_eq!(pct_text(100.0), "100 %");
    assert_eq!(pct_text(0.0), "0 %");
}

#[test]
fn a_click_selects_the_bar_under_the_pointer() {
    let day = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
    let mut h = history(Range::Today, day_with_holes(day, Madrid, &[5]));
    let _ = draw(&mut h, 100, 30, 0); // caches n and the chart rect

    // 24 bars over 100 columns: cell_w = 4, used = 96, x0 = 2.
    let (text, _) = {
        h.on_mouse(2 + 4 * 3 + 1, 10); // inside bar 3
        draw(&mut h, 100, 30, 0)
    };
    assert!(
        text.contains("▶ 03:00"),
        "a click on the 4th column must select 03:00:\n{text}"
    );

    // outside the bars (left gutter) and outside the chart (the header) are no-ops
    assert_eq!(
        h.on_mouse(0, 10),
        aegis::app::Action::None,
        "the gutter is not a bar"
    );
    assert_eq!(
        h.on_mouse(2, 0),
        aegis::app::Action::None,
        "the header is not a bar"
    );
    // and the selection did not move
    let (text, _) = draw(&mut h, 100, 30, 0);
    assert!(text.contains("▶ 03:00"), "{text}");
}

#[test]
fn an_empty_history_says_no_data_instead_of_a_zero_total() {
    let mut h = History::default();
    let (text, _) = draw(&mut h, 100, 30, 0);
    insta::assert_snapshot!("history_empty", text);
    assert!(text.contains("no data yet"), "{text}");
    assert!(
        !text.contains("total 0.0000"),
        "zero known energy is not zero energy:\n{text}"
    );
}

#[test]
fn a_day_whose_midnight_is_skipped_by_dst_is_still_23_hours() {
    // America/Santiago jumps 00:00 -> 01:00 on 2026-09-06.
    let tz = chrono_tz::America::Santiago;
    let day = NaiveDate::from_ymd_opt(2026, 9, 6).unwrap();
    let slots = bucket::hour_slots(&[], day, tz);
    assert!(slots.len() == 23, "got {} slots", slots.len());
    assert_eq!(slots.iter().map(|s| s.expected_s).sum::<u32>(), 82_800);
    assert_eq!(slots[0].label, "01:00", "the first existing local hour");
}

#[test]
fn an_eleven_hour_downtime_hole_shows_coverage_and_not_zeros() {
    // the shape of the real CSV: 11 h with the machine off, plus a reboot at
    // 01:46 that leaves that hour covered only to the minute it came up.
    let day = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
    let start = local_midnight(day, Madrid);
    let mut buckets = day_with_holes(day, Madrid, &(6..17).collect::<Vec<u32>>());
    buckets.retain(|b| b.hour_utc != start + 3600);
    buckets.push(bucket_at(start + 3600, 100.0, 2760));

    let mut h = history(Range::Today, buckets);
    let (text, _) = draw(&mut h, 100, 30, 0);
    insta::assert_snapshot!("cuj2_downtime_11h", text);

    let want = (12 * 3600 + 2760) as f64 * 100.0 / 86_400.0;
    assert!(
        text.contains(&format!("coverage {}", pct_text(want))),
        "{text}"
    );
    assert!(
        !text.contains("0.0000 kWh"),
        "a hole is not zero energy:\n{text}"
    );

    // the short hour, clicked (100 cols / 24 bars: cell_w 4, x0 2, so 7 is bar 1)
    h.on_mouse(7, 10);
    let (text, _) = draw(&mut h, 100, 30, 0);
    assert!(text.contains("▶ 01:00"), "{text}");
    assert!(
        text.contains("cpu 76.7 %"),
        "the reboot hour is not fully covered:\n{text}"
    );
}

/// Sample utility A, subsistencia: the number is a contract, so a test owns
/// its own copy instead of trusting a machine's config file.
fn calif_tariff() -> Tariff {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tariff");
    std::fs::write(&path, "cop_per_kwh = 535.71\nlabel = Sample utility A\n").unwrap();
    Tariff::load(&path)
}

#[test]
fn money_appears_in_the_summary_and_the_selected_bar() {
    let day = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
    let mut h = history(Range::Today, day_with_holes(day, Madrid, &[12, 13, 14]));
    let (text, _) = draw_at(&mut h, 100, 30, 0, &calif_tariff());
    insta::assert_snapshot!("cuj2_today_cop", text);
    // 21 h x 0.1 kWh = 2.1 kWh -> $1.125 at the only rate this file has
    assert!(text.contains("total 2.1000 kWh ≈ $1.125"), "{text}");
    // ... and with one rate the marginal reading falls back to it, so the
    // amount holds and only the word says which question is answered
    assert!(
        text.contains("@ $536 marginal"),
        "the rate is auditable: {text}"
    );
    assert!(
        text.contains("0.1000 kWh ≈ $54"),
        "the selected bar: {text}"
    );

    // and without a tariff the money sections do not exist at all
    let (plain, _) = draw_at(&mut h, 100, 30, 0, &Tariff::default());
    assert!(!plain.contains("≈"), "{plain}");
    assert!(!plain.contains("/kWh"), "{plain}");
}

#[test]
fn the_gradient_is_texture_and_not_data() {
    let day = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
    let mut h = history(Range::Today, day_with_holes(day, Madrid, &[12, 13, 14]));
    let (_, full) = draw(&mut h, 100, 30, 0);
    let (_, other) = draw(&mut h, 100, 30, 3);

    // 24 bars over 100 columns: cell_w 4, x0 2, so columns 2..5 are hour 0,
    // the tallest bar in the fixture. The chart occupies rows 2..26.
    let filled = |buf: &Buffer, x: u16| -> usize {
        (2u16..27).filter(|&y| buf[(x, y)].symbol() != " ").count()
    };
    for x in 2..6u16 {
        assert_eq!(
            filled(&full, x),
            filled(&other, x),
            "the phase may change the crest glyph, never the measured level"
        );
    }

    let column: Vec<&str> = (2u16..27).map(|y| full[(2, y)].symbol()).collect();
    let densities = ["█", "▓", "▒", "░"]
        .iter()
        .filter(|g| column.contains(g))
        .count();
    assert!(
        densities >= 3,
        "the fill must be graded, not flat: {column:?}"
    );
    // and the deep end is the dense one
    assert_eq!(column[1], "░", "just under the crest is the thin end");
    assert_eq!(column[24], "█", "the seabed is the dense end");
}

#[test]
fn the_summary_drops_the_rate_whole_rather_than_clipping_it() {
    let day = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
    let mut h = history(Range::Today, day_with_holes(day, Madrid, &[12, 13, 14]));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tariff");
    std::fs::write(
        &path,
        "cop_per_kwh = 535.71\ncop_per_kwh_above = 960.38\nlabel_above = plena\n",
    )
    .unwrap();
    let tariff = Tariff::load(&path);

    // 100 columns is where the marginal reading used to run off the edge
    let (text, _) = draw_at(&mut h, 100, 30, 0, &tariff);
    assert!(
        text.contains("total 2.1000 kWh ≈ $2.017"),
        "the money stays: {text}"
    );
    for w in [99u16, 100, 101, 102] {
        let (t, _) = draw_at(&mut h, w, 30, 0, &tariff);
        let line = t.lines().find(|l| l.starts_with(" Today")).unwrap();
        assert!(line.chars().count() <= w as usize, "{w}: {line}");
        if let Some(i) = line.find("@ $") {
            let rate = &line[i..];
            assert!(
                rate.ends_with("media") || rate.ends_with("marginal"),
                "the rate must appear whole or not at all at {w}: {rate:?}"
            );
        }
    }

    // a wide screen gets the rate (the default reading is the marginal one)
    let (wide, _) = draw_at(&mut h, 120, 30, 0, &tariff);
    assert!(wide.contains("@ $960 marginal"), "{wide}");
}
