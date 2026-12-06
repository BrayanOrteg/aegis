//! The live oscilloscope's engine: geometry at any size, the data mapping
//! (scale, gaps, newest at the right edge, sweep) and the two palettes.

use aegis::scope::grid::Grid;
use aegis::scope::palette::{self, ORIGINAL};
use aegis::scope::tube::{Tube, key};
use aegis::scope::view::{self, Kind, Point, Reading, ScopeMode, Status, WINDOW_S};
use aegis::theme::{Role, Roles};
use ratatui::style::Color;

const NOW: i64 = 1_800_000_000;

fn reading(series: Vec<Point>) -> Reading {
    let newest = series.last().copied();
    Reading {
        status: Status::Live(newest.map_or(0, |p| NOW - p.t)),
        now: NOW,
        cpu: newest.and_then(|p| p.cpu),
        gpu: newest.and_then(|p| p.gpu),
        total: newest.and_then(|p| Some(p.cpu? + p.gpu?)),
        avg: None,
        peak: None,
        profile: Some("balanced".into()),
        today_kwh: Some(0.45),
        today_hours: 3,
        money: Some("$241".into()),
        rate: Some("@ $536/kWh media".into()),
        label: Some("Sample utility A, subsistencia (nov-2026)".into()),
        theme: "fixed",
        series,
    }
}

/// A 5 s series over the whole window, `f(i)` watts of CPU, 20 W of GPU.
fn steady(f: impl Fn(i64) -> f64) -> Vec<Point> {
    (0..WINDOW_S / 5)
        .map(|i| Point {
            t: NOW - WINDOW_S + 5 + 5 * i,
            cpu: Some(f(i)),
            gpu: Some(20.0),
        })
        .collect()
}

fn braille_cells(g: &Grid) -> usize {
    g.ch.iter()
        .filter(|c| ('\u{2801}'..='\u{28ff}').contains(*c))
        .count()
}

fn find(g: &Grid, s: &str) -> Option<(usize, usize)> {
    find_left_of(g, s, g.w)
}

/// First `s` whose first cell lies left of column `max_x` (the tube region,
/// so a digit in the panel is not mistaken for a channel tag).
fn find_left_of(g: &Grid, s: &str, max_x: usize) -> Option<(usize, usize)> {
    let rows: Vec<String> = g.text_rows().lines().map(String::from).collect();
    rows.iter().enumerate().find_map(|(y, row)| {
        let chars: Vec<char> = row.chars().collect();
        let n = s.chars().count();
        (0..max_x.min(chars.len()).saturating_sub(n - 1))
            .find(|&x| chars[x..x + n].iter().copied().eq(s.chars()))
            .map(|x| (x, y))
    })
}

#[test]
fn the_tube_stays_round_and_inside_its_region_at_any_size_and_cell_aspect() {
    for aspect in [1.6, 2.0, 2.4] {
        for (w, h) in [
            (90, 24),
            (100, 34),
            (140, 50),
            (240, 70),
            (50, 22),
            (80, 40),
        ] {
            let tb = view::tube_for(w, h, aspect).unwrap_or_else(|| panic!("{w}x{h}"));
            assert!(
                (tb.rx - tb.ry * aspect).abs() < 1e-9,
                "round at {w}x{h}@{aspect}"
            );
            // the bezel's outer edge (1.14 radii) stays in the region
            assert!(tb.cx - 1.14 * tb.rx >= f64::from(tb.x0 as i32) - 0.5);
            assert!(tb.cx + 1.14 * tb.rx <= (tb.x0 + tb.w) as f64 + 0.5);
            assert!(tb.cy + 1.14 * tb.ry <= (tb.y0 + tb.h) as f64 + 0.5);
        }
    }
}

#[test]
fn the_original_geometry_is_what_fit_gives_for_its_region() {
    assert_eq!(Tube::fit(0, 0, 68, 34, 2.0), Some(Tube::ORIGINAL));
}

