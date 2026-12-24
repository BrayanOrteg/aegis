//! Calendar screen, after ascii-magic's `calendar-month`: the month as a grid
//! of days (Monday first), each with its energy (or money with `x`) and a dot
//! sized against the month's heaviest day; a selection of one day, its week or
//! the whole month; and a side panel with what that selection used.
//!
//! Only the cat asleep under the side panel (`ui::cat`) moves, and only where
//! there is room for it. The fold is grouped once a minute, not once a frame:
//! it grows by 8760 hours a year.

use super::panel::{kwh, watts};
use super::stats::{self, midnight};
use crate::app::{FrameCtx, ModuleEvent};
use crate::data::bucket::{Bucket, day_expected_s, day_of_hour};
use crate::screen::Range;
use crate::theme::{Role, Roles};
use crate::ui::cat;
use crate::ui::es;
use crate::ui::halftone;
use crate::ui::kit::{Canvas, Line};
use chrono::{DateTime, Datelike, Days, Months, NaiveDate, TimeZone, Timelike, Utc};
use chrono_tz::Tz;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

/// Smallest terminal the calendar draws in: seven 7-column cells and six
/// 2-row weeks under a two-row header.
pub const MIN_W: u16 = 60;
pub const MIN_H: u16 = 20;
/// From this width the side panel sits next to the grid; below it a summary
/// line under the grid takes its place.
const SIDE_W: i32 = 84;
const UJ_PER_KWH: f64 = 3.6e12;

/// What is selected around the anchor day.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Span {
    #[default]
    Day,
    Week,
    Month,
}

impl Span {
    pub const ALL: [Span; 3] = [Span::Day, Span::Week, Span::Month];

    pub fn label(self) -> &'static str {
        match self {
            Span::Day => "Día",
            Span::Week => "Semana",
            Span::Month => "Mes",
        }
    }

    /// The panel's ranges: `t w m`. `All` is not a calendar selection.
    pub fn from_range(r: Range) -> Option<Span> {
        match r {
            Range::Today => Some(Span::Day),
            Range::Week => Some(Span::Week),
            Range::Month => Some(Span::Month),
            Range::All => None,
        }
    }

    fn from_char(c: char) -> Option<Span> {
        match c {
            't' => Some(Span::Day),
            'w' => Some(Span::Week),
            'm' => Some(Span::Month),
            _ => None,
        }
    }

    /// `a` moved by `n` selections: days, weeks or months.
    pub fn step(self, a: NaiveDate, n: i32) -> Option<NaiveDate> {
        let k = n.unsigned_abs();
        let days = |d: u32| {
            let d = Days::new(u64::from(d) * u64::from(k));
            if n < 0 {
                a.checked_sub_days(d)
            } else {
                a.checked_add_days(d)
            }
        };
        match self {
            Span::Day => days(1),
            Span::Week => days(7),
            Span::Month if n < 0 => a.checked_sub_months(Months::new(k)),
            Span::Month => a.checked_add_months(Months::new(k)),
        }
    }

    /// First and last day of the selection around `a`.
    pub fn bounds(self, a: NaiveDate) -> (NaiveDate, NaiveDate) {
        match self {
            Span::Day => (a, a),
            Span::Week => {
                let mon = a - Days::new(u64::from(a.weekday().num_days_from_monday()));
                (mon, mon + Days::new(6))
            }
            Span::Month => {
                let first = a.with_day(1).unwrap_or(a);
                let last = first
                    .checked_add_months(Months::new(1))
                    .and_then(|n| n.pred_opt())
                    .unwrap_or(first);
                (first, last)
            }
        }
    }
}

/// What a key or click asks of the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Go {
    None,
    Redraw,
    /// Open the chart for the selection (Enter, double click).
    Chart,
}

/// One local day from the hourly fold.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DayInfo {
    pub date: NaiveDate,
    pub cpu_uj: u64,
    pub gpu_uj: u64,
    /// Seconds measured (the better of the two parts).
    pub covered_s: u32,
    /// Seconds the day has (DST-honest); today: seconds so far.
    pub expected_s: u32,
    /// The local hour (0–23) that used the most energy, and its kWh.
    pub peak: Option<(u32, f64)>,
}

impl DayInfo {
    pub fn kwh(&self) -> f64 {
        (self.cpu_uj + self.gpu_uj) as f64 / UJ_PER_KWH
    }

    /// Mean watts over the seconds measured.
    pub fn avg_w(&self) -> Option<f64> {
        (self.covered_s > 0)
            .then(|| (self.cpu_uj + self.gpu_uj) as f64 / 1e6 / f64::from(self.covered_s))
    }
}

