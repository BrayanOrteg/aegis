//! The live oscilloscope: aegis's measurements drawn on the ported tube.
//!
//! Pure: a `Reading` (numbers already computed by the live module) and a size
//! go in, a `Grid` comes out. Nothing here reads a file or a clock, so a
//! snapshot pins the screen.
//!
//! The beam oscillates like the original's (see `signal`): sinusoids whose
//! sizes are the measurements, a phase that keeps turning, and the original's
//! four-pass afterglow. `Reading::beam` carries the frame's clock and eased
//! values, so a frame is still a pure function of its inputs.

use super::grid::{Dots, Grid, Key};
use super::palette::{ACCENT, BODY};
use super::signal::{self, Beam};
use super::tube::{self, Tube, key};

/// The trace's time base: 6 divisions of 3 minutes.
pub const WINDOW_S: i64 = 18 * 60;
/// R1: a step longer than this is a gap, and the beam is blanked across it.
pub const MAX_DT: i64 = 15;
/// Smallest terminal the live screen draws in.
pub const MIN_W: u16 = 40;
pub const MIN_H: u16 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ScopeMode {
    /// Y-T: CH1 = CPU W, CH2 = GPU W against time.
    #[default]
    Dual,
    /// X = CPU W, Y = GPU W: the machine's regime as a figure.
    Xy,
}

impl ScopeMode {
    pub fn toggled(self) -> Self {
        match self {
            ScopeMode::Dual => ScopeMode::Xy,
            ScopeMode::Xy => ScopeMode::Dual,
        }
    }
    fn label(self) -> &'static str {
        match self {
            ScopeMode::Dual => "DUAL",
            ScopeMode::Xy => "X-Y",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    NoSource(String),
    Collecting,
    /// Seconds since the newest sample.
    Live(i64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub t: i64,
    pub cpu: Option<f64>,
    pub gpu: Option<f64>,
}

/// Everything the screen shows, as numbers and text. Built by the live module.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    pub status: Status,
    /// Samples in the window, oldest first.
    pub series: Vec<Point>,
    pub now: i64,
    pub cpu: Option<f64>,
    pub gpu: Option<f64>,
    /// `None` when either component is unknown: a partial sum would be a lie.
    pub total: Option<f64>,
    pub avg: Option<f64>,
    pub peak: Option<f64>,
    pub profile: Option<String>,
    pub today_kwh: Option<f64>,
    pub today_hours: usize,
    /// `$217`, at the reading `p` selects.
    pub money: Option<String>,
    /// `@ $900/kWh marginal`.
    pub rate: Option<String>,
    pub label: Option<String>,
    /// `fixed` / `dynamic`, so `c` shows its effect.
    pub theme: &'static str,
    /// This frame of the beam's motion.
    pub beam: Beam,
}

/// Age bands of the sample (CUJ 1): fresh, ageing, stale.
pub const AGE_WARN_S: i64 = 15;
pub const STALE_S: i64 = 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Tube with the control panel on its right (≥ 90×24).
    Side,
    /// Tube with a 3-line panel under it (≥ 50×22).
    Below,
    /// No tube: the numbers and a Braille trace (≥ 40×10).
    Compact,
    Refuse,
}

pub fn kind(w: u16, h: u16) -> Kind {
    if w >= 90 && h >= 24 {
        Kind::Side
    } else if w >= 50 && h >= 22 {
        Kind::Below
    } else if w >= MIN_W && h >= MIN_H {
        Kind::Compact
    } else {
        Kind::Refuse
    }
}

/// Side panel width, the original's 28.
const PANEL_W: i64 = 28;
/// Below-panel text rows.
const BELOW_ROWS: i64 = 3;

/// The tube for a screen of `w × h`, or `None` in the compact and refused
/// kinds. `aspect` = cell height / cell width.
pub fn tube_for(w: u16, h: u16, aspect: f64) -> Option<Tube> {
    let (w, h) = (i64::from(w), i64::from(h));
    match kind(w as u16, h as u16) {
        Kind::Side => Tube::fit(0, 0, w - PANEL_W - 4, h, aspect),
        Kind::Below => Tube::fit(0, 0, w, h - BELOW_ROWS - 3, aspect),
        Kind::Compact | Kind::Refuse => None,
    }
}

