//! Sensors: the CPU and the GPU side by side, each value with its meter and its
//! last ten minutes, and a bar per thread. Where both do not fit, one at a time (`←` `→`).
//!
//! The readings come from the hardware thread (`hw`) and the watts from the
//! sampler, through `Live`: no screen shows a different figure for the same
//! power. Nothing here moves by itself.

use crate::app::FrameCtx;
use crate::data::csv;
use crate::hw::{self, Hardware, Sample, Series};
use crate::modules::energy::live::{self, Live, STALE_S};
use crate::theme::{Role, Roles};
use crate::ui::halftone;
use crate::ui::kit::{Canvas, Line, fit};
use crate::ui::meter::{self, Level};
use crate::ui::panel;
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use std::cell::Cell;

/// Smallest area drawn (the tab bar takes one more row).
pub const MIN_W: u16 = 60;
pub const MIN_H: u16 = 20;
/// From this width the CPU and the GPU fit together.
pub const BOTH: u16 = 92;
/// Seconds of every curve: what `hw::History` keeps.
pub const SPAN: f64 = hw::KEPT as f64 * hw::EVERY;
/// Two power samples further apart than this are a gap, as in Energy (R1).
const WATTS_GAP: f64 = 15.0;
/// Width of one thread's cell: `12 100 4.65` and two spaces.
const THREAD_W: i32 = 13;
/// The same with the shortest bar between its number and its load.
const THREAD_BAR_W: i32 = 18;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Part {
    #[default]
    Cpu,
    Gpu,
}

impl Part {
    fn name(self) -> &'static str {
        match self {
            Part::Cpu => "CPU",
            Part::Gpu => "GPU",
        }
    }

    fn other(self) -> Part {
        match self {
            Part::Cpu => Part::Gpu,
            Part::Gpu => Part::Cpu,
        }
    }
}

#[derive(Debug, Default)]
pub struct Sensors {
    /// The one on screen when both do not fit.
    pub part: Part,
    /// Where the last frame drew the way to the other part, if it did.
    other: Cell<Option<Rect>>,
}

impl Sensors {
    /// Whether the key was used: the arrows, when there is another part to
    /// go to.
    pub fn on_key(&mut self, code: KeyCode) -> bool {
        let to = match code {
            KeyCode::Left => Part::Cpu,
            KeyCode::Right => Part::Gpu,
            _ => return false,
        };
        if self.other.get().is_none() {
            return false;
        }
        self.part = to;
        true
    }

    /// Whether the click changed the part on screen.
    pub fn on_click(&mut self, col: u16, row: u16) -> bool {
        let hit = self
            .other
            .get()
            .is_some_and(|r| r.contains(Position::new(col, row)));
        if hit {
            self.part = self.part.other();
        }
        hit
    }

    /// The always-on-top window: load, clock and temperature of both parts,
    /// and the two memories. 30 columns, with the widest values.
    pub fn render_mini(&self, f: &mut Frame, area: Rect, ctx: &FrameCtx, hw: &Hardware) {
        let roles = ctx.theme.roles();
        let stale = hw.stale(ctx.now.timestamp()).is_some();
        let mut c = Canvas::new(f.buffer_mut(), area);
        let empty = Sample::default();
        let s = hw.last.as_ref().unwrap_or(&empty);
        // `text` ends at column `end`
        let mut put = |end: i32, y: i32, text: &str, role: Role| {
            let role = if stale || text == DASH {
                Role::Dim
            } else {
                role
            };
            let st = Style::default()
                .fg(roles.get(role))
                .add_modifier(Modifier::BOLD);
            c.text(end - text.chars().count() as i32, y, text, st);
        };
        let parts = [
            (s.cpu.load, s.cpu_mhz(), s.cpu.temp),
            (s.gpu.load, s.gpu.core_mhz, s.gpu.edge),
        ];
        for (y, (load, mhz, temp)) in (0..).zip(parts) {
            put(10, y, &show(load, "%"), Role::Ok);
            put(21, y, &ghz(mhz), Role::Accent);
            let role = temp.map_or(Role::Dim, |t| heat(t, false));
            put(30, y, &show(temp, "°C"), role);
        }
        let memories = [
            (s.ram.used, s.ram.total),
            (s.gpu.vram_used, s.gpu.vram_total),
        ];
        for (y, (used, total)) in (2..).zip(memories) {
            put(10, y, &show(percent(used, total), "%"), Role::Highlight);
            put(30, y, &of_total(used, total), Role::Highlight);
        }
        let dim = Style::default().fg(roles.get(Role::Dim));
        for (y, label) in (0..).zip(["CPU", "GPU", "RAM", "VRAM"]) {
            c.text(0, y, label, dim);
        }
    }