/// The days with records up to today, keyed by local date.
pub fn days(hourly: &[Bucket], now: DateTime<Utc>, tz: Tz) -> BTreeMap<NaiveDate, DayInfo> {
    let today = now.with_timezone(&tz).date_naive();
    let mut map: BTreeMap<NaiveDate, DayInfo> = BTreeMap::new();
    for b in hourly {
        let d = day_of_hour(b.hour_utc, tz);
        if d > today {
            continue;
        }
        let e = map.entry(d).or_insert_with(|| DayInfo {
            date: d,
            cpu_uj: 0,
            gpu_uj: 0,
            covered_s: 0,
            expected_s: expected(d, today, now, tz),
            peak: None,
        });
        e.cpu_uj += b.cpu_uj;
        e.gpu_uj += b.gpu_uj;
        e.covered_s += b.cpu_covered_s.max(b.gpu_covered_s);
        let k = (b.cpu_uj + b.gpu_uj) as f64 / UJ_PER_KWH;
        let hour = tz
            .timestamp_opt(b.hour_utc, 0)
            .earliest()
            .map_or(0, |t| t.hour());
        if k > 0.0 && e.peak.is_none_or(|(_, p)| k > p) {
            e.peak = Some((hour, k));
        }
    }
    map
}

fn expected(d: NaiveDate, today: NaiveDate, now: DateTime<Utc>, tz: Tz) -> u32 {
    if d == today {
        u32::try_from((now.timestamp() - midnight(today, tz)).max(0)).unwrap_or(0)
    } else {
        day_expected_s(d, tz)
    }
}

/// A selection's numbers: the days in it up to today.
#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub cpu_uj: u64,
    pub gpu_uj: u64,
    pub covered_s: u64,
    pub expected_s: u64,
    /// Every day of the selection, future ones included as `None`.
    pub per_day: Vec<(NaiveDate, Option<f64>)>,
    pub with_data: usize,
    pub low: Option<(NaiveDate, f64)>,
    pub high: Option<(NaiveDate, f64)>,
    /// The heaviest hour: day, local hour, kWh.
    pub peak: Option<(NaiveDate, u32, f64)>,
    /// Today's kWh when today is in the selection: a day not over yet.
    pub partial: Option<f64>,
}

impl Summary {
    pub fn kwh(&self) -> Option<f64> {
        (self.with_data > 0).then(|| (self.cpu_uj + self.gpu_uj) as f64 / UJ_PER_KWH)
    }

    /// Mean kWh of the days with data, leaving out today (not over yet)
    /// when there are finished days to go by.
    pub fn per_day_kwh(&self) -> Option<f64> {
        let k = self.kwh()?;
        match self.partial {
            Some(t) if self.with_data > 1 => Some((k - t) / (self.with_data - 1) as f64),
            _ => Some(k / self.with_data as f64),
        }
    }

    /// CPU's share of the energy, 0–1.
    pub fn cpu_share(&self) -> Option<f64> {
        let t = self.cpu_uj + self.gpu_uj;
        (t > 0).then(|| self.cpu_uj as f64 / t as f64)
    }

    pub fn avg_w(&self) -> Option<f64> {
        (self.covered_s > 0)
            .then(|| (self.cpu_uj + self.gpu_uj) as f64 / 1e6 / self.covered_s as f64)
    }

    pub fn coverage(&self) -> Option<f64> {
        (self.expected_s > 0)
            .then(|| (self.covered_s as f64 / self.expected_s as f64).clamp(0.0, 1.0))
    }
}

pub fn summarize(
    days: &BTreeMap<NaiveDate, DayInfo>,
    (from, to): (NaiveDate, NaiveDate),
    now: DateTime<Utc>,
    tz: Tz,
) -> Summary {
    let today = now.with_timezone(&tz).date_naive();
    let mut s = Summary {
        from,
        to,
        cpu_uj: 0,
        gpu_uj: 0,
        covered_s: 0,
        expected_s: 0,
        per_day: Vec::new(),
        with_data: 0,
        low: None,
        high: None,
        peak: None,
        partial: None,
    };
    let mut d = from;
    while d <= to {
        let info = days.get(&d).filter(|_| d <= today);
        s.per_day.push((d, info.map(DayInfo::kwh)));
        if d <= today {
            s.expected_s +=
                u64::from(info.map_or_else(|| expected(d, today, now, tz), |i| i.expected_s));
        }
        if let Some(i) = info {
            let k = i.kwh();
            s.cpu_uj += i.cpu_uj;
            s.gpu_uj += i.gpu_uj;
            s.covered_s += u64::from(i.covered_s);
            s.with_data += 1;
            if d == today {
                s.partial = Some(k);
            }
            // Today is not over: it is never the lightest day yet.
            if d < today && s.low.is_none_or(|(_, l)| k < l) {
                s.low = Some((d, k));
            }
            if s.high.is_none_or(|(_, h)| k > h) {
                s.high = Some((d, k));
            }
            if let Some((h, pk)) = i.peak
                && s.peak.is_none_or(|(_, _, p)| pk > p)
            {
                s.peak = Some((d, h, pk));
            }
        }
        let Some(n) = d.succ_opt() else { break };
        d = n;
    }
    s
}

