//! The live oscilloscope's engine: geometry at any size, the data mapping
//! (scale, gaps, newest at the right edge, the oscillation) and the two palettes.

use aegis::scope::grid::Grid;
use aegis::scope::palette::{self, ORIGINAL};
use aegis::scope::signal::{self, Animator, Beam};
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
        beam: Beam::still(
            newest.and_then(|p| p.cpu).unwrap_or(0.0),
            newest.and_then(|p| p.gpu).unwrap_or(0.0),
        ),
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
                let g = view::draw(&r, w, h, 2.0, mode);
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

/// Braille cells in columns `[x0, x1)` and rows `[y0, y1)`.
fn braille_in(g: &Grid, (x0, x1): (usize, usize), (y0, y1): (usize, usize)) -> usize {
    (y0..y1.min(g.h))
        .flat_map(|y| (x0..x1.min(g.w)).map(move |x| (x, y)))
        .filter(|&(x, y)| ('\u{2801}'..='\u{28ff}').contains(&g.get(x as i64, y as i64)))
        .count()
}

/// The column of time `t` in DUAL (the window spans ±4 divisions).
fn dual_x(tb: &Tube, t: i64) -> f64 {
    let (sx, _) = tb.div();
    let (l, r) = (tb.cx - 4.0 * sx, tb.cx + 4.0 * sx);
    l + (t - (NOW - WINDOW_S)) as f64 / WINDOW_S as f64 * (r - l)
}

#[test]
fn a_gap_blanks_the_beam_instead_of_drawing_across_it() {
    // two samples 900 s apart: nothing may be drawn between them (R1)
    let p = |t| Point {
        t,
        cpu: Some(50.0),
        gpu: Some(20.0),
    };
    let r = reading(vec![p(NOW - 1000), p(NOW - 100)]);
    let g = view::draw(&r, 100, 34, 2.0, ScopeMode::Dual);
    let tb = view::tube_for(100, 34, 2.0).expect("tube");
    let (a, b) = (
        dual_x(&tb, NOW - 900) as usize,
        dual_x(&tb, NOW - 200) as usize,
    );
    assert_eq!(braille_in(&g, (a, b), (0, 34)), 0, "blank inside the gap");
    // the beam is there after the newest sample
    let c = dual_x(&tb, NOW - 50) as usize;
    assert!(braille_in(&g, (c, c + 3), (0, 34)) > 0);
}

#[test]
fn dual_channels_swing_with_their_watts_and_end_at_the_right_edge() {
    // the same 140 W peak in both, so the scale is the same; only the
    // newest minutes differ
    let quiet = reading(steady(|i| if i == 0 { 140.0 } else { 30.0 }));
    let busy = reading(steady(|i| if i == 0 || i > 180 { 140.0 } else { 30.0 }));
    let tb = view::tube_for(100, 34, 2.0).expect("tube");
    let (sx, _) = tb.div();
    let edge = (tb.cx + 3.0 * sx) as usize..(tb.cx + 4.0 * sx) as usize;
    let rows_with_beam = |r: &Reading| {
        let g = view::draw(r, 100, 34, 2.0, ScopeMode::Dual);
        (0..tb.cy as usize)
            .filter(|&y| braille_in(&g, (edge.start, edge.end), (y, y + 1)) > 0)
            .count()
    };
    assert!(
        rows_with_beam(&busy) > rows_with_beam(&quiet),
        "140 W swings wider than 30 W"
    );
    let g = view::draw(&quiet, 100, 34, 2.0, ScopeMode::Dual);
    let region = (tb.x0 + tb.w) as usize;
    let (x, _) = find_left_of(&g, "1", region).expect("CH1 tag");
    assert!(
        (x as f64 - (tb.cx + 4.0 * sx)).abs() <= 2.0,
        "CH1 ends at the right edge: {x}"
    );
    assert!(find_left_of(&g, "2", region).is_some(), "CH2 tagged too");
}

#[test]
fn the_beam_moves_from_frame_to_frame() {
    for mode in [ScopeMode::Dual, ScopeMode::Xy] {
        let mut r = reading(steady(|_| 40.0));
        let a = view::draw(&r, 100, 34, 2.0, mode);
        r.beam.t = 0.4;
        let b = view::draw(&r, 100, 34, 2.0, mode);
        assert_ne!(a.ch, b.ch, "{mode:?} oscillates");
    }
}

#[test]
fn xy_is_a_lissajous_sized_by_cpu_across_and_gpu_up() {
    let width = |cpu: f64, gpu: f64| {
        let mut r = reading(steady(|_| 60.0));
        r.beam = Beam::still(cpu, gpu);
        let g = view::draw(&r, 100, 34, 2.0, ScopeMode::Xy);
        let tb = view::tube_for(100, 34, 2.0).expect("tube");
        let cols: Vec<usize> = (0..g.w)
            .filter(|&x| braille_in(&g, (x, x + 1), (0, g.h)) > 0 && x < (tb.x0 + tb.w) as usize)
            .collect();
        let rows: Vec<usize> = (0..g.h)
            .filter(|&y| braille_in(&g, (0, (tb.x0 + tb.w) as usize), (y, y + 1)) > 0)
            .collect();
        (
            cols.last().unwrap() - cols.first().unwrap(),
            rows.last().unwrap() - rows.first().unwrap(),
        )
    };
    let (w_low, h_low) = width(20.0, 20.0);
    let (w_high, h_high) = width(60.0, 20.0);
    assert!(w_high > w_low, "more CPU, wider: {w_low} → {w_high}");
    assert!(h_high.abs_diff(h_low) <= 1, "same GPU, same height");
    let mut r = reading(steady(|_| 40.0));
    r.beam = Beam::still(40.0, 20.0);
    let g = view::draw(&r, 100, 34, 2.0, ScopeMode::Xy);
    assert!(find(&g, "LIVE · X-Y").is_some());
    assert!(find(&g, "RATIO 2:1").is_some(), "the ratio is CPU:GPU");
}