/// The screen at `w × h`.
pub fn draw(r: &Reading, w: u16, h: u16, aspect: f64, mode: ScopeMode) -> Grid {
    let mut g = Grid::new(usize::from(w), usize::from(h));
    match kind(w, h) {
        Kind::Refuse => {}
        Kind::Compact => compact(&mut g, r),
        k => {
            g = backdrop(w, h, aspect, r.theme);
            if let Some(tb) = tube_for(w, h, aspect) {
                beam(&mut g, &tb, r, mode);
            }
            if k == Kind::Side {
                side_panel(
                    &mut g,
                    r,
                    mode,
                    i64::from(w) - PANEL_W - 2,
                    2,
                    i64::from(h) - 4,
                );
            } else {
                below_panel(&mut g, r, mode, i64::from(h) - BELOW_ROWS - 3);
            }
        }
    }
    g
}

/// Cabinet, header, bezel and graticule: everything that only changes with
/// the size or the theme. The beam redraws many times a second over the
/// same backdrop, so it is built once and copied.
fn backdrop(w: u16, h: u16, aspect: f64, theme: &str) -> Grid {
    type Key = (u16, u16, u64, String);
    thread_local! {
        static CACHE: std::cell::RefCell<Option<(Key, Grid)>> = const { std::cell::RefCell::new(None) };
    }
    let k: Key = (w, h, aspect.to_bits(), theme.to_string());
    CACHE.with_borrow_mut(|c| {
        if let Some((ck, g)) = c.as_ref()
            && *ck == k
        {
            return g.clone();
        }
        let mut g = Grid::new(usize::from(w), usize::from(h));
        tube::cabinet(&mut g, BODY);
        g.text(2, 0, &format!(" aegis · energy · {theme} "), key::DISPLAY);
        if let Some(tb) = tube_for(w, h, aspect) {
            tb.bezel(&mut g);
            tb.graticule(&mut g);
        }
        *c = Some((k, g.clone()));
        g
    })
}

/// The smallest 1-2-2.5-5 step whose 6 divisions hold `peak` with headroom.
pub fn per_div(peak: f64) -> f64 {
    signal::ladder(peak * 1.05 / 6.0)
}

/// DUAL: each channel swings at most this many divisions from its baseline.
const DUAL_AMP: f64 = 1.45;
/// X-Y: the figure's half-width and half-height, in divisions.
const XY_AMP: (f64, f64) = (3.6, 2.8);
/// X-Y scales follow the last 30 s, so the figure fills the tube.
const XY_RECENT_S: i64 = 30;

/// DUAL W/div, shared by both channels so their swings compare directly.
pub fn dual_div(r: &Reading) -> f64 {
    let peak = peak_of(&r.series, |p| p.cpu)
        .max(peak_of(&r.series, |p| p.gpu))
        .max(r.beam.cpu)
        .max(r.beam.gpu);
    signal::ladder(peak * 1.05 / DUAL_AMP)
}

/// X-Y W/div, (CPU on X, GPU on Y).
pub fn xy_div(r: &Reading) -> (f64, f64) {
    let c = signal::recent_peak(&r.series, r.now, XY_RECENT_S, |p| p.cpu).max(r.beam.cpu);
    let g = signal::recent_peak(&r.series, r.now, XY_RECENT_S, |p| p.gpu).max(r.beam.gpu);
    (
        signal::fine_ladder(c * 1.05 / XY_AMP.0),
        signal::fine_ladder(g * 1.05 / XY_AMP.1),
    )
}

fn peak_of(series: &[Point], f: impl Fn(&Point) -> Option<f64>) -> f64 {
    series.iter().filter_map(f).fold(0.0, f64::max)
}