#[derive(Default)]
pub struct Calendar {
    buckets: Vec<Bucket>,
    unavailable: bool,
    span: Span,
    /// The selected day; `None` = today.
    anchor: Option<NaiveDate>,
    /// `x`: money instead of kWh in the cells (when there is a tariff).
    pub money: bool,
    /// Day cells from the last render.
    hits: RefCell<Vec<(Rect, NaiveDate)>>,
    /// Seconds on the animation clock.
    t: f64,
    /// Whether the last render had room for the cat.
    cat: Cell<bool>,
    /// The fold grouped by day, for one minute of one zone.
    folded: RefCell<Option<Rc<Folded>>>,
}

/// What every frame needs from the fold.
struct Folded {
    minute: i64,
    tz: Tz,
    days: BTreeMap<NaiveDate, DayInfo>,
    totals: stats::Totals,
}

/// Whether `code` is one of the calendar's keys (`on_key`).
pub fn uses(code: KeyCode) -> bool {
    match code {
        KeyCode::Char(c) => matches!(c, '[' | ']' | 'x') || Span::from_char(c).is_some(),
        KeyCode::PageUp | KeyCode::PageDown | KeyCode::Home | KeyCode::Enter => true,
        KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down => true,
        _ => false,
    }
}

impl Calendar {
    pub fn span(&self) -> Span {
        self.span
    }

    /// The selected day, never past today.
    pub fn anchor(&self, today: NaiveDate) -> NaiveDate {
        self.anchor.unwrap_or(today).min(today)
    }

    /// Select `span` around `day`: today from the panel, or wherever the
    /// chart was left.
    pub fn open(&mut self, span: Span, day: NaiveDate) {
        self.span = span;
        self.anchor = Some(day);
    }

    /// Whether anything on screen moves, as of the last render.
    pub fn animated(&self) -> bool {
        self.cat.get()
    }

    pub fn animate(&mut self, t: f64) {
        self.t = t;
    }

    fn folded(&self, now: DateTime<Utc>, tz: Tz) -> Rc<Folded> {
        let minute = now.timestamp().div_euclid(60);
        let mut slot = self.folded.borrow_mut();
        match &*slot {
            Some(f) if f.minute == minute && f.tz == tz => Rc::clone(f),
            _ => Rc::clone(slot.insert(Rc::new(Folded {
                minute,
                tz,
                days: days(&self.buckets, now, tz),
                totals: stats::totals(&self.buckets, now, tz),
            }))),
        }
    }

    pub fn apply(&mut self, ev: ModuleEvent) -> bool {
        match ev {
            ModuleEvent::Buckets(b) => {
                self.buckets = b;
                self.folded.take();
                self.unavailable = false;
                true
            }
            ModuleEvent::HistoryUnavailable => {
                self.buckets.clear();
                self.folded.take();
                self.unavailable = true;
                true
            }
            _ => false,
        }
    }

    /// Arrows move the selection by its own size (a day, a week, a month);
    /// `↑ ↓` jump a week; `[ ]` a month; `t w m` change the span, and the
    /// span's own key again goes back to today.
    pub fn on_key(&mut self, code: KeyCode, today: NaiveDate) -> Go {
        let a = self.anchor(today);
        let next = match (code, self.span) {
            (KeyCode::Char('[') | KeyCode::PageUp, _) => Span::Month.step(a, -1),
            (KeyCode::Char(']') | KeyCode::PageDown, _) => Span::Month.step(a, 1),
            (KeyCode::Up, Span::Day) => Span::Week.step(a, -1),
            (KeyCode::Down, Span::Day) => Span::Week.step(a, 1),
            (KeyCode::Left | KeyCode::Up, s) => s.step(a, -1),
            (KeyCode::Right | KeyCode::Down, s) => s.step(a, 1),
            (KeyCode::Home, _) => Some(today),
            (KeyCode::Char(c), _) if Span::from_char(c).is_some() => {
                let s = Span::from_char(c).unwrap_or_default();
                if s == self.span {
                    Some(today)
                } else {
                    self.span = s;
                    return Go::Redraw;
                }
            }
            (KeyCode::Char('x'), _) => {
                self.money = !self.money;
                return Go::Redraw;
            }
            (KeyCode::Enter, _) => return Go::Chart,
            _ => return Go::None,
        };
        match next.map(|n| n.min(today)) {
            Some(n) if n != a => {
                self.anchor = Some(n);
                Go::Redraw
            }
            _ => Go::None,
        }
    }

