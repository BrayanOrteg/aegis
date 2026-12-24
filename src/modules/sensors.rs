//! Sensors: the CPU and the GPU side by side, each sensor in a box of its own
//! with its last ten minutes. Where both do not fit, one at a time (`←` `→`).
//!
//! Each side draws in its own way, and its small boxes are variations of its
//! big one: the CPU as an oscilloscope (`ui::scope`), the GPU as an equaliser
//! (`ui::leds`).
//!
//! The readings come from the hardware thread (`hw`) and the watts from the
//! sampler, through `Live`: no screen shows a different figure for the same
//! power.
//!
//! Only the temperatures move by themselves: a ripple over their curve, larger
//! and faster the hotter it is, like the one of Energy's watts.

use crate::app::FrameCtx;
use crate::data::csv;
use crate::hw::{self, Hardware, Sample, Series};
use crate::modules::energy::live::{self, Live, STALE_S};
use crate::theme::color::mix;
use crate::theme::{Role, Roles};
use crate::ui::kit::{Canvas, Line, fit};
use crate::ui::mini::{self, Sketch, WIDE};
use crate::ui::wave::{Band, ripple};
use crate::ui::{leds, panel, scope};
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use std::cell::Cell;

/// Smallest area drawn (the tab bar takes one more row).
pub const MIN_W: u16 = 60;
pub const MIN_H: u16 = 20;
/// From this width the CPU and the GPU fit together.
pub const BOTH: u16 = 92;
/// Seconds of every curve: what `hw::History` keeps.
pub const SPAN: f64 = hw::KEPT as f64 * hw::EVERY;
/// Frames a second of the ripples, the least and the most: they are slow, and
/// the screen is large.
pub const FRAMES: (u32, u32) = (7, 10);
/// Two power samples further apart than this are a gap, as in Energy (R1).
pub(super) const WATTS_GAP: f64 = 15.0;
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
    /// The CPU's and the GPU's.
    waves: [Wave; 2],
    /// The animation clock at the last frame.
    clock: f64,
}

/// The ripple over a temperature. It follows the reading little by little, so
/// that nothing jumps when a new one comes.
#[derive(Clone, Copy, Debug, Default)]
pub struct Wave {
    /// How large, as a share of the curve's height.
    size: f64,
    /// How fast, in rad/s, and how far it has gone.
    speed: f64,
    phase: f64,
}

impl Wave {
    /// Size and speed at a temperature: from hardly breathing at 35 °C to
    /// churning at 95 °C.
    pub fn at(temp: f64) -> (f64, f64) {
        let k = ((temp - 35.0) / 60.0).clamp(0.0, 1.0);
        (0.045 + 0.085 * k, 0.8 + 3.2 * k)
    }

    /// `dt` seconds later; without a temperature it calms down.
    fn step(&mut self, temp: Option<f64>, dt: f64) {
        let (size, speed) = temp.map_or((0.0, 0.0), Wave::at);
        let k = (dt * 2.0).clamp(0.0, 1.0);
        self.size += (size - self.size) * k;
        self.speed += (speed - self.speed) * k;
        self.phase += self.speed * dt;
    }

    /// What it adds at `x` cells from the left. `least`: what can be seen, for
    /// a curve that goes by steps.
    fn lift(&self, x: f64, least: f64) -> f64 {
        let size = if self.size > 0.01 {
            self.size.max(least)
        } else {
            self.size
        };
        ripple(2.0 * x, self.phase, (size, 1.0))
    }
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

    /// Whether there is a temperature to move.
    pub fn moves(&self, hw: &Hardware, now: i64) -> bool {
        let s = hw.fresh(now);
        s.is_some_and(|s| s.cpu.temp.or(s.gpu.edge).is_some())
    }