/// A segment joins two samples only if both are known and no gap lies
/// between them (R1); otherwise the beam is blanked.
fn segments(series: &[Point], f: impl Fn(&Point) -> Option<f64>) -> Vec<((i64, f64), (i64, f64))> {
    series
        .windows(2)
        .filter_map(|p| {
            let (a, b) = (&p[0], &p[1]);
            let dt = b.t - a.t;
            ((1..=MAX_DT).contains(&dt))
                .then_some(())
                .and_then(|()| Some(((a.t, f(a)?), (b.t, f(b)?))))
        })
        .collect()
}

/// Phosphor decay by age: the last minute is the beam, then three afterglows.
fn level(age_s: i64) -> u8 {
    match age_s {
        ..60 => 4,
        60..240 => 3,
        240..540 => 2,
        _ => 1,
    }
}

/// The original's afterglow: four passes of the beam, 80 ms apart, the
/// oldest dimmest (`phosphor-scope-xy.js`, `trace(t - 0.24, 1)` …).
const PASSES: [(f64, u8); 4] = [(0.24, 1), (0.16, 2), (0.08, 3), (0.0, 4)];

/// A DUAL channel: baseline row, cycles across, phase offset, its watts in
/// a sample, its eased watts now, its tag.
type Chan = (f64, f64, f64, fn(&Point) -> Option<f64>, f64, &'static str);

fn beam(g: &mut Grid, tb: &Tube, r: &Reading, mode: ScopeMode) {
    let (sx, sy) = tb.div();
    let mut dots = Dots::new(g.w, g.h);
    let b = r.beam;
    let live = matches!(r.status, Status::Live(_));
    // Dot coordinates, the original's (cell × 2, cell × 4).
    let dot = |x: f64, y: f64| (x * 2.0, y * 4.0);
    let mut tags: Vec<(i64, i64, &str)> = Vec::new();

    if live {
        match mode {
            ScopeMode::Xy => {
                let (dx, dy) = xy_div(r);
                let ax = b.cpu / dx * sx * b.fade;
                let ay = b.gpu / dy * sy * b.fade;
                let (fa, fb) = (f64::from(b.ratio.0), f64::from(b.ratio.1));
                // About one sample per 3 dots of path: `Dots::line` fills
                // between them, and fewer `sin` calls keep a frame cheap.
                let path = 4.0 * fa.max(fb) * (ax * 2.0 + ay * 4.0);
                let n = (path / 3.0).clamp(64.0, 4000.0) as usize;
                let ds = std::f64::consts::TAU / n as f64;
                // y does not depend on the pass: one table for all four
                let ys: Vec<f64> = signal::Osc::new(0.0, fb * ds).take(n + 1).collect();
                for (lag, l) in PASSES {
                    let ph = (b.t - lag) * 0.9;
                    let mut prev = None;
                    for (sx_, sy_) in signal::Osc::new(ph, fa * ds).zip(&ys) {
                        let p = dot(tb.cx + ax * sx_, tb.cy + ay * sy_);
                        if let Some(q) = prev {
                            dots.line(q, p, l);
                        }
                        prev = Some(p);
                    }
                }
                tags.push((tb.cx.round() as i64, (tb.cy + ay).round() as i64 + 1, ""));
            }
            ScopeMode::Dual => {
                let div = dual_div(r);
                let (left, right) = (tb.cx - 4.0 * sx, tb.cx + 4.0 * sx);
                let cycles = (4.0 * tb.rx / 29.0).round().max(3.0);
                let newest = r.series.last().map(|p| p.t);
                // CH1 sine above center, CH2 cosine below, 2:3 like the original's first ratio.
                let chans: [Chan; 2] = [
                    (tb.cy - 1.5 * sy, cycles, 0.0, |p| p.cpu, b.cpu, "1"),
                    (
                        tb.cy + 1.5 * sy,
                        cycles * 1.5,
                        std::f64::consts::FRAC_PI_2,
                        |p| p.gpu,
                        b.gpu,
                        "2",
                    ),
                ];
                // one sample per dot column, and never coarser than the data's
                // 5 s, so even a few seconds of history draw
                let n = (((right - left) * 2.0) as usize).max((WINDOW_S / 5) as usize);
                for (base, cyc, off, f, now_w, tag) in chans {
                    // the envelope: this channel's watts across the window,
                    // newest at the right edge, eased into the live value
                    let env: Vec<Option<f64>> = (0..=n)
                        .map(|i| {
                            let at =
                                (r.now - WINDOW_S) as f64 + i as f64 / n as f64 * WINDOW_S as f64;
                            match newest {
                                Some(nt) if at >= nt as f64 => Some(now_w),
                                _ => signal::at_time(&r.series, at, f),
                            }
                        })
                        .collect();
                    for (lag, l) in PASSES {
                        let ph = (b.t - lag) * 3.0;
                        let mut prev = None;
                        let osc =
                            signal::Osc::new(off - ph, std::f64::consts::TAU * cyc / n as f64);
                        for (i, (w, sin)) in env.iter().zip(osc).enumerate() {
                            let Some(w) = w else {
                                prev = None; // a gap blanks the beam
                                continue;
                            };
                            let u = i as f64 / n as f64;
                            let amp = (w / div).min(DUAL_AMP + 0.1) * sy;
                            let y = base - amp * sin;
                            let p = dot(left + u * (right - left), y);
                            if let Some(q) = prev {
                                dots.line(q, p, l);
                            }
                            prev = Some(p);
                        }
                    }
                    tags.push((right.round() as i64 + 1, base.round() as i64, tag));
                }
            }
        }
    }
    dots.stamp(
        g,
        [key::TRAIL[0], key::TRAIL[1], key::TRAIL[2], key::BEAM],
        |x, y| tb.on_face(x, y),
    );
    for (x, y, tag) in tags {
        if !tag.is_empty() && tb.on_face(x.max(0) as usize, y.max(0) as usize) {
            g.text(x, y, tag, key::DISPLAY);
        }
    }

    // No beam to show: say why, on the face.
    let msg = match &r.status {
        Status::NoSource(m) => Some(("NO SIGNAL", m.as_str(), key::WARN)),
        Status::Collecting => Some(("NO TRACE YET", "collecting — no samples yet", key::LABEL)),
        Status::Live(_) => None,
    };
    if let Some((title, detail, k)) = msg {
        let row = tb.cy.round() as i64 - 1;
        for (dy, s, k) in [
            (0, title, k),
            (1, detail, key::LABEL),
            (2, "r re-checks", key::CABINET),
        ] {
            let n = s.chars().count() as i64;
            let x0 = (tb.cx - n as f64 / 2.0).round() as i64;
            if (0..n).all(|i| tb.on_face((x0 + i).max(0) as usize, (row + dy) as usize)) {
                g.text(x0, row + dy, s, k);
            }
        }
    }
}

fn watts(w: Option<f64>) -> String {
    w.map_or_else(|| "—".into(), |v| format!("{v:.0} W"))
}

fn age_text(r: &Reading) -> (String, Key, Key) {
    match &r.status {
        Status::NoSource(_) => ("no source".into(), key::CRITICAL, key::CRITICAL),
        Status::Collecting => ("waiting".into(), key::LABEL, key::WARN),
        Status::Live(a) if *a > STALE_S => (format!("{a} s ago — stale"), key::WARN, key::WARN),
        Status::Live(a) if *a > AGE_WARN_S => (format!("{a} s ago"), key::WARN, key::WARN),
        Status::Live(a) => (format!("{a} s ago"), key::LABEL, key::OK),
    }
}

/// Values dim once stale (CUJ 1): the number stays, its authority does not.
fn value_key(r: &Reading) -> Key {
    match r.status {
        Status::Live(a) if a <= STALE_S => key::DISPLAY,
        _ => key::LABEL,
    }
}

fn scale_text(r: &Reading, mode: ScopeMode) -> String {
    match mode {
        ScopeMode::Dual => format!("{} W/div  3 min/div", fmt_num(dual_div(r))),
        ScopeMode::Xy => {
            let (x, y) = xy_div(r);
            format!("X {} · Y {} W/div", fmt_num(x), fmt_num(y))
        }
    }
}

/// X-Y only: the frequency ratio is the CPU:GPU split, so it is a reading.
fn ratio_text(r: &Reading) -> String {
    format!("RATIO {}:{}  CPU:GPU", r.beam.ratio.0, r.beam.ratio.1)
}

fn fmt_num(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{v:.0}")
    } else {
        format!("{v}")
    }
}