    /// A click selects the day under it (keeping the span); a double click
    /// opens its chart. Days to come are not selectable.
    pub fn on_click(&mut self, col: u16, row: u16, double: bool, today: NaiveDate) -> Go {
        let hit = self
            .hits
            .borrow()
            .iter()
            .find(|(r, _)| r.contains(Position::new(col, row)))
            .map(|&(_, d)| d);
        match hit {
            Some(d) if d <= today => {
                self.anchor = Some(d);
                if double { Go::Chart } else { Go::Redraw }
            }
            _ => Go::None,
        }
    }

    pub fn render(&self, f: &mut Frame, area: Rect, ctx: &FrameCtx) {
        let hits = draw(f.buffer_mut(), area, self, ctx);
        *self.hits.borrow_mut() = hits;
    }
}

// ── drawing ─────────────────────────────────────────────────────────────

struct P<'a> {
    c: Canvas<'a>,
    roles: Roles,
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
}

fn len(s: &str) -> i32 {
    s.chars().count() as i32
}

/// `1.23`, `12.3`, `123`: kWh without the unit, for a cell.
fn kwh_short(k: f64) -> String {
    if k >= 100.0 {
        format!("{k:.0}")
    } else if k >= 10.0 {
        format!("{k:.1}")
    } else {
        format!("{k:.2}")
    }
}