    pub fn render(&self, f: &mut Frame, area: Rect, ctx: &FrameCtx, hw: &Hardware, live: &Live) {
        let now = ctx.now.timestamp();
        let mut p = Painter {
            c: Canvas::new(f.buffer_mut(), area),
            roles: ctx.theme.roles(),
            hw,
            live,
            now,
            stale: hw.stale(now),
        };
        let (w, h) = (i32::from(area.width), i32::from(area.height));
        let both = area.width >= BOTH;
        p.frame(w, h, &live::clock(ctx), both);
        self.other.set(None);
        if both {
            let left = (w - 2) / 2;
            p.part(Part::Cpu, (1, 1, left, h - 2), "");
            p.part(Part::Gpu, (1 + left, 1, w - 2 - left, h - 2), "");
            return;
        }
        // The other part's name, at the end of the title.
        let text = match self.part {
            Part::Cpu => " GPU › ",
            Part::Gpu => " ‹ CPU ",
        };
        p.part(self.part, (1, 1, w - 2, h - 2), text);
        let n = text.chars().count() as i32;
        let x = w - 3 - n;
        self.other
            .set(Some(Rect::new(area.x + x as u16, area.y + 2, n as u16, 1)));
    }
}

/// Calm, warm or near its limit. A CPU and a GPU's edge slow down between 90
/// and 100 °C; the hottest spot and the memory bear about 10 °C more.
pub fn heat(temp: f64, inner: bool) -> Role {
    let t = if inner { temp - 10.0 } else { temp };
    if t >= 90.0 {
        Role::Critical
    } else if t >= 80.0 {
        Role::Warn
    } else {
        Role::Info
    }
}

/// A value with its curve: a line of text and the columns under it.
struct Metric {
    label: &'static str,
    value: String,
    /// A second value beside it: the clock, beside the load.
    beside: Option<String>,
    /// At the right end of the line.
    note: String,
    role: Role,
    /// Height (0–1) and colour of each column, oldest first; `None` where
    /// nothing was measured.
    curve: Vec<Option<(f64, Role)>>,
    /// On the curve's scale, now and at the highest of these minutes.
    level: Level,
}

/// A value without a curve.
struct Fact {
    label: &'static str,
    value: String,
    role: Role,
}

struct Painter<'a> {
    c: Canvas<'a>,
    roles: Roles,
    hw: &'a Hardware,
    live: &'a Live,
    now: i64,
    /// Seconds since the hardware last answered, when that is too long ago.
    stale: Option<i64>,
}

pub(super) const DASH: &str = "—";

pub(super) fn show(v: Option<f64>, unit: &str) -> String {
    v.map_or(DASH.into(), |v| format!("{v:.0} {unit}"))
}

fn ghz(mhz: Option<f64>) -> String {
    mhz.map_or(DASH.into(), |m| format!("{:.2} GHz", m / 1000.0))
}

pub(super) fn percent(used: Option<u64>, total: Option<u64>) -> Option<f64> {
    let total = total.filter(|&t| t > 0)?;
    Some(100.0 * used? as f64 / total as f64)
}

pub(super) fn gib(b: u64) -> String {
    format!("{:.1}", b as f64 / f64::from(1 << 30))
}

/// `6.8 / 31.2 GiB`; a missing part reads `—`.
pub(super) fn of_total(used: Option<u64>, total: Option<u64>) -> String {
    let part = |v: Option<u64>| v.map_or(DASH.into(), gib);
    match (used, total) {
        (None, None) => DASH.into(),
        _ => format!("{} / {} GiB", part(used), part(total)),
    }
}

/// Columns of height 0–1 of `h` cells, from `(x, y)` at the bottom left.
pub(super) fn draw_curve(
    c: &mut Canvas,
    roles: Roles,
    curve: &[Option<(f64, Role)>],
    (x, y): (i32, i32),
    h: i32,
) {
    for (k, col) in curve.iter().enumerate() {
        let Some((level, role)) = *col else { continue };
        let st = Style::default().fg(roles.get(role));
        // a measured zero is still a dot; a gap is blank
        let height = (level.clamp(0.0, 1.0) * f64::from(h)).max(0.3);
        for (i, ch) in halftone::column_lit(height).enumerate() {
            c.set(x + k as i32, y - i as i32, ch, st);
        }
    }
}