fn today_text(r: &Reading) -> String {
    r.today_kwh
        .map_or_else(|| "—".into(), |k| format!("{k:.4} kWh"))
}

/// Words into lines of at most `w` columns. A word longer than `w` is split
/// across lines, never cut: the tariff's label must land whole.
fn wrap(s: &str, w: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in s.split_whitespace() {
        let mut word: Vec<char> = word.chars().collect();
        if let Some(l) = out.last_mut()
            && l.chars().count() + 1 + word.len() <= w
        {
            l.push(' ');
            l.extend(word);
            continue;
        }
        while word.len() > w {
            out.push(word.drain(..w).collect());
        }
        out.push(word.into_iter().collect());
    }
    out
}

type Line = Vec<(String, Key)>;

/// A panel block and how much it matters: blocks are dropped lowest first
/// until the panel fits, then shown in their original order.
struct Block {
    prio: u8,
    lines: Vec<Line>,
}

fn blk(prio: u8, lines: Vec<Line>) -> Block {
    Block { prio, lines }
}

fn l1(s: impl Into<String>, k: Key) -> Line {
    vec![(s.into(), k)]
}

/// Label column, then the value: `CPU      35 W`.
fn kv(label: &str, value: String, vk: Key, col: usize) -> Line {
    vec![(format!("{label:<col$}"), key::CABINET), (value, vk)]
}