#[test]
fn layouts_by_size() {
    assert_eq!(view::kind(100, 30), Kind::Side);
    assert_eq!(view::kind(89, 40), Kind::Below);
    assert_eq!(view::kind(60, 20), Kind::Compact);
    assert_eq!(view::kind(39, 10), Kind::Refuse);
    assert!(view::tube_for(60, 20, 2.0).is_none(), "compact has no tube");
}

#[test]
fn every_size_draws_a_full_grid_without_panicking() {
    let r = reading(steady(|i| 30.0 + (i % 40) as f64));
    for w in (40..=200).step_by(7) {
        for h in (10..=60).step_by(5) {
            for mode in [ScopeMode::Dual, ScopeMode::Xy] {
                let g = view::draw(&r, w, h, 2.0, mode, 0.5);
                assert_eq!((g.w, g.h), (usize::from(w), usize::from(h)));
                assert!(
                    g.text_rows()
                        .lines()
                        .all(|l| l.chars().count() == usize::from(w))
                );
            }
        }
    }
}

#[test]
fn volts_per_div_is_the_smallest_step_that_holds_the_peak() {
    assert_eq!(view::per_div(0.0), 1.0);
    assert_eq!(view::per_div(10.0), 2.0);
    assert_eq!(view::per_div(57.0), 10.0);
    assert_eq!(view::per_div(140.0), 25.0);
    assert_eq!(view::per_div(150.0), 50.0, "5 % headroom over 6 divisions");
    assert_eq!(view::per_div(900.0), 200.0);
}

#[test]
fn a_gap_blanks_the_beam_instead_of_drawing_a_line_across_it() {
    // two samples 60 s apart: no segment may join them (R1)
    let r = reading(vec![
        Point {
            t: NOW - 65,
            cpu: Some(50.0),
            gpu: Some(20.0),
        },
        Point {
            t: NOW - 5,
            cpu: Some(50.0),
            gpu: Some(20.0),
        },
    ]);
    assert_eq!(
        braille_cells(&view::draw(&r, 100, 34, 2.0, ScopeMode::Dual, 1.0)),
        0
    );
    // the same two samples 5 s apart are a segment
    let r = reading(vec![
        Point {
            t: NOW - 10,
            cpu: Some(50.0),
            gpu: Some(20.0),
        },
        Point {
            t: NOW - 5,
            cpu: Some(50.0),
            gpu: Some(20.0),
        },
    ]);
    assert!(braille_cells(&view::draw(&r, 100, 34, 2.0, ScopeMode::Dual, 1.0)) > 0);
}

#[test]
fn the_newest_sample_is_at_the_right_edge_and_higher_watts_draw_higher() {
    let low = view::draw(
        &reading(steady(|_| 30.0)),
        100,
        34,
        2.0,
        ScopeMode::Dual,
        1.0,
    );
    let high = view::draw(
        &reading(steady(|i| if i > 200 { 140.0 } else { 30.0 })),
        100,
        34,
        2.0,
        ScopeMode::Dual,
        1.0,
    );
    let tb = view::tube_for(100, 34, 2.0).expect("tube");
    let (sx, _) = tb.div();
    let region = (tb.x0 + tb.w) as usize;
    let (x_low, y_low) = find_left_of(&low, "1", region).expect("CH1 tag");
    let (_, y_high) = find_left_of(&high, "1", region).expect("CH1 tag");
    assert!(
        (x_low as f64 - (tb.cx + 3.0 * sx)).abs() <= 2.0,
        "head at the right edge: {x_low}"
    );
    assert!(y_high < y_low, "140 W above 30 W");
    assert!(find_left_of(&low, "2", region).is_some(), "CH2 tagged too");
}

#[test]
fn the_sweep_draws_the_newest_segment_in() {
    // a jump on the last sample: at sweep 0 the rise is not drawn yet
    let r = reading(steady(|i| if i == WINDOW_S / 5 - 1 { 140.0 } else { 30.0 }));
    let start = braille_cells(&view::draw(&r, 100, 34, 2.0, ScopeMode::Dual, 0.0));
    let end = braille_cells(&view::draw(&r, 100, 34, 2.0, ScopeMode::Dual, 1.0));
    assert!(start < end, "{start} < {end}");
}