    /// Moves the ripples to `t` seconds of the app's animation clock.
    pub fn animate(&mut self, t: f64, hw: &Hardware, now: i64) {
        // after a while out of sight it goes on from where it was
        let dt = (t - self.clock).clamp(0.0, 0.2);
        self.clock = t;
        let s = hw.fresh(now);
        let temps = [s.and_then(|s| s.cpu.temp), s.and_then(|s| s.gpu.edge)];
        for (wave, temp) in self.waves.iter_mut().zip(temps) {
            wave.step(temp, dt);
        }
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

    /// The always-on-top window: a side for each part, its temperature first,
    /// and its memory under it.
    pub fn mini(&self, ctx: &FrameCtx, hw: &Hardware) -> Sketch {
        const HALF: f32 = 124.0;
        let empty = Sample::default();
        let s = hw.last.as_ref().unwrap_or(&empty);
        let stale = hw.last.is_none() || hw.stale(ctx.now.timestamp()).is_some();
        let mut m = Sketch::new(ctx.theme.roles(), stale);
        let (dim, soft) = (m.ink(Role::Dim), m.soft());
        let sides = [
            (
                ("CPU", s.cpu.load, s.cpu_mhz(), s.cpu.temp),
                ("RAM", s.ram.used, s.ram.total),
            ),
            (
                ("GPU", s.gpu.load, s.gpu.core_mhz, s.gpu.edge),
                ("VRAM", s.gpu.vram_used, s.gpu.vram_total),
            ),
        ];
        let share = |v: Option<f64>| v.map_or(DASH.into(), |v| format!("{v:.0}%"));
        for (x, ((name, load, mhz, temp), (memory, used, total))) in
            [0.0, WIDE - HALF].into_iter().zip(sides)
        {
            let end = x + HALF;
            let value = temp.map_or(DASH.into(), |t| format!("{t:.0}"));
            let ink = m.ink(temp.map_or(Role::Dim, |t| heat(t, false))).bold();
            let after = m.text(x, 27.4, &value, ink.sized(mini::BIG));
            // three digits leave no room for the sign, nor for all the clock
            let long = value.len() > 2 && temp.is_some();
            if !long && temp.is_some() {
                m.text(after + 1.0, 12.2, "°", ink);
            }
            m.text(x + if long { 57.0 } else { 52.0 }, 12.2, name, dim);
            m.text_to(end, 12.2, &share(load), m.ink(Role::Ok).bold());
            let clock = match mhz {
                Some(mhz) if long => format!("{:.1} GHz", mhz / 1000.0),
                _ => ghz(mhz),
            };
            m.text_to(end, 31.2, &clock, soft);
            m.text(x, 57.2, memory, dim);
            let part = share(percent(used, total));
            m.text_to(end, 57.2, &part, m.ink(Role::Highlight).bold());
            let of = of_total(used, total).replace(" / ", "/");
            // `100.0/128.0 GB` is wider than the side
            let of = if mini::width(&of, 1.0) > HALF {
                of.replace(".0", "")
            } else {
                of
            };
            let small = mini::width(&of, 1.0) > HALF;
            let size = if small { mini::SMALL } else { 1.0 };
            m.text_to(end, 76.2, &of, soft.sized(size));
        }
        m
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
            waves: self.waves,
        };
        let (w, h) = (i32::from(area.width), i32::from(area.height));
        let both = area.width >= BOTH;
        p.frame(w, h, &live::clock(ctx), both);
        self.other.set(None);
        if both {
            // a column between the two sides, more than between their boxes
            let left = (w - 3) / 2;
            p.cpu((1, 1, left, h - 2), "");
            p.gpu((2 + left, 1, w - 3 - left, h - 2), "");
            return;
        }
        // The other part's name, at the end of the first line.
        let text = match self.part {
            Part::Cpu => " GPU › ",
            Part::Gpu => " ‹ CPU ",
        };
        match self.part {
            Part::Cpu => p.cpu((1, 1, w - 2, h - 2), text),
            Part::Gpu => p.gpu((1, 1, w - 2, h - 2), text),
        }
        let n = text.chars().count() as i32;
        let x = w - 3 - n;
        self.other
            .set(Some(Rect::new(area.x + x as u16, area.y + 2, n as u16, 1)));
    }
}