fn side_panel(g: &mut Grid, r: &Reading, mode: ScopeMode, px: i64, py: i64, ph: i64) {
    g.fill(px, py, PANEL_W, ph, ' ', None);
    g.heavy_box(px, py, PANEL_W, ph, key::BEZEL_SHADOW);
    g.text(
        px + 2,
        py,
        &format!(" LIVE · {} ", mode.label()),
        key::DISPLAY,
    );
    let inner = (PANEL_W - 4) as usize;
    let vk = value_key(r);
    let (age, age_k, lamp_k) = age_text(r);
    // A tall panel gets double-size digits, if three of them fit its width.
    let total_digits = r.total.map_or_else(|| "—".into(), |v| format!("{v:.0}"));
    let big_k: i64 = if ph >= 54 && total_digits.chars().count() as i64 * 8 <= PANEL_W - 4 {
        2
    } else {
        1
    };

    let mut blocks = vec![
        blk(3, vec![vec![], vec![]]), // knobs, drawn after layout
        blk(4, vec![vec![]; 1 + 5 * big_k as usize]), // big TOTAL, drawn after layout
        blk(10, vec![kv("TOTAL", watts(r.total), ACCENT, 7)]),
        blk(
            10,
            vec![
                kv("CH1 CPU", watts(r.cpu), vk, 9),
                kv("CH2 GPU", watts(r.gpu), vk, 9),
            ],
        ),
        blk(
            8,
            vec![
                kv("AVG", watts(r.avg), vk, 5),
                kv("PEAK", watts(r.peak), vk, 5),
            ],
        ),
        blk(7, {
            let mut v = vec![l1(scale_text(r, mode), key::LABEL)];
            if mode == ScopeMode::Xy {
                v.push(l1(ratio_text(r), key::LABEL));
            }
            v
        }),
        blk(
            5,
            vec![kv(
                "profile",
                r.profile.clone().unwrap_or_else(|| "—".into()),
                key::DISPLAY,
                8,
            )],
        ),
        blk(9, {
            let mut v = vec![kv("TODAY", today_text(r), key::DISPLAY, 6)];
            if let (Some(m), Some(_)) = (&r.money, r.today_kwh) {
                v.push(kv("", format!("≈ {m}"), ACCENT, 6));
            }
            v
        }),
        blk(
            6,
            vec![kv("REC", format!("{} h", r.today_hours), key::LABEL, 6)],
        ),
        blk(6, {
            let mut v: Vec<Line> = r
                .rate
                .iter()
                .map(|s| l1(s.trim_start(), key::LABEL))
                .collect();
            if let Some(lb) = &r.label {
                v.extend(wrap(lb, inner).into_iter().map(|s| l1(s, key::CABINET)));
            }
            v
        }),
        blk(
            10,
            vec![vec![
                ("POWER ".into(), key::CABINET),
                ("●".into(), lamp_k),
                (format!(" {age}"), age_k),
            ]],
        ),
        blk(2, vec![vec![], vec![]]), // mode switches, drawn after layout
        blk(
            1,
            vec![
                l1("x mode  c theme  p price", key::CABINET),
                l1("t w m a history  q quit", key::CABINET),
            ],
        ),
    ];
    // TOTAL appears once: big when there is room, else on one line.
    let rows = (ph - 2) as usize;
    let mut keep: Vec<bool> = vec![true; blocks.len()];
    keep[2] = false; // the one-line TOTAL is the big one's fallback
    let order = {
        let mut o: Vec<usize> = (0..blocks.len()).collect();
        o.sort_by_key(|&i| blocks[i].prio);
        o
    };
    for &i in &order {
        let shown: Vec<&Block> = blocks
            .iter()
            .zip(&keep)
            .filter(|(_, k)| **k)
            .map(|(b, _)| b)
            .collect();
        if shown.iter().map(|b| b.lines.len()).sum::<usize>() <= rows {
            break;
        }
        if i == 1 {
            keep[2] = true; // big TOTAL goes, the line comes back
        }
        keep[i] = false;
    }
    let used: usize = blocks
        .iter()
        .zip(&keep)
        .filter(|(_, k)| **k)
        .map(|(b, _)| b.lines.len())
        .sum();
    let shown = keep.iter().filter(|k| **k).count();
    // Spare rows go between the blocks, up to two each.
    let gap = (rows.saturating_sub(used) / shown.saturating_sub(1).max(1)).min(2);

    let x = px + 2;
    let mut y = py + 1;
    for (i, b) in blocks.iter_mut().enumerate() {
        if !keep[i] {
            continue;
        }
        match i {
            0 => {
                // one notch per division: the knobs turn as the beam eases
                let div = dual_div(r);
                tube::knob(g, x + 2, y, "CPU", (r.beam.cpu / div).round());
                tube::knob(g, x + 15, y, "GPU", (r.beam.gpu / div).round());
            }
            1 => {
                g.text(x, y, "TOTAL", key::CABINET);
                let n = big_text(g, x, y + 1, &total_digits, ACCENT, big_k);
                g.text(x + n, y + 5 * big_k, "W", ACCENT);
            }
            11 => {
                let lit = |m: ScopeMode| {
                    if m == mode {
                        key::DISPLAY
                    } else {
                        key::BEZEL_SHADOW
                    }
                };
                g.text(x + 1, y, "▐████▌", lit(ScopeMode::Xy));
                g.text(x + 8, y, "▐████▌", lit(ScopeMode::Dual));
                g.text(x + 1, y + 1, "  X-Y    DUAL", key::LABEL);
            }
            _ => {
                for (j, line) in b.lines.iter().enumerate() {
                    let mut cx = x;
                    for (s, k) in line {
                        let room = (px + PANEL_W - 2 - cx).max(0) as usize;
                        let s: String = s.chars().take(room).collect();
                        cx += g.text(cx, y + j as i64, &s, *k);
                    }
                }
            }
        }
        y += (b.lines.len() + gap) as i64;
    }
}

