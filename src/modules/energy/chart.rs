//! Chart screen, after ascii-magic's `star-history-climb`: the energy (or
//! money) of a day, week, month or the whole record, adding up hour by hour.
//! The line draws itself once, planting a flag at each round number it
//! passes, and then stays still.
//!
//! The dots under the line are the use in that hour: big dots, heavy hour.
//! Time with no records is a faint flat area in another colour, never part of
//! the line: the total
//! did not grow because nobody measured, not because nothing was used.

use super::calendar::{self, DayInfo, Span, Summary};
use super::panel::{kwh, watts};
use super::stats::midnight;
use crate::app::{FrameCtx, ModuleEvent};
use crate::data::bucket::Bucket;
use crate::screen::Range;
use crate::tariff::Currency;
use crate::theme::color::{apart, mix};
use crate::theme::{Role, Roles};
use crate::ui::kit::{Canvas, Line};
use crate::ui::{es, halftone};
use chrono::{DateTime, Datelike, NaiveDate, TimeZone, Timelike, Utc};
use chrono_tz::Tz;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use std::cell::RefCell;
use std::rc::Rc;

pub const MIN_W: u16 = 60;
pub const MIN_H: u16 = 18;
/// Frames a second while the line draws itself.
pub const FPS: u32 = 20;
/// How long that takes.
pub const DRAW_S: f64 = 2.5;
const UJ_PER_KWH: f64 = 3.6e12;
const HOUR: i64 = 3600;

/// What the chart covers. `None` = everything on record.
pub type Scope = Option<Span>;

const SCOPES: [Scope; 4] = [Some(Span::Day), Some(Span::Week), Some(Span::Month), None];

fn scope_label(s: Scope) -> &'static str {
    s.map_or("Todo", Span::label)
}

/// What a click on the last frame would do.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Scope(Scope),
    Step(i32),
    /// The plot: its first column is at `x`.
    Plot,
}

/// One column of the plot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Col {
    /// Time at the column's right edge.
    pub end: i64,
    /// kWh since the start of the range, at that edge.
    pub total: f64,
    /// kWh per hour inside the column; `None` = nothing recorded in it.
    pub rate: Option<f64>,
}

/// A range sampled to the plot's width.
#[derive(Clone, Debug, PartialEq)]
pub struct Plot {
    pub start: i64,
    pub end: i64,
    /// Up to now: a range still running has fewer than the plot's width.
    pub cols: Vec<Col>,
    pub total: f64,
}

/// Sample `hourly` over `[start, end)` into `n` columns, stopping at `now`.
/// Energy is spread evenly over its hour; the hour in progress ends now.
pub fn plot(hourly: &[Bucket], (start, end): (i64, i64), now: i64, n: usize) -> Plot {
    let mut hours: Vec<(i64, i64, f64)> = hourly
        .iter()
        .filter(|b| b.hour_utc >= start && b.hour_utc < end.min(now))
        .filter(|b| b.cpu_covered_s.max(b.gpu_covered_s) > 0)
        .map(|b| {
            let k = (b.cpu_uj + b.gpu_uj) as f64 / UJ_PER_KWH;
            (b.hour_utc, (b.hour_utc + HOUR).min(now), k)
        })
        .collect();
    hours.sort_by_key(|h| h.0);
    let total = hours.iter().map(|h| h.2).sum();
    let width = (end - start).max(1) as f64 / n.max(1) as f64;
    let mut cols = Vec::with_capacity(n);
    let (mut sum, mut first) = (0.0, 0);
    for i in 0..n {
        let a = start as f64 + width * i as f64;
        if a >= now as f64 {
            break;
        }
        let b = (a + width).min(now as f64);
        let mut got = 0.0;
        let mut any = false;
        for (k, &(h0, h1, e)) in hours.iter().enumerate().skip(first) {
            let (h0, h1) = (h0 as f64, h1 as f64);
            if h0 >= b {
                break;
            }
            if h1 <= a {
                first = k + 1;
                continue;
            }
            got += e * (h1.min(b) - h0.max(a)) / (h1 - h0).max(1.0);
            any = true;
        }
        sum += got;
        cols.push(Col {
            end: b as i64,
            total: sum,
            rate: any.then(|| got * HOUR as f64 / (b - a).max(1.0)),
        });
    }
    Plot {
        start,
        end,
        cols,
        total,
    }
}