#[test]
fn the_ratio_is_the_cpu_gpu_split_as_a_small_fraction() {
    assert_eq!(signal::ratio_for(30.0, 30.0), (1, 1));
    assert_eq!(signal::ratio_for(40.0, 20.0), (2, 1));
    assert_eq!(signal::ratio_for(41.0, 27.0), (3, 2));
    assert_eq!(signal::ratio_for(10.0, 32.0), (1, 3));
    assert_eq!(signal::ratio_for(0.0, 0.0), (1, 1), "nothing measured");
}

#[test]
fn curve_s_is_reanimates_s_curve() {
    assert_eq!(signal::curve_s(0.0), 0.0);
    assert_eq!(signal::curve_s(0.5), 0.5);
    assert_eq!(signal::curve_s(1.0), 1.0);
    assert_eq!(signal::curve_s(0.25), 0.125, "0.5 · (2s)^2");
    let mut prev = 0.0;
    for i in 1..=100 {
        let v = signal::curve_s(f64::from(i) / 100.0);
        assert!(v >= prev);
        prev = v;
    }
}

#[test]
fn the_animator_eases_and_swaps_ratios_through_a_fade() {
    let mut a = Animator::default();
    let b = a.step(0.0, 30.0, 30.0);
    assert_eq!((b.cpu, b.ratio, b.fade), (30.0, (1, 1), 1.0));
    // a new sample: the beam moves toward it, never past it, never jumps
    let b = a.step(0.05, 60.0, 30.0);
    assert!(b.cpu > 30.0 && b.cpu < 45.0, "eased: {}", b.cpu);
    let mut t = 0.05;
    let mut min_fade: f64 = 1.0;
    while t < 4.0 {
        t += 0.05;
        let b = a.step(t, 60.0, 30.0);
        assert!(b.cpu <= 60.0);
        min_fade = min_fade.min(b.fade);
    }
    let b = a.step(t, 60.0, 30.0);
    assert!((b.cpu - 60.0).abs() < 0.1, "settled: {}", b.cpu);
    assert_eq!(b.ratio, (2, 1));
    assert_eq!(b.fade, 1.0);
    assert!(
        min_fade < 0.1,
        "the swap shrank the figure first: {min_fade}"
    );
}

#[test]
fn no_signal_is_said_on_the_face() {
    let mut r = reading(Vec::new());
    r.status = Status::NoSource("no data source — is power-meter running?".into());
    let g = view::draw(&r, 120, 40, 2.0, ScopeMode::Dual);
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
    // the afterglow is tertiary (another hue than the beam, as in the
    // original) fading toward the face, oldest darkest
    let lum = |c: Color| match c {
        Color::Rgb(r, _, _) => r,
        _ => 0,
    };
    let trail: Vec<u8> = key::TRAIL.iter().map(|k| lum(p[usize::from(*k)])).collect();
    assert!(
        trail[0] < trail[1] && trail[1] < trail[2] && trail[2] < 250,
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

#[test]
fn osc_is_sin_without_calling_sin() {
    let (ph, step) = (0.7, 0.013);
    for (i, v) in signal::Osc::new(ph, step).take(5000).enumerate() {
        let want = (ph + step * i as f64).sin();
        assert!((v - want).abs() < 1e-9, "step {i}: {v} vs {want}");
    }
}

#[test]
fn the_pacer_keeps_the_beam_within_its_cpu_budget() {
    use aegis::app::Pacer;
    use std::time::Duration;
    let ms = Duration::from_millis;
    let fps = |p: &Pacer| (1.0 / p.interval().as_secs_f64()).round() as u32;
    // nothing measured yet, or a cheap small terminal: full rate
    let mut p = Pacer::new(None);
    assert_eq!(fps(&p), Pacer::MAX_FPS);
    for _ in 0..30 {
        p.record(Duration::from_micros(300));
    }
    assert_eq!(fps(&p), Pacer::MAX_FPS);
    // a full-screen frame: the rate drops so cost × rate stays in budget
    for _ in 0..30 {
        p.record(Duration::from_micros(550));
    }
    let f = fps(&p);
    assert!(f < Pacer::MAX_FPS && f >= Pacer::MIN_FPS, "{f}");
    assert!(0.00055 * f64::from(f) <= Pacer::BUDGET * 1.05);
    // never below the floor, however slow
    for _ in 0..30 {
        p.record(ms(20));
    }
    assert_eq!(fps(&p), Pacer::MIN_FPS);
    // $AEGIS_FPS is kept as given
    let mut p = Pacer::new(Some(30));
    p.record(ms(20));
    assert_eq!(fps(&p), 30);
}