#[test]
fn xy_mode_says_so_and_marks_the_present() {
    let g = view::draw(
        &reading(steady(|i| 30.0 + (i % 20) as f64)),
        100,
        34,
        2.0,
        ScopeMode::Xy,
        1.0,
    );
    assert!(find(&g, "LIVE · X-Y").is_some());
    assert!(find(&g, "●").is_some());
}

#[test]
fn no_signal_is_said_on_the_face() {
    let mut r = reading(Vec::new());
    r.status = Status::NoSource("no data source — is power-meter running?".into());
    let g = view::draw(&r, 120, 40, 2.0, ScopeMode::Dual, 1.0);
    assert!(find(&g, "NO SIGNAL").is_some());
    assert!(find(&g, "no data source — is power-meter running?").is_some());
}

#[test]
fn the_fixed_palette_is_the_originals() {
    // meta.palette of phosphor-scope-xy, in order
    let hex = [
        0x3a3a10, 0x7a7a20, 0xc8c84a, 0xbfe8ff, 0xffffff, 0x1a3a2a, 0x2e5a44, 0x5a5a50, 0x8a8678,
        0xc8c2b0, 0x2a2a28, 0x3c3c38, 0x121410, 0xff5a3a, 0x5a1a10, 0xe6e0cc,
    ];
    for (i, h) in hex.iter().enumerate() {
        let c = Color::Rgb((h >> 16) as u8, (h >> 8) as u8, *h as u8);
        assert_eq!(ORIGINAL[i], c, "key {i}");
    }
}

#[test]
fn the_dynamic_palette_maps_by_role() {
    let rgb = |v: u8| Color::Rgb(v, v, v);
    let mut roles = Roles::new([rgb(0); 8]);
    roles.set(Role::Bg, rgb(10));
    roles.set(Role::Fg, rgb(240));
    roles.set(Role::Accent, rgb(200));
    roles.set(Role::Dim, rgb(120));
    roles.set(Role::ChartFill, rgb(90));
    roles.set(Role::Warn, Color::Rgb(250, 180, 30));
    let p = palette::from_roles(roles);
    assert_eq!(p[usize::from(key::BEAM)], rgb(200), "beam = accent");
    assert_eq!(p[usize::from(key::FACE)], rgb(10), "face = background");
    assert_eq!(p[usize::from(key::DISPLAY)], rgb(240), "text = fg");
    assert_eq!(
        p[usize::from(key::BEZEL_SHADOW)],
        rgb(90),
        "frame = chart_fill"
    );
    assert_eq!(p[usize::from(key::WARN)], Color::Rgb(250, 180, 30));
    // the afterglow fades from the beam toward the face, oldest darkest
    let lum = |c: Color| match c {
        Color::Rgb(r, _, _) => r,
        _ => 0,
    };
    let trail: Vec<u8> = key::TRAIL.iter().map(|k| lum(p[usize::from(*k)])).collect();
    assert!(
        trail[0] < trail[1] && trail[1] < trail[2] && trail[2] < 200,
        "{trail:?}"
    );
}

#[test]
fn x_toggles_dual_and_xy_on_the_live_screen() {
    use aegis::modules::energy::live::Live;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let mut live = Live::default();
    assert_eq!(live.mode, ScopeMode::Dual, "DUAL is the default");
    live.on_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    assert_eq!(live.mode, ScopeMode::Xy);
    live.on_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    assert_eq!(live.mode, ScopeMode::Dual);
}

#[test]
fn a_dms_theme_still_opens_in_the_original_colors() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dms-colors.json");
    std::fs::write(
        &path,
        r##"{"mode":"dark","colors":{"dark":{"background":"#101010","primary":"#ff00ff"}}}"##,
    )
    .unwrap();
    let mut theme = aegis::theme::Theme::load(&path);
    theme.start_fixed();
    assert_eq!(palette::for_theme(&theme), ORIGINAL);
    theme.toggle();
    assert_eq!(
        palette::for_theme(&theme)[usize::from(key::BEAM)],
        Color::Rgb(0xff, 0, 0xff),
        "c brings the theme in"
    );
}