/// The last three round numbers (1, 2.5, 5 × 10ⁿ) up to `total`, none so low
/// that it would sit on the axis.
pub fn milestones(total: f64) -> Vec<f64> {
    if total <= 0.0 || !total.is_finite() {
        return Vec::new();
    }
    let top = total.log10().floor() as i32;
    let mut all: Vec<f64> = (top - 2..=top)
        .flat_map(|e| [1.0, 2.5, 5.0].map(|m| m * 10f64.powi(e)))
        .filter(|m| *m <= total * (1.0 + 1e-9) && *m >= total / 20.0)
        .collect();
    all.split_off(all.len().saturating_sub(3))
}

/// A round step that splits `total` into at most `n` parts.
fn tick_step(total: f64, n: f64) -> f64 {
    let raw = total / n.max(1.0);
    let mag = 10f64.powf(raw.log10().floor());
    [1.0, 2.0, 2.5, 5.0, 10.0]
        .into_iter()
        .map(|m| m * mag)
        .find(|s| *s >= raw * (1.0 - 1e-9))
        .unwrap_or(raw)
}

/// `0.25`, `2.5`, `10`: no trailing zeros.
fn round_text(v: f64) -> String {
    let s = format!("{v:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Everything a frame needs that does not depend on the animation.
struct Cached {
    key: (i64, Tz, Scope, NaiveDate, usize),
    plot: Plot,
    sum: Summary,
}

/// Whether `code` is one of the chart's keys (`on_key`).
pub fn uses(code: KeyCode) -> bool {
    matches!(
        code,
        KeyCode::Left | KeyCode::Right | KeyCode::Home | KeyCode::Char('[' | ']' | 'x' | ' ')
    ) || Range::from_key(code).is_some()
}

#[derive(Default)]
pub struct Chart {
    buckets: Vec<Bucket>,
    unavailable: bool,
    scope: Scope,
    /// The day the range is around; `None` = today.
    anchor: Option<NaiveDate>,
    pub money: bool,
    /// Where Esc goes from here, for the bottom line: `panel` or
    /// `calendario`.
    pub back: &'static str,
    /// When the drawing started, and the clock now. `None` = not yet.
    t0: Option<f64>,
    t: f64,
    /// The time a click asked about.
    cursor: Option<i64>,
    hits: RefCell<Vec<(Rect, Hit)>>,
    cache: RefCell<Option<Rc<Cached>>>,
}

impl Chart {
    pub fn scope(&self) -> Scope {
        self.scope
    }

    pub fn anchor(&self, today: NaiveDate) -> NaiveDate {
        self.anchor.unwrap_or(today).min(today)
    }

    /// Show `scope` around `day`, drawing it from the start.
    pub fn open(&mut self, scope: Scope, day: NaiveDate) {
        self.scope = scope;
        self.anchor = Some(day);
        self.replay();
    }

    fn replay(&mut self) {
        self.t0 = None;
        self.cursor = None;
    }

    pub fn apply(&mut self, ev: ModuleEvent) -> bool {
        match ev {
            ModuleEvent::Buckets(b) => {
                self.buckets = b;
                self.unavailable = false;
            }
            ModuleEvent::HistoryUnavailable => {
                self.buckets.clear();
                self.unavailable = true;
            }
            _ => return false,
        }
        self.cache.take();
        true
    }

    /// Advance the drawing to clock time `t`; it starts at the first call.
    pub fn animate(&mut self, t: f64) {
        self.t0.get_or_insert(t);
        self.t = t;
    }

    /// Whether the line is still drawing itself.
    pub fn animated(&self) -> bool {
        self.progress() < 1.0
    }

    /// 0–1, with the original's ease-out.
    fn progress(&self) -> f64 {
        self.t0.map_or(0.0, |t0| {
            let x = ((self.t - t0) / DRAW_S).clamp(0.0, 1.0);
            1.0 - (1.0 - x) * (1.0 - x)
        })
    }

    /// `← →` the range before or after; `t w m a` the range's length, and the
    /// same key again goes back to today; `x` money; space draws it again.
    /// Returns whether anything changed.
    pub fn on_key(&mut self, code: KeyCode, today: NaiveDate) -> bool {
        match code {
            KeyCode::Left | KeyCode::Char('[') => self.step(-1, today),
            KeyCode::Right | KeyCode::Char(']') => self.step(1, today),
            KeyCode::Home => self.go(self.scope, today, today),
            KeyCode::Char('x') => {
                self.money = !self.money;
                self.replay();
                true
            }
            KeyCode::Char(' ') => {
                self.replay();
                true
            }
            _ => match Range::from_key(code) {
                Some(r) => self.pick(Span::from_range(r), today),
                None => false,
            },
        }
    }

    fn pick(&mut self, scope: Scope, today: NaiveDate) -> bool {
        let day = if scope == self.scope {
            today
        } else {
            self.anchor(today)
        };
        self.go(scope, day, today)
    }

    fn step(&mut self, n: i32, today: NaiveDate) -> bool {
        let a = self.anchor(today);
        match self.scope.and_then(|s| s.step(a, n)) {
            Some(day) => self.go(self.scope, day.min(today), today),
            None => false, // everything has no neighbour
        }
    }

    fn go(&mut self, scope: Scope, day: NaiveDate, today: NaiveDate) -> bool {
        if scope == self.scope && day == self.anchor(today) {
            return false;
        }
        self.open(scope, day);
        true
    }

    /// The tabs and arrows in the header, or a point of the plot to ask about.
    pub fn on_click(&mut self, col: u16, row: u16, today: NaiveDate) -> bool {
        let hit = self
            .hits
            .borrow()
            .iter()
            .find(|(r, _)| r.contains(Position::new(col, row)))
            .copied();
        match hit {
            Some((_, Hit::Scope(s))) => self.pick(s, today),
            Some((_, Hit::Step(n))) => self.step(n, today),
            Some((r, Hit::Plot)) => {
                let at = self.cache.borrow().as_ref().and_then(|c| {
                    let i = usize::from(col - r.x);
                    c.plot.cols.get(i).map(|c| c.end - 1)
                });
                self.cursor = at;
                at.is_some()
            }
            None => false,
        }
    }

    /// Start and end of the range, as days and as time.
    fn bounds(&self, now: DateTime<Utc>, tz: Tz) -> ((NaiveDate, NaiveDate), (i64, i64)) {
        let today = now.with_timezone(&tz).date_naive();
        match self.scope {
            Some(s) => {
                let (a, b) = s.bounds(self.anchor(today));
                let next = b.succ_opt().unwrap_or(b);
                ((a, b), (midnight(a, tz), midnight(next, tz)))
            }
            None => {
                let now = now.timestamp();
                let first = self.buckets.iter().map(|b| b.hour_utc).min();
                let first = first.unwrap_or(now - HOUR).min(now - HOUR);
                ((local(first, tz).0, today), (first, now))
            }
        }
    }

    fn total(&self, now: DateTime<Utc>, tz: Tz) -> f64 {
        plot(&self.buckets, self.bounds(now, tz).1, now.timestamp(), 0).total
    }

    fn cached(&self, now: DateTime<Utc>, tz: Tz, n: usize) -> Rc<Cached> {
        let today = now.with_timezone(&tz).date_naive();
        let minute = now.timestamp().div_euclid(60);
        let key = (minute, tz, self.scope, self.anchor(today), n);
        let mut slot = self.cache.borrow_mut();
        match &*slot {
            Some(c) if c.key == key => Rc::clone(c),
            _ => {
                let (dates, span) = self.bounds(now, tz);
                let days = calendar::days(&self.buckets, now, tz);
                Rc::clone(slot.insert(Rc::new(Cached {
                    key,
                    plot: plot(&self.buckets, span, now.timestamp(), n),
                    sum: calendar::summarize(&days, dates, now, tz),
                })))
            }
        }
    }

    pub fn render(&self, f: &mut Frame, area: Rect, ctx: &FrameCtx) {
        let hits = self.draw(f.buffer_mut(), area, ctx);
        *self.hits.borrow_mut() = hits;
    }

    fn draw(&self, buf: &mut Buffer, area: Rect, ctx: &FrameCtx) -> Vec<(Rect, Hit)> {
        let mut p = P {
            c: Canvas::new(buf, area),
            roles: ctx.theme.roles(),
            origin: (area.x, area.y),
            hits: Vec::new(),
        };
        let (w, h) = (p.c.width(), p.c.height());
        let today = ctx.now.with_timezone(&ctx.tz).date_naive();
        let rate = ctx.tariff.rate(ctx.price);
        let unit = Unit {
            rate: rate
                .filter(|_| self.money)
                .map(|r| (r, ctx.tariff.currency)),
        };
        self.frame(&mut p, w, h, ctx);
        self.header(&mut p, w, today, rate.is_some(), ctx);

        // The axis labels set the plot's left edge, and they need the total;
        // the total does not depend on the width.
        let (y0, y1) = (5, h - 5); // first row, and the axis
        let full = unit.of(self.total(ctx.now, ctx.tz));
        if full <= 0.0 {
            let msg = if self.unavailable {
                "historial no disponible"
            } else {
                "sin datos en este periodo"
            };
            let role = if self.unavailable {
                Role::Critical
            } else {
                Role::Dim
            };
            p.text((w - len(msg)) / 2, h / 2, msg, role);
            return p.hits;
        }
        let top = full * 1.04;
        let step = tick_step(full, f64::from((y1 - y0) / 4).clamp(2.0, 6.0));
        let ticks: Vec<f64> = (0..)
            .map(|i| f64::from(i) * step)
            .take_while(|v| *v <= top)
            .collect();
        let lw = ticks.iter().map(|v| len(&unit.tick(*v))).max().unwrap_or(1);
        let x0 = 3 + lw; // the axis
        let n = (w - 3 - x0).max(1);
        let c = self.cached(ctx.now, ctx.tz, n as usize);
        let y_of = |v: f64| {
            let k = (v / top).clamp(0.0, 1.0);
            y1 - 1 - (k * f64::from(y1 - 1 - y0)).round() as i32
        };

        // grid and axes
        let (grid, axis) = (p.st(Role::Border), p.st(Role::Off));
        for &v in &ticks {
            let lab = unit.tick(v);
            let y = if v == 0.0 { y1 } else { y_of(v) };
            p.text(x0 - 1 - len(&lab), y, &lab, Role::Dim);
            if v > 0.0 {
                p.c.hline(x0 + 1, x0 + n, y, '┄', grid);
            }
        }
        p.c.vline(x0, y0, y1 - 1, '│', axis);
        p.c.hline(x0 + 1, x0 + n, y1, '─', axis);
        p.c.set(x0, y1, '└', axis);
        self.time_axis(&mut p, &c.plot, (x0 + 1, y1, n), ctx.tz);

        // the line and the dots under it, as far as the drawing has got
        let cols = &c.plot.cols;
        let shown = (self.progress() * cols.len() as f64).floor() as usize;
        let ink = unit.role();
        let heavy = cols.iter().filter_map(|c| c.rate).fold(0.0, f64::max);
        // The line's own colour, sunk into the background: the line stays on top
        // in any theme.
        let fill = Style::default().fg(mix(p.roles.get(ink), p.roles.get(Role::Bg), 0.55));
        // Time without records is filled too, so the shape reads as one, but
        // fainter and in another colour: it is not consumption.
        let gap = gap_role(p.roles, ink);
        // The grey is dark to begin with; the cyan has further to sink.
        let (line, under) = if gap == Role::Off {
            (0.0, 0.2)
        } else {
            (0.15, 0.62)
        };
        let sunk = |k: f64| Style::default().fg(mix(p.roles.get(gap), p.roles.get(Role::Bg), k));
        let (gap_line, gap_fill) = (sunk(line), sunk(under));
        let mut prev = None;
        for (i, col) in cols.iter().take(shown).enumerate() {
            let (x, y) = (x0 + 1 + i as i32, y_of(unit.of(col.total)));
            let Some(r) = col.rate else {
                if col.total > 0.0 {
                    p.c.set(x, y, '·', gap_line);
                    for yy in y + 1..y1 {
                        p.c.set(x, yy, '·', gap_fill);
                    }
                }
                prev = Some(y);
                continue;
            };
            let dot = halftone::DOTS[halftone::level(r / heavy)];
            for yy in y + 1..y1 {
                p.c.set(x, yy, dot, fill);
            }
            let from = prev.unwrap_or(y).max(y);
            for yy in y..=from {
                p.set(x, yy, if yy == y { '●' } else { '│' }, ink);
            }
            prev = Some(y);
        }

        // flags, as the line passes them
        for m in milestones(full) {
            let Some(i) = cols
                .iter()
                .take(shown)
                .position(|c| unit.of(c.total) >= m * (1.0 - 1e-9))
            else {
                continue;
            };
            let (x, y) = (x0 + 1 + i as i32, y_of(unit.of(cols[i].total)));
            // Inside an hour the energy is spread evenly, so the minute is an
            // estimate: to the nearest ten.
            let at = cols[i].end - 1;
            let at = if self.scope == Some(Span::Day) {
                format!("~{}", self.when((at + 300).div_euclid(600) * 600, ctx.tz))
            } else {
                self.when(at, ctx.tz)
            };
            let lab = format!("{} · {at}", unit.text(m));
            let (lx, ly) = (x - 1 - len(&lab), y - 2);
            if lx > x0 && ly >= y0 - 1 {
                p.text(lx, ly, &lab, Role::Warn);
                p.set(x - 1, y - 1, '╲', Role::Warn);
            } else if x + 4 + len(&lab) <= x0 + n {
                // No room on the left: below on the right, over the dots, where
                // a line that only climbs cannot be.
                let ly = (y + 2).min(y1 - 1);
                if ly > y {
                    p.text(x + 2, ly, &format!(" {lab} "), Role::Warn);
                }
                if ly > y + 1 {
                    p.set(x + 1, y + 1, '╲', Role::Warn);
                }
            }
        }

        // the head: where the drawing is, and where the range is now
        if let Some(col) = shown.checked_sub(1).and_then(|i| cols.get(i)) {
            let live = c.plot.end > ctx.now.timestamp() || self.scope.is_none();
            if self.animated() || live {
                p.set(x0 + shown as i32, y_of(unit.of(col.total)), '●', Role::Ok);
            }
        }

        // the counter
        let at = shown.checked_sub(1).and_then(|i| cols.get(i));
        let mut x = 2;
        let now = at.map_or(0.0, |c| unit.of(c.total));
        let value = if self.animated() {
            unit.value(now)
        } else {
            unit.value(full)
        };
        p.text_b(x, 3, &value, ink);
        x += len(&value) + 2;
        match at {
            Some(c) if self.animated() => p.text(x, 3, &self.when(c.end - 1, ctx.tz), Role::Dim),
            _ => {
                // the other unit
                let k = c.plot.total;
                let other = if unit.rate.is_some() {
                    Some(kwh(Some(k)))
                } else {
                    ctx.tariff.money(k, ctx.price)
                };
                if let Some(o) = other {
                    p.text(x, 3, &o, Role::Dim);
                }
            }
        }

        // what a click asked about, or the range in a few facts
        let parts = match self.cursor.and_then(|t| self.point(t, &c.plot, ctx)) {
            Some((i, parts)) => {
                p.set(x0 + 1 + i as i32, y1, '▲', Role::Highlight);
                parts
            }
            None => self.facts(&c.sum, unit),
        };
        let mut x = 2;
        for (k, v) in parts {
            if x + len(&k) + 1 + len(&v) > w - 2 {
                break;
            }
            p.text(x, h - 2, &k, Role::Dim);
            p.text(x + len(&k) + 1, h - 2, &v, Role::Fg);
            x += len(&k) + len(&v) + 4;
        }
        p.hits.push((p.rect(x0 + 1, y0, n, y1 - y0 + 1), Hit::Plot));
        p.hits
    }

    fn frame(&self, p: &mut P, w: i32, h: i32, ctx: &FrameCtx) {
        let border = p.st(Role::Border);
        p.c.boxed(0, 0, w, h, Line::Round, border);
        p.text_b(2, 0, " aegis · gráfica ", Role::Accent);
        let clock = format!(" {} ", super::live::clock(ctx));
        if w - 2 - len(&clock) > 22 {
            p.text(w - 2 - len(&clock), 0, &clock, Role::Dim);
        }
        let back = if self.back.is_empty() {
            "volver"
        } else {
            self.back
        };
        let long = format!(
            " ←→ anterior/siguiente · t w m a periodo · x kWh/{} · espacio repetir · clic detalle · esc {back} ",
            ctx.tariff.currency.symbol()
        );
        let keys = if len(&long) < w - 4 {
            long
        } else {
            format!(" ←→ · t w m a · x · espacio · esc {back} ")
        };
        if len(&keys) < w - 4 {
            p.text(2, h - 1, &keys, Role::Dim);
        }
        p.set(0, 2, '├', Role::Border);
        p.c.hline(1, w - 2, 2, '─', border);
        p.set(w - 1, 2, '┤', Role::Border);
    }

    /// `‹ diciembre 2026 ›   Día   Semana   Mes   Todo        kWh · $`
    fn header(&self, p: &mut P, w: i32, today: NaiveDate, priced: bool, ctx: &FrameCtx) {
        let title = match self.scope {
            Some(s) => calendar::sel_label(s, self.anchor(today)),
            None => {
                let first = self.bounds(ctx.now, ctx.tz).0.0;
                format!(
                    "desde {} {} {}",
                    first.day(),
                    es::MONTHS_SHORT[first.month0() as usize],
                    first.year()
                )
            }
        };
        let mut x = 2;
        if self.scope.is_some() {
            p.text(x, 1, "‹", Role::Dim);
            p.hits.push((p.rect(x - 1, 1, 3, 1), Hit::Step(-1)));
            let end = x + 3 + len(&title);
            p.text(end, 1, "›", Role::Dim);
            p.hits.push((p.rect(end - 1, 1, 3, 1), Hit::Step(1)));
            x += 2;
        }
        p.text_b(x, 1, &title, Role::Fg);
        // A fixed place for the tabs: they must not slide as the title changes.
        let mut x = 24;
        for s in SCOPES {
            let lab = scope_label(s);
            if s == self.scope {
                p.text_b(x, 1, lab, Role::Highlight);
            } else {
                p.text(x, 1, lab, Role::Dim);
            }
            p.hits
                .push((p.rect(x - 1, 1, len(lab) + 2, 1), Hit::Scope(s)));
            x += len(lab) + 3;
        }
        let money = self.money && priced;
        let pick = |on: bool| if on { Role::Highlight } else { Role::Dim };
        let symbol = ctx.tariff.currency.symbol();
        let ux = w - 3 - if priced { 6 + len(symbol) } else { 3 };
        if ux > x {
            p.text(ux, 1, "kWh", pick(!money));
            if priced {
                p.text(ux + 4, 1, "·", Role::Off);
                p.text(ux + 6, 1, symbol, pick(money));
            }
        }
    }

    /// Hours under a day, days under a week or month, dates under everything.
    fn time_axis(&self, p: &mut P, plot: &Plot, (x, y, n): (i32, i32, i32), tz: Tz) {
        let span = (plot.end - plot.start).max(1);
        let at = |t: i64| x + ((t - plot.start) as f64 / span as f64 * f64::from(n)) as i32;
        let mut free = x;
        let mut put = |p: &mut P, t: i64, lab: &str| {
            let px = at(t);
            if px >= free && px + len(lab) <= x + n {
                p.set(px, y, '┴', Role::Off);
                p.text(px, y + 1, lab, Role::Dim);
                free = px + len(lab) + 2;
            }
        };
        if self.scope == Some(Span::Day) {
            let every = if n >= 168 {
                1
            } else if n >= 56 {
                3
            } else {
                6
            };
            let mut t = plot.start;
            while t < plot.end {
                let hour = local(t, tz).1;
                if hour.is_multiple_of(every) {
                    put(p, t, &format!("{hour:02}:00"));
                }
                t += HOUR;
            }
            return;
        }
        let first = local(plot.start, tz).0;
        let days = (span / (24 * HOUR)).max(1);
        // Evenly spaced, and as many as fit with two columns between them.
        let room = match self.scope {
            Some(Span::Week) => 8,
            Some(_) => 4,
            None => 10,
        };
        let every = (days * room / i64::from(n) + 1) as usize;
        for d in first.iter_days().step_by(every) {
            let t = midnight(d, tz).max(plot.start);
            if t >= plot.end {
                break;
            }
            let lab = match self.scope {
                Some(Span::Week) => format!("{} {}", es::weekday(d), d.day()),
                Some(_) => d.day().to_string(),
                None if days > 366 => {
                    format!("{} {}", es::MONTHS_SHORT[d.month0() as usize], d.year())
                }
                None => format!("{} {}", d.day(), es::MONTHS_SHORT[d.month0() as usize]),
            };
            put(p, t, &lab);
        }
    }

    /// A moment, as precisely as the range shows it.
    fn when(&self, t: i64, tz: Tz) -> String {
        let (d, h, m) = local(t, tz);
        match self.scope {
            Some(Span::Day) => format!("{h:02}:{m:02}"),
            Some(Span::Week) => format!("{} {h:02}:00", es::weekday(d)),
            _ => es::date_short(d),
        }
    }

    /// The hour (or, over everything, the day) at `t`: its column and facts.
    fn point(&self, t: i64, plot: &Plot, ctx: &FrameCtx) -> Option<(usize, Vec<(String, String)>)> {
        let i = plot.cols.iter().position(|c| c.end > t)?;
        let (d, h, _) = local(t, ctx.tz);
        let today = ctx.now.with_timezone(&ctx.tz).date_naive();
        let (name, k, w) = if self.scope.is_none() {
            let days = calendar::days(&self.buckets, ctx.now, ctx.tz);
            let info = days.get(&d).filter(|_| d <= today);
            (
                es::date_short(d),
                info.map(DayInfo::kwh),
                info.and_then(DayInfo::avg_w),
            )
        } else {
            let b = self
                .buckets
                .iter()
                .find(|b| (b.hour_utc..b.hour_utc + HOUR).contains(&t));
            let uj = |b: &Bucket| (b.cpu_uj + b.gpu_uj) as f64;
            let covered = |b: &Bucket| b.cpu_covered_s.max(b.gpu_covered_s);
            let b = b.filter(|b| covered(b) > 0);
            (
                format!("{} {h:02}:00", es::date_short(d)),
                b.map(|b| uj(b) / UJ_PER_KWH),
                b.map(|b| uj(b) / 1e6 / f64::from(covered(b))),
            )
        };
        let Some(k) = k else {
            return Some((i, vec![(name, "sin datos".into())]));
        };
        let mut v = vec![(name, kwh(Some(k)))];
        if let Some(m) = ctx.tariff.money(k, ctx.price) {
            v.push(("Costo".into(), m));
        }
        v.push(("Pot. media".into(), watts(w)));
        Some((i, v))
    }

    fn facts(&self, s: &Summary, unit: Unit) -> Vec<(String, String)> {
        let energy = |k: Option<f64>| k.map_or("—".into(), |k| unit.value(unit.of(k)));
        let mut v = Vec::new();
        let day = self.scope == Some(Span::Day);
        if !day {
            v.push(("Por día".to_string(), energy(s.per_day_kwh())));
            if let Some((d, k)) = s.high {
                let t = format!("{} · {}", es::date_short(d), energy(Some(k)));
                v.push(("Mayor".into(), t));
            }
        }
        if let Some((d, h, k)) = s.peak {
            let t = format!("{h:02}:00 · {}", energy(Some(k)));
            let t = if day {
                t
            } else {
                format!("{} {t}", es::date_short(d))
            };
            v.push(("Hora pico".into(), t));
        }
        v.push(("Pot. media".into(), watts(s.avg_w())));
        if let Some(c) = s.coverage() {
            v.push(("Medido".into(), format!("{:.0} % del tiempo", c * 100.0)));
        }
        v
    }
}

/// The colour of time without records: one the line does not have. Cyan next
/// to energy, unless the desktop theme made energy blue; grey otherwise.
fn gap_role(roles: Roles, ink: Role) -> Role {
    if ink == Role::Accent && apart(roles.get(ink), roles.get(Role::Info)) > 0.25 {
        Role::Info
    } else {
        Role::Off
    }
}

/// kWh, or money at `rate`.
#[derive(Clone, Copy)]
struct Unit {
    rate: Option<(f64, &'static Currency)>,
}

impl Unit {
    fn of(self, kwh: f64) -> f64 {
        kwh * self.rate.map_or(1.0, |r| r.0)
    }

    /// Energy is the accent everywhere; money gets its own colour, so the two
    /// charts are never mistaken for each other.
    fn role(self) -> Role {
        match self.rate {
            Some(_) => Role::Highlight,
            None => Role::Accent,
        }
    }

    fn tick(self, v: f64) -> String {
        match self.rate {
            Some((_, money)) => money.round(v),
            None => round_text(v),
        }
    }

    /// A round number, with its unit.
    fn text(self, v: f64) -> String {
        match self.rate {
            Some(_) => self.tick(v),
            None => format!("{} kWh", round_text(v)),
        }
    }

    /// A measured number, with its unit.
    fn value(self, v: f64) -> String {
        match self.rate {
            Some((_, money)) => money.amount(v),
            None => kwh(Some(v)),
        }
    }
}

struct P<'a> {
    c: Canvas<'a>,
    roles: Roles,
    origin: (u16, u16),
    hits: Vec<(Rect, Hit)>,
}

impl P<'_> {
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
    fn set(&mut self, x: i32, y: i32, ch: char, r: Role) {
        let st = self.st(r);
        self.c.set(x, y, ch, st);
    }
    fn rect(&self, x: i32, y: i32, w: i32, h: i32) -> Rect {
        let u = |v: i32| v.max(0) as u16;
        Rect::new(self.origin.0 + u(x), self.origin.1 + u(y), u(w), u(h))
    }
}

fn len(s: &str) -> i32 {
    s.chars().count() as i32
}

/// Local date, hour and minute.
fn local(t: i64, tz: Tz) -> (NaiveDate, u32, u32) {
    tz.timestamp_opt(t, 0)
        .earliest()
        .map_or((NaiveDate::MIN, 0, 0), |d| {
            (d.date_naive(), d.hour(), d.minute())
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::palette::FIXED;

    #[test]
    fn gaps_never_take_the_colour_of_the_line() {
        assert_eq!(gap_role(FIXED, Role::Accent), Role::Info);
        assert_eq!(gap_role(FIXED, Role::Highlight), Role::Off);
        let mut blue = FIXED;
        blue.set(Role::Accent, FIXED.get(Role::Info));
        assert_eq!(gap_role(blue, Role::Accent), Role::Off);
    }
}