fn draw(buf: &mut Buffer, area: Rect, cal: &Calendar, ctx: &FrameCtx) -> Vec<(Rect, NaiveDate)> {
    let mut hits = Vec::new();
    let today = ctx.now.with_timezone(&ctx.tz).date_naive();
    let anchor = cal.anchor(today);
    let span = cal.span;
    let folded = cal.folded(ctx.now, ctx.tz);
    let info = &folded.days;
    let rate = ctx.tariff.rate(ctx.price).is_some();
    let money = cal.money && rate;
    let mut p = P {
        c: Canvas::new(buf, area),
        roles: ctx.theme.roles(),
    };
    let (w, h) = (p.c.width(), p.c.height());

    // frame
    let border = p.st(Role::Border);
    p.c.boxed(0, 0, w, h, Line::Round, border);
    p.text_b(2, 0, " aegis · calendario ", Role::Accent);
    let clock = format!(" {} ", super::live::clock(ctx));
    if w - 2 - len(&clock) > 26 {
        p.text(w - 2 - len(&clock), 0, &clock, Role::Dim);
    }

    // header: month, span tabs, unit
    let title = es::month_year(anchor);
    p.text(2, 1, "‹", Role::Dim);
    p.text_b(4, 1, &title, Role::Fg);
    p.text(5 + len(&title), 1, "›", Role::Dim);
    let mut x = 9 + len(&title);
    for s in Span::ALL {
        if s == span {
            p.text_b(x, 1, s.label(), Role::Highlight);
        } else {
            p.text(x, 1, s.label(), Role::Dim);
        }
        x += len(s.label()) + 3;
    }
    let symbol = ctx.tariff.currency.symbol();
    let ux = w - 3 - if rate { 8 + len(symbol) } else { 3 };
    if ux > x {
        p.text(
            ux,
            1,
            "kWh",
            if money { Role::Dim } else { Role::Highlight },
        );
        if rate {
            p.text(ux + 4, 1, "·", Role::Off);
            p.text(
                ux + 6,
                1,
                symbol,
                if money { Role::Highlight } else { Role::Dim },
            );
        }
    }
    p.set(0, 2, '├', Role::Border);
    let rule = p.st(Role::Border);
    p.c.hline(1, w - 2, 2, '─', rule);
    p.set(w - 1, 2, '┤', Role::Border);

    // grid geometry
    let side = w >= SIDE_W;
    let first = anchor.with_day(1).unwrap_or(anchor);
    let offset = i64::from(first.weekday().num_days_from_monday());
    let (_, last) = Span::Month.bounds(anchor);
    let rows = ((offset + i64::from(last.day()) + 6) / 7) as i32;
    let side_w = if side {
        ((f64::from(w - 4) * 0.32) as i32).clamp(30, 46)
    } else {
        0
    };
    let grid_room = if side { w - 4 - side_w - 3 } else { w - 4 };
    let cw = ((grid_room - 1) / 7).clamp(7, 18);
    let gx = if side {
        2
    } else {
        2 + (grid_room - 7 * cw - 1).max(0) / 2
    };
    let gy = 4;
    let bottom = if side { h - 2 } else { h - 3 };
    let ch = ((bottom - gy) / rows).clamp(2, 6);
    let gw = 7 * cw;

    for (i, name) in es::DAYS_COL.iter().enumerate() {
        let i = i as i32;
        p.text(
            gx + i * cw + (cw - 2) / 2,
            3,
            name,
            if i > 4 { Role::Off } else { Role::Dim },
        );
    }
    // grid lines
    for r in 0..=rows {
        for c in 0..=7 {
            let (top, bot, left, right) = (r == 0, r == rows, c == 0, c == 7);
            let j = match (top, bot, left, right) {
                (true, _, true, _) => '┌',
                (true, _, _, true) => '┐',
                (_, true, true, _) => '└',
                (_, true, _, true) => '┘',
                (true, ..) => '┬',
                (_, true, ..) => '┴',
                (_, _, true, _) => '├',
                (_, _, _, true) => '┤',
                _ => '┼',
            };
            let (x0, y0) = (gx + c * cw, gy + r * ch);
            p.set(x0, y0, j, Role::Border);
            if c < 7 {
                p.c.hline(x0 + 1, x0 + cw - 1, y0, '─', rule);
            }
            if r < rows {
                p.c.vline(x0, y0 + 1, y0 + ch - 1, '│', rule);
            }
        }
    }

    // cells
    let max = info
        .range(first..=last)
        .map(|(_, d)| d.kwh())
        .fold(0.0, f64::max);
    for r in 0..rows {
        for c in 0..7 {
            let i = i64::from(r * 7 + c) - offset;
            let date = if i >= 0 {
                first.checked_add_days(Days::new(i as u64))
            } else {
                first.checked_sub_days(Days::new(i.unsigned_abs()))
            };
            let Some(date) = date else { continue };
            let (x0, y0) = (gx + c * cw, gy + r * ch);
            hits.push((
                Rect::new(
                    area.x + x0 as u16,
                    area.y + y0 as u16,
                    (cw + 1) as u16,
                    (ch + 1) as u16,
                ),
                date,
            ));
            let cell = DayCell {
                date,
                in_month: date.month() == first.month(),
                today,
                selected: span == Span::Day && date == anchor,
                kwh: info.get(&date).map(DayInfo::kwh),
                avg_w: info.get(&date).and_then(DayInfo::avg_w),
                max,
            };
            cell.draw(&mut p, x0, y0, cw, ch, money.then_some(ctx));
        }
    }

    // selection
    let hl = p.st(Role::Highlight);
    match span {
        Span::Day => {
            let i = offset + i64::from(anchor.day()) - 1;
            let (r, c) = ((i / 7) as i32, (i % 7) as i32);
            p.c.boxed(gx + c * cw, gy + r * ch, cw + 1, ch + 1, Line::Heavy, hl);
        }
        Span::Week => {
            let r = ((offset + i64::from(anchor.day()) - 1) / 7) as i32;
            p.c.boxed(gx, gy + r * ch, gw + 1, ch + 1, Line::Heavy, hl);
        }
        Span::Month => p.c.boxed(gx, gy, gw + 1, rows * ch + 1, Line::Heavy, hl),
    }

    // what the selection used
    let sum = summarize(info, span.bounds(anchor), ctx.now, ctx.tz);
    cal.cat.set(false);
    if side {
        let sep = gx + gw + 2;
        p.set(sep, 2, '┬', Role::Border);
        p.c.vline(sep, 3, h - 2, '│', rule);
        p.set(sep, h - 1, '┴', Role::Border);
        let side = Side {
            x: sep + 2,
            w: w - 3 - (sep + 2),
            bottom: h - 2,
        };
        let end = side.draw(&mut p, span, anchor, today, &sum, &folded.totals, ctx);
        // One empty row between the facts and the cat's corner.
        let room = (side.x, end + 1, side.w, side.bottom - end);
        cal.cat.set(cat::draw(&mut p.c, room, cal.t, p.roles));
    } else {
        let mut parts = vec![sel_label(span, anchor), kwh(sum.kwh())];
        if let Some(m) = sum.kwh().and_then(|k| ctx.tariff.money(k, ctx.price)) {
            parts.push(m);
        }
        if let Some(c) = sum.coverage() {
            parts.push(format!("medido {:.0} %", c * 100.0));
        }
        let line = parts.join(" · ");
        p.text(2, h - 2, &line, Role::Fg);
    }
    if cal.unavailable {
        p.text(2, h - 2, " historial no disponible ", Role::Critical);
    }
    let keys = if w >= 104 {
        format!(
            " ←→↑↓ mover · [ ] mes · t w m vista · x kWh/{symbol} · ⏎ gráfica · a todo · esc panel "
        )
    } else {
        " ←→↑↓ [ ] · t w m · x · ⏎ · esc ".into()
    };
    if len(&keys) < w - 4 {
        p.text(2, h - 1, &keys, Role::Dim);
    }
    hits
}