/// The colours of the watts, for a temperature: calm, light, medium, warm and
/// near its limit. A CPU and a GPU's edge slow down between 90 and 100 °C; the
/// hottest spot and the memory bear about 10 °C more.
pub fn heat(temp: f64, inner: bool) -> Role {
    let t = if inner { temp - 10.0 } else { temp };
    let cuts = [50.0, 65.0, 80.0, 90.0];
    Band::ALL[cuts.iter().take_while(|&&c| t >= c).count()].role()
}

/// Position and size, in cells.
pub(super) type Place = (i32, i32, i32, i32);

/// A box's first line: what it is, its value and something about it.
struct Head {
    label: &'static str,
    /// The first that fits.
    values: Vec<String>,
    role: Role,
    note: String,
}

/// The heights of one side's boxes, the same on both: the big one, the pair
/// under it, and what is under them.
struct Rows {
    big: i32,
    pair: i32,
    low: i32,
    threads: i32,
}

impl Rows {
    /// The least of each: its edge, its line and a row to draw in.
    const LEAST: i32 = 4;
    /// The memory in one line.
    const LINE: i32 = 3;

    fn new(h: i32, w: i32, threads: i32) -> Rows {
        let (bars, grid) = (bar_rows(threads, w - 4) + 3, grid_rows(threads, w - 4) + 3);
        let room = h - 2 * Self::LEAST - Self::LINE;
        // with a row more for the big one and another for the memory
        let threads = if bars + 2 <= room {
            bars
        } else {
            grid.min(room)
        };
        let mut low = (threads + Self::LINE).max(2 * Self::LEAST);
        let most = threads + 7;
        let mut extra = (h - 2 * Self::LEAST - low).max(0);
        let more = (1 + extra * 2 / 7).min(extra).min((most - low).max(0));
        low += more;
        extra -= more;
        Rows {
            big: Self::LEAST + extra - extra * 2 / 5,
            pair: Self::LEAST + extra * 2 / 5,
            low,
            threads,
        }
    }
}

/// Columns of threads with a bar, in `w` cells, and the rows they take.
fn bar_cols(w: i32) -> i32 {
    (w / 23).max((w / THREAD_BAR_W).min(2)).clamp(1, 4)
}

fn bar_rows(threads: i32, w: i32) -> i32 {
    let cols = bar_cols(w);
    (threads + cols - 1) / cols
}

/// The same with only their figures.
fn grid_rows(threads: i32, w: i32) -> i32 {
    let cols = (w / THREAD_W).max(1);
    (threads + cols - 1) / cols
}

struct Painter<'a> {
    c: Canvas<'a>,
    roles: Roles,
    hw: &'a Hardware,
    live: &'a Live,
    now: i64,
    /// Seconds since the hardware last answered, when that is too long ago.
    stale: Option<i64>,
    waves: [Wave; 2],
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

/// `6.8 / 31.2 GB`; a missing part reads `—`.
pub(super) fn of_total(used: Option<u64>, total: Option<u64>) -> String {
    let part = |v: Option<u64>| v.map_or(DASH.into(), gib);
    match (used, total) {
        (None, None) => DASH.into(),
        _ => format!("{} / {} GB", part(used), part(total)),
    }
}

/// A value's height (0–1) and colour at each moment, `None` where nothing was
/// measured.
pub(super) type Curve = Vec<Option<(f64, Color)>>;

/// The CPU's way to draw: a line, over `ground` lit with the colour it has now.
pub(super) fn draw_trace(
    c: &mut Canvas,
    roles: Roles,
    ground: Color,
    at: Place,
    points: &[Option<(f64, Color)>],
    limit: Option<f64>,
) {
    let look = scope::Look {
        grid: mix(ground, roles.get(Role::Off), 0.7),
        ground,
        fill: points.iter().rev().find_map(|p| p.map(|p| p.1)),
        limit: limit.map(|v| (v, mix(ground, roles.get(Role::Warn), 0.45))),
        fine: scope::in_window(),
    };
    scope::draw(c, at, points, look);
}