fn below_panel(g: &mut Grid, r: &Reading, mode: ScopeMode, py: i64) {
    let w = g.w as i64;
    g.fill(1, py, w - 2, BELOW_ROWS + 2, ' ', None);
    g.heavy_box(1, py, w - 2, BELOW_ROWS + 2, key::BEZEL_SHADOW);
    g.text(3, py, &format!(" LIVE · {} ", mode.label()), key::DISPLAY);
    let vk = value_key(r);
    let (age, age_k, lamp_k) = age_text(r);
    let today = match (&r.money, r.today_kwh) {
        (Some(m), Some(_)) => format!("{} ≈ {m}", today_text(r)),
        _ => today_text(r),
    };
    // Segments in reading order; each line takes what fits, the rest drops.
    let lines: [Vec<Line>; 3] = [
        vec![
            vec![("TOTAL ".into(), key::CABINET), (watts(r.total), ACCENT)],
            vec![("CPU ".into(), key::CABINET), (watts(r.cpu), vk)],
            vec![("GPU ".into(), key::CABINET), (watts(r.gpu), vk)],
            vec![("●".into(), lamp_k), (format!(" {age}"), age_k)],
        ],
        vec![
            vec![("AVG ".into(), key::CABINET), (watts(r.avg), vk)],
            vec![("PEAK ".into(), key::CABINET), (watts(r.peak), vk)],
            l1(scale_text(r, mode), key::LABEL),
            l1(r.profile.clone().unwrap_or_default(), key::LABEL),
        ],
        vec![
            vec![("today ".into(), key::CABINET), (today, key::DISPLAY)],
            l1(r.rate.clone().unwrap_or_default().trim_start(), key::LABEL),
            l1(format!("rec {} h", r.today_hours), key::LABEL),
        ],
    ];
    let max = w - 6;
    for (j, segs) in lines.iter().enumerate() {
        let mut x = 3;
        for seg in segs {
            let n: i64 = seg.iter().map(|(s, _)| s.chars().count() as i64).sum();
            if n == 0 || (x > 3 && x - 3 + 3 + n > max) || n > max {
                continue;
            }
            if x > 3 {
                x += g.text(x, py + 1 + j as i64, " · ", key::BEZEL_SHADOW);
            }
            for (s, k) in seg {
                x += g.text(x, py + 1 + j as i64, s, *k);
            }
        }
    }
}