/// `5 dic` of `sáb 5 dic`.
fn no_weekday(date: &str) -> &str {
    date.split_once(' ').map_or(date, |(_, day)| day)
}

/// `sáb 5 dic`, `30 nov – 6 dic`, `diciembre 2026`.
pub(crate) fn sel_label(span: Span, a: NaiveDate) -> String {
    match span {
        Span::Day => es::date_short(a),
        Span::Week => {
            let (f, t) = span.bounds(a);
            format!(
                "{} {} – {} {}",
                f.day(),
                es::MONTHS_SHORT[f.month0() as usize],
                t.day(),
                es::MONTHS_SHORT[t.month0() as usize]
            )
        }
        Span::Month => es::month_year(a),
    }
}

struct DayCell {
    date: NaiveDate,
    in_month: bool,
    today: NaiveDate,
    selected: bool,
    kwh: Option<f64>,
    avg_w: Option<f64>,
    max: f64,
}

impl DayCell {
    /// Row 1: number (and `●` today), the month-relative dot on the right.
    /// Row 2: kWh or money. Tall cells: mean watts on row 3, and on the last
    /// row a bar against the month's heaviest day.
    fn draw(&self, p: &mut P, x0: i32, y0: i32, cw: i32, ch: i32, money: Option<&FrameCtx>) {
        let rows = ch - 1;
        let is_today = self.date == self.today;
        let future = self.date > self.today;
        let num = self.date.day().to_string();
        let weekend = self.date.weekday().num_days_from_monday() > 4;
        if !self.in_month {
            p.text(x0 + 2, y0 + 1, &num, Role::Off);
            return;
        }
        if is_today {
            p.set(x0 + 1, y0 + 1, '●', Role::Warn);
            p.text_b(x0 + 2, y0 + 1, &num, Role::Warn);
        } else if self.selected {
            p.text_b(x0 + 2, y0 + 1, &num, Role::Fg);
        } else {
            let r = if future || weekend {
                Role::Off
            } else {
                Role::Dim
            };
            p.text(x0 + 2, y0 + 1, &num, r);
        }
        if future {
            return;
        }
        let share = match self.kwh {
            Some(k) if self.max > 0.0 => (k / self.max).clamp(0.0, 1.0),
            _ => 0.0,
        };
        if self.kwh.is_some_and(|k| k > 0.0) {
            let dot = halftone::DOTS[halftone::level(share)];
            p.set(
                x0 + cw - 2,
                y0 + 1,
                dot,
                if is_today { Role::Warn } else { Role::Accent },
            );
        }
        if rows >= 2 {
            let room = cw - 3;
            let (text, role) = match self.kwh {
                None => ("—".to_string(), Role::Off),
                Some(k) => match money.and_then(|ctx| ctx.tariff.money(k, ctx.price)) {
                    Some(m) => (m, Role::Fg),
                    None => {
                        let s = kwh_short(k);
                        if len(&s) + 4 <= room {
                            (format!("{s} kWh"), Role::Fg)
                        } else {
                            (s, Role::Fg)
                        }
                    }
                },
            };
            if len(&text) <= room {
                p.text(x0 + 2, y0 + 2, &text, role);
            }
        }
        if rows >= 4
            && let Some(a) = self.avg_w
        {
            let t = watts(Some(a));
            if len(&t) <= cw - 3 {
                p.text(x0 + 2, y0 + 3, &t, Role::Dim);
            }
        }
        if rows >= 3 && self.kwh.is_some() {
            let by = y0 + rows;
            let n = cw - 3;
            let v = share * f64::from(n);
            for k in 0..n {
                let frac = (v - f64::from(k)).clamp(0.0, 1.0);
                let ch = if frac >= 1.0 {
                    '●'
                } else {
                    halftone::dot(frac)
                };
                if ch != ' ' {
                    p.set(x0 + 2 + k, by, ch, Role::ChartFill);
                }
            }
        }
    }
}

struct Side {
    x: i32,
    w: i32,
    bottom: i32,
}