impl Painter<'_> {
    fn st(&self, r: Role) -> Style {
        Style::default().fg(self.roles.get(r))
    }

    fn text(&mut self, x: i32, y: i32, s: &str, r: Role) {
        let st = self.st(r);
        self.c.text(x, y, s, st);
    }

    fn text_b(&mut self, x: i32, y: i32, s: &str, r: Role) {
        let st = self.st(r).add_modifier(Modifier::BOLD);
        self.c.text(x, y, s, st);
    }

    /// Outer box, title, clock, and the keys along the bottom edge.
    fn frame(&mut self, w: i32, h: i32, clock: &str, both: bool) {
        let border = self.st(Role::Border);
        self.c.boxed(0, 0, w, h, Line::Round, border);
        self.text_b(2, 0, " aegis ", Role::Accent);
        let right = format!(" {clock} ");
        let rx = w - 2 - right.chars().count() as i32;
        self.text(rx, 0, &right, Role::Dim);
        let keys = if both {
            " r leer ahora · c tema · esc inicio · q salir "
        } else {
            " ←→ CPU o GPU · r leer · c tema · esc inicio · q salir "
        };
        self.text(2, h - 1, keys, Role::Dim);
    }

    /// One part's section: its values with their curves, then its facts.
    /// `other`, the way to the other part, ends its title.
    fn part(&mut self, part: Part, (x, y, w, h): (i32, i32, i32, i32), other: &str) {
        let (inner, outer) = (self.roles.layer(1), self.roles.layer(0));
        panel::draw(&mut self.c, (x, y, w, h), inner, outer);
        let empty = Sample::default();
        let s = self.hw.last.as_ref().unwrap_or(&empty);
        let name = match part {
            Part::Cpu => &s.cpu.name,
            Part::Gpu => &s.gpu.name,
        };
        let (about, role) = match (&self.hw.last, self.stale) {
            (None, _) => ("sin lecturas todavía".into(), Role::Dim),
            (_, Some(s)) => (format!("no responde · último dato hace {s} s"), Role::Warn),
            _ => ("últimos 10 min".into(), Role::Dim),
        };
        let n = |s: &str| s.chars().count() as i32;
        let ox = x + w - 2 - n(other);
        self.text(ox, y + 1, other, Role::Accent);
        let ax = ox - n(&about) - i32::from(!other.is_empty());
        self.text(ax, y + 1, &about, role);
        self.text_b(x + 2, y + 1, part.name(), Role::Fg);
        let room = ax - x - 9;
        if let Some(name) = name
            && room > 6
        {
            let name = format!("· {}", fit(name, room as usize));
            self.text(x + 6, y + 1, &name, Role::Dim);
        }

        let (ix, iy, iw, ih) = (x + 2, y + 2, w - 4, h - 3);
        let n = (iw - meter::W - 1).max(0) as usize;
        let metrics = match part {
            Part::Cpu => self.cpu(s, n),
            Part::Gpu => self.gpu(s, n),
        };
        let count = metrics.len() as i32;
        // Every value keeps its line and at least one row of curve.
        let room = (ih - 2 * count).max(0);
        let below = match part {
            Part::Cpu => {
                // bars only where every curve keeps two rows
                let bars = self.bars(s, ix, iy + ih, iw, (ih - 3 * count).max(0));
                bars.unwrap_or_else(|| self.threads(s, ix, iy + ih, iw, room))
            }
            Part::Gpu => self.facts(&gpu_facts(s), ix, iy + ih, iw, room),
        };
        let rows = ih - below;
        let (each, extra) = (rows / count, rows % count);
        let mut y = iy;
        for (i, m) in metrics.iter().enumerate() {
            // what does not divide evenly goes to the first ones
            let h = each + i32::from((i as i32) < extra);
            // where there is room, a blank line before the next one
            let last = i + 1 == metrics.len() && below == 0;
            let air = i32::from(each >= 6 && !last);
            self.metric(m, ix, y, iw, h - air);
            y += h;
        }
    }

    /// A value's role; dimmed when the reading is old.
    fn fresh(&self, r: Role) -> Role {
        if self.stale.is_some() { Role::Dim } else { r }
    }

    fn metric(&mut self, m: &Metric, x: i32, y: i32, w: i32, h: i32) {
        self.text(x, y, m.label, Role::Dim);
        let role = if m.value == DASH { Role::Dim } else { m.role };
        self.text_b(x + 12, y, &m.value, role);
        if let Some(beside) = &m.beside {
            let role = if beside == DASH {
                Role::Dim
            } else {
                Role::Accent
            };
            let role = self.fresh(role);
            self.text_b(x + 19, y, beside, role); // past the widest load
        }
        let nx = x + w - m.note.chars().count() as i32;
        if nx > x + 13 + m.value.chars().count() as i32 {
            self.text(nx, y, &m.note, Role::Dim);
        }
        let h = h - 1;
        let off = Role::Off;
        let ink = meter::Ink {
            lit: self.st(role),
            off: self.st(off),
            mark: self.st(Role::Fg),
        };
        meter::draw(&mut self.c, (x, y + h), h, m.level, ink);
        let cx = x + meter::W + 1;
        draw_curve(&mut self.c, self.roles, &m.curve, (cx, y + h), h);
    }

    /// The curve of a series: `level` gives each value's height and colour.
    fn curve(
        &self,
        s: Series,
        n: usize,
        level: impl Fn(f64) -> (f64, Role),
    ) -> Vec<Option<(f64, Role)>> {
        hw::columns(self.hw.history.series(s), self.now, SPAN, n, hw::MAX_GAP)
            .into_iter()
            .map(|v| v.map(&level))
            .collect()
    }

    /// The meter of a value, now and at the highest of its series.
    fn level(&self, now: Option<f64>, s: Series, of: impl Fn(f64) -> f64) -> Level {
        Level {
            now: now.map(&of),
            peak: self.most(s).map(&of),
        }
    }

    fn most(&self, s: Series) -> Option<f64> {
        let values = self.hw.history.series(s).filter_map(|p| p.1);
        values.reduce(f64::max)
    }

    /// The highest of a series, as text: what the meter's mark is.
    fn peak(&self, s: Series, unit: &str) -> String {
        let most = self.most(s);
        most.map_or(String::new(), |v| format!("máx {v:.0} {unit}"))
    }

    /// The watts of one part, from the sampler, on the panel's scale.
    fn watts(&self, n: usize, of: fn(&csv::Sample) -> Option<f64>, limit: Option<f64>) -> Metric {
        let bands = self.live.bands;
        let points = self.live.samples().iter().map(|s| (s.t_utc, of(s)));
        let last = self.live.latest().and_then(of);
        let fresh = self.live.age_s(self.now).is_some_and(|a| a < STALE_S);
        let role = last.map_or(Role::Dim, |w| bands.band(w).role());
        let since = self.now - SPAN as i64;
        let all = points.clone().filter(|p| p.0 >= since).filter_map(|p| p.1);
        let most = all.reduce(f64::max);
        let peak = most.map_or(String::new(), |w| format!("máx {w:.0} W"));
        Metric {
            label: "Potencia",
            value: crate::modules::energy::panel::watts(last),
            beside: None,
            note: match limit {
                Some(w) if peak.is_empty() => format!("límite {w:.0} W"),
                Some(w) if n >= 45 => format!("{peak} · límite {w:.0} W"),
                Some(w) => format!("límite {w:.0} W"),
                None => peak,
            },
            level: Level {
                now: last.map(|w| bands.level(w)),
                peak: most.map(|w| bands.level(w)),
            },
            role: if fresh { role } else { Role::Dim },
            curve: hw::columns(points, self.now, SPAN, n, WATTS_GAP)
                .into_iter()
                .map(|v| v.map(|w| (bands.level(w), bands.band(w).role())))
                .collect(),
        }
    }

    /// The load, and the clock it runs at.
    fn load(&self, v: Option<f64>, mhz: Option<f64>, s: Series, n: usize) -> Metric {
        Metric {
            label: "Carga",
            value: show(v, "%"),
            beside: Some(ghz(mhz)),
            note: self.peak(s, "%"),
            level: self.level(v, s, |v| v / 100.0),
            role: self.fresh(Role::Ok),
            curve: self.curve(s, n, |v| (v / 100.0, Role::Ok)),
        }
    }

    /// From 20 to 100 °C: under that range nothing happens inside a PC.
    fn temperature(&self, v: Option<f64>, s: Series, n: usize) -> Metric {
        Metric {
            label: "Temperatura",
            value: show(v, "°C"),
            beside: None,
            note: self.peak(s, "°C"),
            level: self.level(v, s, |t| (t - 20.0) / 80.0),
            role: self.fresh(v.map_or(Role::Dim, |t| heat(t, false))),
            curve: self.curve(s, n, |t| ((t - 20.0) / 80.0, heat(t, false))),
        }
    }

    fn memory(
        &self,
        label: &'static str,
        (used, total): (Option<u64>, Option<u64>),
        s: Series,
        n: usize,
    ) -> Metric {
        let full = total.filter(|&t| t > 0).map(|t| t as f64);
        Metric {
            label,
            value: of_total(used, total),
            beside: None,
            note: String::new(),
            level: match full {
                Some(full) => self.level(used.map(|b| b as f64), s, |b| b / full),
                None => Level::default(),
            },
            role: self.fresh(Role::Highlight),
            curve: match full {
                Some(full) => self.curve(s, n, |b| (b / full, Role::Highlight)),
                None => Vec::new(),
            },
        }
    }

    fn cpu(&self, s: &Sample, n: usize) -> Vec<Metric> {
        let swap = s.ram.swap.map_or(DASH.into(), gib);
        vec![
            self.load(s.cpu.load, s.cpu_mhz(), Series::CpuLoad, n),
            self.temperature(s.cpu.temp, Series::CpuTemp, n),
            self.watts(n, |s| s.cpu_w, None),
            Metric {
                note: format!("swap {swap}"),
                ..self.memory("RAM", (s.ram.used, s.ram.total), Series::Ram, n)
            },
        ]
    }

    fn gpu(&self, s: &Sample, n: usize) -> Vec<Metric> {
        let g = &s.gpu;
        // The clock has no known top: the highest of these minutes is, unless
        // the GPU did nothing.
        let top = self
            .hw
            .history
            .series(Series::GpuClock)
            .filter_map(|p| p.1)
            .fold(1000.0, f64::max);
        vec![
            self.load(g.load, g.core_mhz, Series::GpuLoad, n),
            self.temperature(g.edge, Series::GpuTemp, n),
            self.watts(n, |s| s.gpu_w, g.cap_w),
            Metric {
                label: "Reloj",
                value: show(g.core_mhz, "MHz"),
                beside: None,
                note: self.peak(Series::GpuClock, "MHz"),
                level: self.level(g.core_mhz, Series::GpuClock, |v| v / top),
                role: self.fresh(Role::Accent),
                curve: self.curve(Series::GpuClock, n, |v| (v / top, Role::Accent)),
            },
            Metric {
                note: bandwidth(g, n),
                ..self.memory("VRAM", (g.vram_used, g.vram_total), Series::Vram, n)
            },
        ]
    }

    /// Facts in rows that end just above `bottom`; returns the rows taken.
    fn facts(&mut self, facts: &[Fact], x: i32, bottom: i32, w: i32, room: i32) -> i32 {
        let cols = (w / 23).max((w / 19).min(2));
        let cols = cols.clamp(1, facts.len() as i32);
        let cw = w / cols;
        let rows = (facts.len() as i32 + cols - 1) / cols;
        let rows = rows.min(room);
        for (i, f) in facts.iter().enumerate().take((rows * cols) as usize) {
            let i = i as i32;
            let (fx, fy) = (x + i % cols * cw, bottom - rows + i / cols);
            self.text(fx, fy, f.label, Role::Dim);
            let role = if f.value == DASH { Role::Dim } else { f.role };
            let role = self.fresh(role);
            let vx = fx + f.label.chars().count() as i32 + 1;
            self.text(vx, fy, &f.value, role);
        }
        rows
    }

    /// A bar per thread, with its load and its clock, above `bottom`; returns
    /// the rows taken, or nothing where they do not all fit in `room`.
    fn bars(&mut self, s: &Sample, x: i32, bottom: i32, w: i32, room: i32) -> Option<i32> {
        let n = s.cores.len() as i32;
        let cols = (w / 24).max((w / THREAD_BAR_W).min(2)).clamp(1, 4);
        let rows = (n + cols - 1) / cols;
        if n == 0 || rows + 1 > room || w < THREAD_BAR_W {
            return None;
        }
        let gap = 2;
        let cw = (w + gap) / cols;
        // the number before it; the load and the clock after it
        let bar = cw - gap - 3 - 9;
        let y = bottom - rows - 1;
        self.text(x, y, "Hilos: carga % y GHz", Role::Dim);
        for (i, core) in (0..).zip(&s.cores) {
            // down each column
            let (cx, cy) = (x + i / rows * cw, y + 1 + i % rows);
            self.text(cx, cy, &format!("{i:>2}"), Role::Dim);
            let load = core.load.unwrap_or(0.0) / 100.0;
            let lit = (load * f64::from(bar)).round() as i32;
            let lit = lit.clamp(i32::from(load > 0.0), bar);
            let (on, off) = (self.st(self.fresh(Role::Ok)), self.st(Role::Off));
            self.c.hline(cx + 3, cx + 2 + bar, cy, '·', off);
            if lit > 0 {
                self.c.hline(cx + 3, cx + 2 + lit, cy, '●', on);
            }
            let end = cx + 3 + bar;
            let load = core
                .load
                .map_or(format!("{DASH:>4}"), |l| format!("{l:>4.0}"));
            self.text(end, cy, &load, self.fresh(Role::Fg));
            let ghz = core
                .mhz
                .map_or(format!("{DASH:>4}"), |m| format!("{:.2}", m / 1000.0));
            self.text(end + 5, cy, &ghz, Role::Dim);
        }
        Some(rows + 1)
    }

    /// Load and clock (GHz) of each thread, above `bottom`; returns the rows
    /// taken. The threads that do not fit are counted.
    fn threads(&mut self, s: &Sample, x: i32, bottom: i32, w: i32, room: i32) -> i32 {
        let cols = (w / THREAD_W).max(1);
        let n = s.cores.len() as i32;
        if n == 0 || room < 2 {
            return 0;
        }
        let rows = ((n + cols - 1) / cols).min(room - 1);
        let cw = w / cols;
        let shown = n.min(rows * cols);
        let title = if shown < n {
            format!("Hilos: carga % y GHz ({shown} de {n})")
        } else {
            "Hilos: carga % y GHz".into()
        };
        let y = bottom - rows - 1;
        self.text(x, y, &title, Role::Dim);
        for (i, core) in s.cores.iter().enumerate().take(shown as usize) {
            let k = i as i32;
            let (cx, cy) = (x + k % cols * cw, y + 1 + k / cols);
            self.text(cx, cy, &format!("{i:>2}"), Role::Off);
            let load = core
                .load
                .map_or(format!("{DASH:>3}"), |l| format!("{l:>3.0}"));
            let busy = core.load.is_some_and(|l| l >= 50.0);
            let role = if busy { Role::Ok } else { Role::Fg };
            let role = self.fresh(role);
            self.text(cx + 3, cy, &load, role);
            let ghz = core
                .mhz
                .map_or(format!("{DASH:>4}"), |m| format!("{:.2}", m / 1000.0));
            self.text(cx + 7, cy, &ghz, Role::Dim);
        }
        rows + 1
    }
}