/// Under 50×22 or 90×24: no tube, the numbers and a two-row Braille trace of
/// the total.
fn compact(g: &mut Grid, r: &Reading) {
    let (w, h) = (g.w as i64, g.h as i64);
    g.fill(0, 0, w, h, ' ', Some(key::FACE));
    g.heavy_box(0, 0, w, h, key::BEZEL_SHADOW);
    g.text(2, 0, &format!(" aegis · {} ", r.theme), key::DISPLAY);
    let vk = value_key(r);
    let (age, age_k, lamp_k) = age_text(r);
    let mut y = 1;
    let put = |g: &mut Grid, y: &mut i64, line: Line| {
        if *y < h - 1 {
            let mut x = 2;
            for (s, k) in line {
                let s: String = s.chars().take((w - 2 - x).max(0) as usize).collect();
                x += g.text(x, *y, &s, k);
            }
            *y += 1;
        }
    };
    match &r.status {
        Status::NoSource(m) => {
            put(g, &mut y, l1(m.clone(), key::WARN));
            put(g, &mut y, l1("r re-checks", key::LABEL));
            return;
        }
        Status::Collecting => {
            put(g, &mut y, l1("collecting — no samples yet", key::LABEL));
            put(g, &mut y, l1("r re-checks", key::LABEL));
            return;
        }
        Status::Live(_) => {}
    }
    put(
        g,
        &mut y,
        vec![
            ("TOTAL ".into(), key::CABINET),
            (watts(r.total), ACCENT),
            ("  ●".into(), lamp_k),
            (format!(" {age}"), age_k),
        ],
    );
    put(
        g,
        &mut y,
        vec![
            ("CPU ".into(), key::CABINET),
            (watts(r.cpu), vk),
            ("   GPU ".into(), key::CABINET),
            (watts(r.gpu), vk),
        ],
    );

    // Total watts over the window, 8 dot rows tall, scaled to its own peak
    // (no graticule here, so no divisions to round to).
    let full = (peak_of(&r.series, |p| Some(p.cpu? + p.gpu?)) * 1.05).max(1.0);
    let (x0, x1) = (2.0, (w - 3) as f64);
    let (yb, yt) = (f64::from(y as u16) + 1.9, f64::from(y as u16));
    let mut dots = Dots::new(g.w, g.h);
    for ((ta, wa), (tb, wb)) in segments(&r.series, |p| Some(p.cpu? + p.gpu?)) {
        let xf = |t: i64| x0 + (t - (r.now - WINDOW_S)) as f64 / WINDOW_S as f64 * (x1 - x0);
        let yf = |v: f64| yb - (v / full).clamp(0.0, 1.0) * (yb - yt);
        let (a, b) = ((xf(ta), yf(wa)), (xf(tb), yf(wb)));
        dots.line(
            (a.0 * 2.0, a.1 * 4.0),
            (b.0 * 2.0, b.1 * 4.0),
            level(r.now - tb),
        );
    }
    let (top, bottom) = (y, y + 1);
    dots.stamp(
        g,
        [key::TRAIL[0], key::TRAIL[1], key::TRAIL[2], key::BEAM],
        |cx, cy| (top..=bottom).contains(&(cy as i64)) && (cx as i64) > 0 && (cx as i64) < w - 1,
    );
    y += 2;
    put(
        g,
        &mut y,
        vec![
            ("avg ".into(), key::CABINET),
            (watts(r.avg), vk),
            (" · peak ".into(), key::CABINET),
            (watts(r.peak), vk),
        ],
    );
    put(
        g,
        &mut y,
        vec![
            ("today ".into(), key::CABINET),
            (today_text(r), key::DISPLAY),
        ],
    );
    if let (Some(m), Some(_)) = (&r.money, r.today_kwh) {
        put(
            g,
            &mut y,
            vec![
                ("≈ ".into(), key::CABINET),
                (m.clone(), ACCENT),
                (
                    format!(" {}", r.rate.clone().unwrap_or_default().trim_start()),
                    key::LABEL,
                ),
            ],
        );
    }
}