impl Side {
    /// Returns the first row left free.
    #[allow(clippy::too_many_arguments)]
    fn draw(
        &self,
        p: &mut P,
        span: Span,
        a: NaiveDate,
        today: NaiveDate,
        sum: &Summary,
        totals: &stats::Totals,
        ctx: &FrameCtx,
    ) -> i32 {
        let x = self.x;
        let mut y = 3;
        let title = match span {
            Span::Day => es::date_long(a),
            _ => sel_label(span, a),
        };
        p.text_b(x, y, &title, Role::Fg);
        y += 1;
        let sub = match span {
            Span::Day => es::ago(a, today),
            Span::Week if sum.from <= today && today <= sum.to => "esta semana".into(),
            Span::Month if sum.from <= today && today <= sum.to => "este mes".into(),
            _ => format!(
                "{} {} con datos",
                sum.with_data,
                if sum.with_data == 1 { "día" } else { "días" }
            ),
        };
        p.text(
            x,
            y,
            &sub,
            if a == today && span == Span::Day {
                Role::Warn
            } else {
                Role::Dim
            },
        );
        y += 2;

        let Some(k) = sum.kwh() else {
            p.text(
                x,
                y,
                if a == today {
                    "aún sin datos hoy"
                } else {
                    "sin datos"
                },
                Role::Off,
            );
            return y + 1;
        };
        let lw = 13;
        let kv = |p: &mut P, y: &mut i32, label: &str, value: &str, role: Role, bold: bool| {
            if *y > self.bottom {
                return;
            }
            p.text(x, *y, label, Role::Dim);
            if bold {
                p.text_b(x + lw, *y, value, role);
            } else {
                p.text(x + lw, *y, value, role);
            }
            *y += 1;
        };
        // the longest that fits beside its label: nothing loses its end
        let room = self.w - lw;
        let fits = |ways: [String; 3]| {
            let last = ways[2].clone();
            ways.into_iter().find(|s| len(s) <= room).unwrap_or(last)
        };
        kv(p, &mut y, "Energía", &kwh(Some(k)), Role::Fg, true);
        if let Some(m) = ctx.tariff.money(k, ctx.price) {
            kv(p, &mut y, "Costo", &m, Role::Fg, true);
        }
        let day_k = match span {
            Span::Day if a == today => None, // not over yet: no fair comparison
            Span::Day => Some(k),
            _ => sum.per_day_kwh(),
        };
        if span != Span::Day
            && let Some(d) = day_k
        {
            kv(p, &mut y, "Por día", &kwh(Some(d)), Role::Fg, false);
        }
        if let (Some(d), Some(avg)) = (day_k, totals.avg_day.filter(|v| *v > 0.0)) {
            let pct = (d / avg - 1.0) * 100.0;
            let (txt, role) = if pct > 10.0 {
                (format!("+{pct:.0} % ▲"), Role::Warn)
            } else if pct < -10.0 {
                (format!("{pct:.0} % ▼"), Role::Ok)
            } else {
                (format!("{pct:+.0} % ≈"), Role::Dim)
            };
            kv(p, &mut y, "vs promedio", &txt, role, false);
        } else if span == Span::Day
            && a == today
            && let Some(avg) = totals.avg_day
        {
            let v = format!("{} / día", kwh(Some(avg)));
            kv(p, &mut y, "Tu promedio", &v, Role::Dim, false);
        }
        if span == Span::Month
            && sum.from <= today
            && today <= sum.to
            && let Some(pr) = totals.projection
        {
            let mut v = kwh(Some(pr));
            if let Some(m) = ctx.tariff.money(pr, ctx.price) {
                v = fits([format!("{v} · {m}"), format!("{v} {m}"), v]);
            }
            kv(p, &mut y, "Proyección", &v, Role::Highlight, false);
        }
        y += 1;

        // CPU / GPU
        if let Some(cs) = sum.cpu_share() {
            for (name, s, role) in [("CPU", cs, Role::Accent), ("GPU", 1.0 - cs, Role::Info)] {
                if y > self.bottom {
                    return y;
                }
                p.text(x, y, name, Role::Dim);
                share_bar(p, x + 5, y, self.w - 5, s, role);
                y += 1;
            }
            y += 1;
        }

        match span {
            Span::Day => {
                if let Some((_, hr, pk)) = sum.peak {
                    let v = format!("{hr:02}:00 · {}", kwh(Some(pk)));
                    kv(p, &mut y, "Hora pico", &v, Role::Fg, false);
                }
            }
            Span::Week => {
                let max = sum.per_day.iter().filter_map(|d| d.1).fold(0.0, f64::max);
                for &(d, v) in &sum.per_day {
                    if y > self.bottom {
                        return y;
                    }
                    let lab = format!("{} {:>2}", es::weekday(d), d.day());
                    let r = if d == today { Role::Warn } else { Role::Dim };
                    p.text(x, y, &lab, r);
                    let bw = (self.w - 7 - 7).max(4);
                    if let Some(v) = v {
                        dot_bar(
                            p,
                            x + 7,
                            y,
                            bw,
                            if max > 0.0 { v / max } else { 0.0 },
                            Role::ChartFill,
                        );
                        p.text(x + 8 + bw, y, &kwh_short(v), Role::Fg);
                    } else if d <= today {
                        p.text(x + 7, y, "—", Role::Off);
                    }
                    y += 1;
                }
                y += 1;
            }
            Span::Month => {
                let n = sum.per_day.len() as i32;
                // Room permitting, five rows for the days' bars; the facts
                // below need about seven.
                let hgt = (self.bottom - y - 8).clamp(0, 5);
                if self.w >= n && hgt >= 2 {
                    let max = sum.per_day.iter().filter_map(|d| d.1).fold(0.0, f64::max);
                    for (i, &(d, v)) in sum.per_day.iter().enumerate() {
                        let cx = x + i as i32;
                        let Some(v) = v else {
                            if d <= today {
                                p.set(cx, y + hgt - 1, '·', Role::Off);
                            }
                            continue;
                        };
                        let col = if max > 0.0 { v / max } else { 0.0 } * f64::from(hgt);
                        let role = if d == today {
                            Role::Warn
                        } else {
                            Role::ChartFill
                        };
                        for (j, ch) in halftone::column_lit(col.max(0.3)).enumerate() {
                            if (j as i32) < hgt {
                                p.set(cx, y + hgt - 1 - j as i32, ch, role);
                            }
                        }
                    }
                    p.text(x, y + hgt, "1", Role::Off);
                    let end = n.to_string();
                    p.text(x + n - len(&end), y + hgt, &end, Role::Off);
                    y += hgt + 2;
                }
            }
        }
        if span != Span::Day {
            let day_and = |d: NaiveDate, v: f64| {
                let (at, v) = (es::date_short(d), kwh(Some(v)));
                let short = no_weekday(&at);
                fits([format!("{at} · {v}"), format!("{short} · {v}"), v])
            };
            if let Some((d, v)) = sum.low {
                let s = day_and(d, v);
                kv(p, &mut y, "Menor", &s, Role::Ok, false);
            }
            if let Some((d, v)) = sum.high {
                let s = day_and(d, v);
                kv(p, &mut y, "Mayor", &s, Role::Warn, false);
            }
            if let Some((d, hr, pk)) = sum.peak {
                let (at, pk) = (format!("{} {hr:02}:00", es::date_short(d)), kwh(Some(pk)));
                let short = no_weekday(&at);
                let s = fits([
                    format!("{at} · {pk}"),
                    format!("{short} · {pk}"),
                    short.into(),
                ]);
                kv(p, &mut y, "Hora pico", &s, Role::Fg, false);
            }
        }
        if let Some(wv) = sum.avg_w() {
            kv(p, &mut y, "Pot. media", &watts(Some(wv)), Role::Fg, false);
        }
        if let Some(c) = sum.coverage() {
            let role = if c < 0.8 { Role::Warn } else { Role::Fg };
            kv(
                p,
                &mut y,
                "Medido",
                &format!("{:.0} % del tiempo", c * 100.0),
                role,
                false,
            );
        }
        y
    }
}