/// The GPU's: columns of lamps.
pub(super) fn draw_lamps(
    c: &mut Canvas,
    roles: Roles,
    ground: Color,
    (x, y, _, h): Place,
    values: &[Option<(f64, Color)>],
) {
    let look = leds::Look {
        ground,
        off: mix(ground, roles.get(Role::Off), 0.25),
        fine: scope::in_window(),
    };
    leds::columns(c, (x, y, h), values, look);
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

    /// A value's role; dimmed when the reading is old.
    fn fresh(&self, r: Role) -> Role {
        if self.stale.is_some() { Role::Dim } else { r }
    }

    fn color(&self, r: Role) -> Color {
        self.roles.get(r)
    }

    fn panel(&mut self, at: Place) {
        let (inner, outer) = (self.roles.layer(1), self.roles.layer(0));
        panel::draw(&mut self.c, at, inner, outer);
    }

    fn right(&mut self, end: i32, y: i32, s: &str, r: Role) {
        self.text(end - s.chars().count() as i32, y, s, r);
    }

    /// Two boxes side by side in `at`.
    fn halves((x, y, w, h): Place) -> [Place; 2] {
        let left = w / 2;
        [(x, y, left, h), (x + left, y, w - left, h)]
    }

    /// A side's big box, with its name, its load and its clock; returns where
    /// to draw. `other`, the way to the other side, ends its line.
    fn big(&mut self, part: Part, at: Place, other: &str) -> Place {
        self.panel(at);
        let empty = Sample::default();
        let s = self.hw.last.as_ref().unwrap_or(&empty);
        let (name, load, mhz, series) = match part {
            Part::Cpu => (&s.cpu.name, s.cpu.load, s.cpu_mhz(), Series::CpuLoad),
            Part::Gpu => (&s.gpu.name, s.gpu.load, s.gpu.core_mhz, Series::GpuLoad),
        };
        let (x, y, w, h) = (at.0 + 2, at.1 + 1, at.2 - 4, at.3 - 2);
        let n = |s: &str| s.chars().count() as i32;
        let chip = self
            .st(Role::Accent)
            .bg(self.roles.chosen())
            .add_modifier(Modifier::BOLD);
        self.c.text(x - 1, y, &format!(" {} ", part.name()), chip);
        let value = |v: &str, r| if v == DASH { Role::Dim } else { r };
        let (load, clock) = (show(load, "%"), ghz(mhz));
        let role = value(&load, self.fresh(Role::Ok));
        self.text_b(x + 5, y, &load, role);
        let role = value(&clock, self.fresh(Role::Accent));
        self.text_b(x + 12, y, &clock, role); // past the widest load
        let from = x + 12 + n(&clock) + 2;
        let end = x + w - n(other);
        self.text(end, y, other, Role::Accent);

        let state = match (&self.hw.last, self.stale) {
            (None, _) => Some(("sin lecturas todavía".to_string(), Role::Dim)),
            (_, Some(s)) => Some((format!("no responde · último dato hace {s} s"), Role::Warn)),
            _ => None,
        };
        let room = (end - from).max(0) as usize;
        let name = name.as_deref().unwrap_or_default();
        // a line about these minutes, where there is one to spare
        let line = h >= 4;
        match &state {
            Some((text, role)) if !line => self.right(end, y, &fit(text, room), *role),
            _ if room > 6 => self.right(end, y, &fit(name, room), Role::Dim),
            _ => {}
        }
        if line {
            let (text, role) = state.unwrap_or_else(|| {
                let of = self
                    .around(series)
                    .map_or(String::new(), |(min, mean, max)| {
                        format!(" · mín {min:.0} · media {mean:.0} · máx {max:.0} %")
                    });
                (format!("10 min{of}"), Role::Dim)
            });
            self.text(x, y + 1, &fit(&text, w.max(0) as usize), role);
        }
        let used = if line { 2 } else { 1 };
        let (y, h) = (y + used, h - used);
        if w < 30 || h < 3 {
            return (x, y, w, h);
        }
        // the scale
        self.text(x, y, "100", Role::Dim);
        self.text(x + 2, y + h - 1, "0", Role::Dim);
        if h % 2 == 1 && h > 4 {
            self.text(x + 1, y + h / 2, "50", Role::Dim);
        }
        (x + 4, y, w - 4, h)
    }

    /// A small box with its first line; returns where to draw.
    fn tile(&mut self, at: Place, head: Head) -> Place {
        self.panel(at);
        let (x, y, w, h) = (at.0 + 2, at.1 + 1, at.2 - 4, at.3 - 2);
        let n = |s: &str| s.chars().count() as i32;
        self.text(x, y, head.label, Role::Fg);
        let vx = x + n(head.label) + 1;
        let value = head.values.iter().find(|v| vx + n(v) <= x + w);
        let value = value.or(head.values.last()).map_or(DASH, |v| v);
        let role = if value == DASH { Role::Dim } else { head.role };
        self.text_b(vx, y, value, role);
        let mut used = 1;
        if vx + n(value) + 2 + n(&head.note) <= x + w {
            self.right(x + w, y, &head.note, Role::Dim);
        } else if h >= 4 {
            self.text(x, y + 1, &fit(&head.note, w.max(0) as usize), Role::Dim);
            used = 2;
        }
        (x, y + used, w, h - used)
    }

    /// The least, the mean and the most of a series.
    fn around(&self, s: Series) -> Option<(f64, f64, f64)> {
        let values = || self.hw.history.series(s).filter_map(|p| p.1);
        let n = values().count();
        (n > 0).then(|| {
            (
                values().fold(f64::MAX, f64::min),
                values().sum::<f64>() / n as f64,
                values().fold(f64::MIN, f64::max),
            )
        })
    }

    /// The highest of a series, as text.
    fn peak(&self, s: Series, unit: &str) -> String {
        let around = self.around(s);
        around.map_or(String::new(), |(.., v)| format!("máx {v:.0} {unit}"))
    }

    /// `n` columns of a series: `level` gives each value's height and colour.
    fn curve(&self, s: Series, n: i32, level: impl Fn(f64) -> (f64, Role)) -> Curve {
        let points = self.hw.history.series(s);
        self.columns(points, n, hw::MAX_GAP, level)
    }

    fn columns(
        &self,
        points: impl Iterator<Item = (i64, Option<f64>)>,
        n: i32,
        gap: f64,
        level: impl Fn(f64) -> (f64, Role),
    ) -> Curve {
        let paint = |v| {
            let (v, role) = level(v);
            (v, self.color(role))
        };
        hw::peaks(points, self.now, SPAN, n.max(0) as usize, gap)
            .into_iter()
            .map(|v| v.map(paint))
            .collect()
    }

    /// The watts of one side, from the sampler, on the panel's scale.
    fn watts(
        &self,
        n: i32,
        of: fn(&csv::Sample) -> Option<f64>,
        limit: Option<f64>,
    ) -> (Head, Curve) {
        let bands = self.live.bands;
        let points = self.live.samples().iter().map(|s| (s.t_utc, of(s)));
        let last = self.live.latest().and_then(of);
        let fresh = self.live.age_s(self.now).is_some_and(|a| a < STALE_S);
        let role = last.map_or(Role::Dim, |w| bands.band(w).role());
        let since = self.now - SPAN as i64;
        let all = points.clone().filter(|p| p.0 >= since).filter_map(|p| p.1);
        let peak = all.reduce(f64::max).map(|w| format!("máx {w:.0}"));
        let limit = limit.map(|w| format!("límite {w:.0}"));
        let notes: Vec<String> = peak.into_iter().chain(limit).collect();
        let unit = if notes.is_empty() { "" } else { " W" };
        let head = Head {
            label: "Potencia",
            values: vec![crate::modules::energy::panel::watts(last)],
            role: if fresh { role } else { Role::Dim },
            note: notes.join(" · ") + unit,
        };
        let level = |w| (bands.level(w), bands.band(w).role());
        (head, self.columns(points, n, WATTS_GAP, level))
    }

    fn heat_head(&self, temp: Option<f64>, s: Series) -> Head {
        Head {
            label: "Temperatura",
            values: vec![show(temp, "°C")],
            role: self.fresh(temp.map_or(Role::Dim, |t| heat(t, false))),
            note: self.peak(s, "°C"),
        }
    }

    fn memory_head(
        &self,
        label: &'static str,
        used: Option<u64>,
        total: Option<u64>,
        note: String,
    ) -> Head {
        let short = percent(used, total).map(|p| format!("{p:.0} %"));
        let long = of_total(used, total);
        Head {
            label,
            values: std::iter::once(long).chain(short).collect(),
            role: self.fresh(Role::Highlight),
            note,
        }
    }

    fn trace(&mut self, at: Place, points: &[Option<(f64, Color)>], limit: Option<f64>) {
        let ground = self.roles.layer(1);
        draw_trace(&mut self.c, self.roles, ground, at, points, limit);
    }

    fn lamps(&mut self, at: Place, values: &[Option<(f64, Color)>]) {
        let ground = self.roles.layer(1);
        draw_lamps(&mut self.c, self.roles, ground, at, values);
    }

    /// A temperature's curve with its ripple, `per` points in each cell.
    fn warmth(&self, s: Series, wave: Wave, (w, per): (i32, i32), least: f64) -> Curve {
        let mut curve = self.curve(s, w * per, warmth);
        for (i, p) in curve.iter_mut().enumerate() {
            if let Some((v, _)) = p {
                *v += wave.lift(i as f64 / f64::from(per), least);
            }
        }
        curve
    }

    fn cpu(&mut self, (x, y, w, h): Place, other: &str) {
        let empty = Sample::default();
        let hw = self.hw;
        let s = hw.last.as_ref().unwrap_or(&empty);
        let rows = Rows::new(h, w, s.cores.len() as i32);

        let at = self.big(Part::Cpu, (x, y, w, rows.big), other);
        let load = self.curve(Series::CpuLoad, 2 * at.2, |v| (v / 100.0, Role::Ok));
        self.trace(at, &load, None);

        let [left, right] = Self::halves((x, y + rows.big, w, rows.pair));
        let at = self.tile(left, self.heat_head(s.cpu.temp, Series::CpuTemp));
        let temp = self.warmth(Series::CpuTemp, self.waves[0], (at.2, 2), 0.0);
        self.trace(at, &temp, (at.3 > 1).then_some(warmth(80.0).0));
        let head = self.watts(0, |s| s.cpu_w, None).0;
        let at = self.tile(right, head);
        let watts = self.watts(2 * at.2, |s| s.cpu_w, None).1;
        self.trace(at, &watts, None);

        let y = y + rows.big + rows.pair;
        self.threads(s, (x, y, w, rows.threads));
        let swap = s
            .ram
            .swap
            .map_or(String::new(), |b| format!("swap {}", gib(b)));
        let head = self.memory_head("RAM", s.ram.used, s.ram.total, swap);
        let place = (x, y + rows.threads, w, rows.low - rows.threads);
        let (on, off) = (
            ('●', self.st(self.fresh(Role::Highlight))),
            ('·', self.st(Role::Off)),
        );
        self.memory(place, head, percent(s.ram.used, s.ram.total), (on, off));
    }

    fn gpu(&mut self, (x, y, w, h): Place, other: &str) {
        let empty = Sample::default();
        let hw = self.hw;
        let s = hw.last.as_ref().unwrap_or(&empty);
        let g = &s.gpu;
        let rows = Rows::new(h, w, s.cores.len() as i32);
        let dark = self.roles.layer(3);

        let at = self.big(Part::Gpu, (x, y, w, rows.big), other);
        let load = self.curve(Series::GpuLoad, at.2, |v| (v / 100.0, Role::Ok));
        self.lamps(at, &load);

        let [left, right] = Self::halves((x, y + rows.big, w, rows.pair));
        let at = self.tile(left, self.heat_head(g.edge, Series::GpuTemp));
        // at least one lamp up and down
        let lamp = 1.0 / f64::from(3 * at.3.max(1));
        let temp = self.warmth(Series::GpuTemp, self.waves[1], (at.2, 1), lamp);
        self.lamps(at, &temp);
        let head = self.watts(0, |s| s.gpu_w, g.cap_w).0;
        let at = self.tile(right, head);
        let watts = self.watts(at.2, |s| s.gpu_w, None).1;
        self.lamps(at, &watts);

        let y = y + rows.big + rows.pair;
        // the rest of the sensors, one per line where they fit
        let more = [8, 7].into_iter().find(|&m| rows.low - m >= Rows::LEAST);
        let more = more.unwrap_or(rows.low - Rows::LEAST);
        let [left, right] = Self::halves((x, y, w, rows.low - more));
        let head = Head {
            label: "Reloj",
            values: vec![show(g.core_mhz, "MHz")],
            role: self.fresh(Role::Accent),
            note: self.peak(Series::GpuClock, "MHz"),
        };
        let at = self.tile(left, head);
        // The clock has no known top: the highest of these minutes is, unless
        // the GPU did nothing.
        let top = self
            .around(Series::GpuClock)
            .map_or(0.0, |a| a.2)
            .max(1000.0);
        let clock = |v| (v / top, Role::Accent);
        let clock = self.curve(Series::GpuClock, at.2, clock);
        self.lamps(at, &clock);
        let used = percent(g.vram_used, g.vram_total);
        let note = used.map_or(String::new(), |p| format!("{p:.0} %"));
        let head = self.memory_head("VRAM", g.vram_used, g.vram_total, note);
        let lit = leds::lamp(self.color(self.fresh(Role::Highlight)));
        self.memory(right, head, used, (lit, leds::lamp(dark)));
        self.more(s, (x, y + rows.low - more, w, more));
    }

    /// A memory, as a field of which the used part is lit.
    fn memory(
        &mut self,
        place: Place,
        head: Head,
        used: Option<f64>,
        ink: ((char, Style), (char, Style)),
    ) {
        let share = used.unwrap_or(0.0) / 100.0;
        if place.3 > Rows::LINE {
            let at = self.tile(place, head);
            leds::field(&mut self.c, at, share, ink);
            return;
        }
        // one line for all of it
        let widest = "RAM 100.0 / 128.0 GB ".len() as i32;
        let note = head.note.chars().count() as i32 + 2;
        let (x, y, w, _) = self.tile(place, head);
        let bar = w - widest - note;
        if bar > 4 {
            leds::field(&mut self.c, (x + widest, y - 1, bar, 1), share, ink);
        }
    }

    /// The GPU's other sensors: a bar for those with a known top, and the
    /// figures of the rest.
    fn more(&mut self, s: &Sample, at: Place) {
        self.panel(at);
        let (x, y, w, h) = (at.0 + 2, at.1 + 1, at.2 - 4, at.3 - 2);
        let g = &s.gpu;
        let inner = |t: Option<f64>| {
            let role = t.map_or(Role::Dim, |t| heat(t, true));
            (t.map(|t| (t - 20.0) / 90.0), show(t, "°C"), role)
        };
        let (now, peak) = (g.bandwidth(), g.mem_peak);
        let flow = now.zip(peak).filter(|p| p.1 > 0.0);
        let text = flow.map_or(DASH.into(), |(now, peak)| {
            format!("~{:.0} de {:.0} GB/s", now / 1e9, peak / 1e9)
        });
        let bars = [
            ("Junction", inner(g.junction)),
            ("Memoria", inner(g.mem_temp)),
            ("Banda", (flow.map(|(a, b)| a / b), text, Role::Info)),
        ];
        let facts = gpu_facts(s);
        let n = |s: &str| s.chars().count() as i32;
        let long: i32 = facts.iter().map(|f| n(f.label) + 1 + n(&f.value)).sum();
        // a line for each one, or all in one
        let lines = if h >= 6 { 3 } else { 1 };
        let shown = if h - lines >= 3 {
            3
        } else {
            (h - lines).max(0)
        };
        for (y, (label, (share, text, role))) in (y..).zip(bars).take(shown as usize) {
            self.text(x, y, label, Role::Dim);
            // the widest text, and a gap
            let long = 18;
            let bar = w - 9 - long;
            let dark = self.roles.layer(3);
            let lit = self.color(self.fresh(role));
            let ink = (leds::lamp(lit), leds::lamp(dark));
            leds::field(&mut self.c, (x + 9, y, bar, 1), share.unwrap_or(0.0), ink);
            let role = if text == DASH { Role::Dim } else { role };
            let role = self.fresh(role);
            self.right(x + w, y, &text, role);
        }
        let gap = ((w - long) / 2).max(1);
        let mut fx = x;
        for (i, f) in (0..).zip(&facts) {
            let role = self.fresh(if f.value == DASH { Role::Dim } else { Role::Fg });
            if lines == 3 {
                self.text(x, y + shown + i, f.label, Role::Dim);
                self.right(x + w, y + shown + i, &f.value, role);
                continue;
            }
            let vx = fx + n(f.label) + 1;
            let end = vx + n(&f.value);
            if end > x + w {
                break;
            }
            self.text(fx, y + shown, f.label, Role::Dim);
            self.text(vx, y + shown, &f.value, role);
            fx = end + gap;
        }
    }

    /// Each thread with its load and its clock (GHz): a bar that lights with
    /// what it does, or only the figures where the bars do not fit.
    fn threads(&mut self, s: &Sample, at: Place) {
        self.panel(at);
        let (x, y, w, h) = (at.0 + 2, at.1 + 1, at.2 - 4, at.3 - 2);
        let n = s.cores.len() as i32;
        self.text(x, y, "Hilos", Role::Fg);
        self.text(x + 6, y, "carga % y GHz", Role::Dim);
        if n == 0 {
            self.right(x + w, y, DASH, Role::Dim);
            return;
        }
        let (rows, gap) = (h - 1, 2);
        let with_bars = bar_rows(n, w) <= rows;
        let cols = if with_bars {
            bar_cols(w)
        } else {
            (w / THREAD_W).max(1)
        };
        let down = ((n + cols - 1) / cols).max(1);
        let cw = (w + gap) / cols;
        // the number before it; the load and the clock after it
        let bar = if with_bars { cw - gap - 3 - 9 } else { -1 };
        let mut shown = 0;
        for (i, core) in (0..).zip(&s.cores) {
            // down each column
            let (cx, row) = (x + i / down * cw, i % down);
            if row >= rows {
                continue;
            }
            shown += 1;
            let cy = y + 1 + row;
            self.text(cx, cy, &format!("{i:>2}"), Role::Dim);
            let load = core.load.unwrap_or(0.0) / 100.0;
            let lit = ('●', self.st(self.fresh(Role::Ok)));
            if with_bars {
                let ink = (lit, ('·', self.st(Role::Off)));
                leds::field(&mut self.c, (cx + 3, cy, bar, 1), load, ink);
            }
            let end = cx + 3 + bar;
            let text = core
                .load
                .map_or(format!("{DASH:>4}"), |l| format!("{l:>4.0}"));
            let role = if !with_bars && load >= 0.5 {
                Role::Ok
            } else {
                Role::Fg
            };
            self.text(end, cy, &text, self.fresh(role));
            let ghz = core
                .mhz
                .map_or(format!("{DASH:>4}"), |m| format!("{:.2}", m / 1000.0));
            self.text(end + 5, cy, &ghz, Role::Dim);
        }
        if shown < n {
            self.right(x + w, y, &format!("{shown} de {n}"), Role::Dim);
        }
    }
}

/// A temperature's height and colour, from 20 to 100 °C: under that range
/// nothing happens inside a PC.
pub(super) fn warmth(t: f64) -> (f64, Role) {
    ((t - 20.0) / 80.0, heat(t, false))
}

/// A value without a bar.
struct Fact {
    label: &'static str,
    value: String,
}

fn gpu_facts(s: &Sample) -> [Fact; 3] {
    let g = &s.gpu;
    let fact = |label, value| Fact { label, value };
    [
        fact("Reloj mem.", show(g.mem_mhz, "MHz")),
        fact("Ventilador", show(g.fan, "rpm")),
        fact("Voltaje", show(g.mv, "mV")),
    ]
}
