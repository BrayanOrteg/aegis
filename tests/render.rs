//! Phase 3 acceptance: CUJ 1 and CUJ 4 at the promised sizes, pinned as
//! snapshots. `TestBackend` + explicit `now`, so nothing touches a terminal,
//! the wall clock or a real CSV.

use aegis::app::ModuleEvent;
use aegis::data::csv::Sample;
use aegis::modules::energy::live::{self, Band, Live};
use aegis::theme::Theme;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::style::Color;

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

fn draw(live: &Live, w: u16, h: u16, now: i64) -> (String, Buffer) {
    let theme = Theme::load("/nonexistent/aegis-test/dms-colors.json");
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| live.render(f, f.area(), &theme, now))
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

/// The text after `label` on its own row, so assertions do not pin padding.
fn value_of(text: &str, label: &str) -> String {
    text.lines()
        .find_map(|l| l.strip_prefix(&format!("  {label} ")))
        .map(|v| v.trim().to_string())
        .unwrap_or_else(|| panic!("no {label} row in:\n{text}"))
}

const T0: i64 = 1_800_000_000;

fn healthy() -> Live {
    live_with(vec![
        sample(T0 - 5, Some(120.0), Some(52.0), "balanced"),
        sample(T0, Some(132.0), Some(55.0), "balanced"),
    ])
}

#[test]
fn cuj1_live_100x30() {
    let (text, buf) = draw(&healthy(), 100, 30, T0 + 3);
    insta::assert_snapshot!("cuj1_live_100x30", text);
    assert!(text.contains("187 W"), "total = cpu + gpu");
    assert!(text.contains("3 s ago"));
    assert_eq!(
        find_cell(&buf, "187 W").map(|(x, y)| buf[(x, y)].fg),
        Some(Color::Rgb(0xc0, 0x30, 0xff))
    );
    // labels are `dim`, and the screen background is a *background*: both
    // were invisible on a real terminal when `bg` was used as the foreground.
    let (lx, ly) = find_cell(&buf, "TOTAL").expect("label drawn");
    assert_eq!(buf[(lx, ly)].fg, Color::Rgb(0x7a, 0x6e, 0x9e));
    assert_eq!(buf[(lx, ly)].bg, Color::Rgb(0x0b, 0x04, 0x10));
}

#[test]
fn cuj1_live_80x24() {
    let (text, _) = draw(&healthy(), 80, 24, T0 + 3);
    insta::assert_snapshot!("cuj1_live_80x24", text);
    assert!(
        !text.contains("kWh = watts"),
        "the bridge line needs the full band"
    );
}

#[test]
fn degrade_70x20() {
    let (text, _) = draw(&healthy(), 70, 20, T0 + 3);
    insta::assert_snapshot!("degrade_70x20", text);
}

#[test]
fn compact_60x16_still_shows_every_value() {
    let (text, _) = draw(&healthy(), 60, 16, T0 + 3);
    insta::assert_snapshot!("compact_60x16", text);
    for must in ["187 W", "132 W", "55 W", "3 s ago"] {
        assert!(text.contains(must), "60x16 lost {must:?}:\n{text}");
    }
    // the profile chip is the first thing dropped, and it is dropped on purpose
    assert!(!text.contains("balanced"));
}

#[test]
fn refuse_under_60x16() {
    for (w, h) in [(50, 12), (59, 15), (120, 15)] {
        assert_eq!(live::band(w, h), Band::Refuse, "{w}x{h}");
    }
    assert_eq!(live::band(60, 16), Band::Compact);
    assert_eq!(live::band(70, 20), Band::Standard);
    assert_eq!(live::band(80, 24), Band::Standard);
    assert_eq!(live::band(100, 30), Band::Full);

    let (text, _) = draw(&healthy(), 50, 12, T0 + 3);
    insta::assert_snapshot!("refuse_50x12", text);
    assert!(text.contains("at least 60×16 (now 50×12)"), "{text}");
    assert!(!text.contains("187 W"), "no half-drawn panel when refusing");
}

#[test]
fn cuj1_stale_at_45s_is_dim_and_says_so() {
    let (text, buf) = draw(&healthy(), 100, 30, T0 + 45);
    insta::assert_snapshot!("cuj1_stale_45s", text);
    assert!(text.contains("45 s ago — stale"));
    let (x, y) = find_cell(&buf, "132 W").expect("cpu value drawn");
    assert_eq!(
        buf[(x, y)].fg,
        Color::Rgb(0x7a, 0x6e, 0x9e),
        "stale numbers go dim"
    );
}

#[test]
fn cuj1_age_accent_between_15_and_30s() {
    let (_, buf) = draw(&healthy(), 100, 30, T0 + 16);
    let (x, y) = find_cell(&buf, "16 s ago").expect("age drawn");
    assert_eq!(buf[(x, y)].fg, Color::Rgb(0xc0, 0x30, 0xff));
}

#[test]
fn cuj1_unknown_gpu_renders_dash_and_no_fake_total() {
    let live = live_with(vec![sample(T0, Some(132.0), None, "balanced")]);
    let (text, _) = draw(&live, 100, 30, T0 + 2);
    insta::assert_snapshot!("cuj1_unknown_gpu", text);
    assert_eq!(value_of(&text, "GPU"), "—");
    assert_eq!(
        value_of(&text, "TOTAL"),
        "—",
        "a partial sum is not a total"
    );
    assert_eq!(
        value_of(&text, "CPU"),
        "132 W",
        "the known component still shows"
    );
}

#[test]
fn cuj1_zero_watts_is_a_real_measurement() {
    let live = live_with(vec![sample(T0, Some(0.0), Some(0.0), "")]);
    let (text, _) = draw(&live, 100, 30, T0 + 1);
    assert_eq!(value_of(&text, "TOTAL"), "0 W", "0.0 is a real measurement");
    assert_eq!(
        value_of(&text, "profile"),
        "—",
        "empty profile column is unknown"
    );
}

#[test]
fn cuj4_no_source_and_collecting() {
    let (text, _) = draw(&live_failed(live::NO_SOURCE), 100, 30, T0);
    insta::assert_snapshot!("cuj4_no_source", text);
    assert!(text.contains("no data source — is power-meter running?"));
    assert!(text.contains("r re-checks"));

    let (text, _) = draw(&live_with(Vec::new()), 100, 30, T0);
    insta::assert_snapshot!("cuj4_collecting", text);
    assert!(text.contains("collecting — no samples yet"));
    assert!(text.contains("r re-checks"));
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