/// `━━━━●───  71 %`
fn share_bar(p: &mut P, x: i32, y: i32, w: i32, s: f64, role: Role) {
    let n = (w - 7).max(3);
    let k = ((s * f64::from(n - 1)).round() as i32).clamp(0, n - 1);
    let on = p.st(role);
    let off = p.st(Role::Off);
    if k > 0 {
        p.c.hline(x, x + k - 1, y, '━', on);
    }
    p.c.set(x + k, y, '●', on);
    if k < n - 1 {
        p.c.hline(x + k + 1, x + n - 1, y, '─', off);
    }
    p.text(x + n + 1, y, &format!("{:>3.0} %", s * 100.0), Role::Dim);
}

/// A row of dots `●●●●•·` filled to `v` (0–1) of `w`.
fn dot_bar(p: &mut P, x: i32, y: i32, w: i32, v: f64, role: Role) {
    let v = v.clamp(0.0, 1.0) * f64::from(w);
    for k in 0..w {
        let frac = (v - f64::from(k)).clamp(0.0, 1.0);
        let ch = if frac >= 1.0 {
            '●'
        } else {
            halftone::dot(frac)
        };
        if ch != ' ' {
            p.set(x + k, y, ch, role);
        } else if k == 0 {
            p.set(x, y, '·', role);
        }
    }
}