/// `~148 de 322 GB/s`, the longest way to say it that fits in a line of `n`
/// cells after the memory's value; nothing when the card does not tell.
fn bandwidth(g: &hw::Gpu, n: usize) -> String {
    let (Some(now), Some(peak)) = (g.bandwidth(), g.mem_peak) else {
        return String::new();
    };
    let short = format!("~{:.0} GB/s", now / 1e9);
    let full = format!("~{:.0} de {:.0} GB/s", now / 1e9, peak / 1e9);
    let room = n.saturating_sub(29); // the label and `13.0 / 16.0 GiB`
    [format!("ancho de banda {full}"), full, short]
        .into_iter()
        .find(|s| s.chars().count() <= room)
        .unwrap_or_default()
}

fn gpu_facts(s: &Sample) -> [Fact; 5] {
    let g = &s.gpu;
    let hot = |t: Option<f64>| t.map_or(Role::Dim, |t| heat(t, true));
    let fact = |label, value, role| Fact { label, value, role };
    [
        fact("Junction", show(g.junction, "°C"), hot(g.junction)),
        fact("Memoria", show(g.mem_temp, "°C"), hot(g.mem_temp)),
        fact("Reloj mem.", show(g.mem_mhz, "MHz"), Role::Fg),
        fact("Ventilador", show(g.fan, "rpm"), Role::Fg),
        fact("Voltaje", show(g.mv, "mV"), Role::Fg),
    ]
}