/// kit.js `bigText`: digits in a 3×5 block font. Returns the columns used.
/// `k` scales every pixel to `k × k` cells.
fn big_text(g: &mut Grid, x: i64, y: i64, s: &str, co: Key, k: i64) -> i64 {
    const F3: [(char, &str); 13] = [
        ('0', "███│█ █│█ █│█ █│███"),
        ('1', " █ │██ │ █ │ █ │███"),
        ('2', "███│  █│███│█  │███"),
        ('3', "███│  █│███│  █│███"),
        ('4', "█ █│█ █│███│  █│  █"),
        ('5', "███│█  │███│  █│███"),
        ('6', "███│█  │███│█ █│███"),
        ('7', "███│  █│  █│  █│  █"),
        ('8', "███│█ █│███│█ █│███"),
        ('9', "███│█ █│███│  █│███"),
        ('—', "   │   │███│   │   "),
        ('-', "   │   │███│   │   "),
        (' ', "   │   │   │   │   "),
    ];
    let mut cx = x;
    for c in s.chars() {
        let glyph = F3
            .iter()
            .find(|(k, _)| *k == c)
            .map_or(F3[12].1, |(_, gl)| *gl);
        for (r, row) in glyph.split('│').enumerate() {
            for (i, ch) in row.chars().enumerate() {
                if ch != ' ' {
                    g.fill(cx + i as i64 * k, y + r as i64 * k, k, k, '█', Some(co));
                }
            }
        }
        cx += 4 * k;
    }
    cx - x
}
