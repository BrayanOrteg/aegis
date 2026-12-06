//! History view (TP §7): the R5 ladder over `hourly.tsv`, coverage per R3,
//! gaps drawn as glitch columns — never as zero bars.

use crate::anim;
use crate::app::{Action, FrameCtx, ModuleEvent};
use crate::data::bucket::{self, Bucket, Slot, day_of_hour, hour_slots, resample};
use crate::screen::Range;
use crate::theme::{Role, Theme};
use chrono::{DateTime, Datelike, Days, NaiveDate, Utc};
use chrono_tz::Tz;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Alignment, Constraint, Layout, Position, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Paragraph, Widget};

/// Smallest terminal the history view draws in (the bars and their labels
/// need it; the live scope goes down to 40×10).
pub const MIN_W: u16 = 60;
pub const MIN_H: u16 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolution {
    Hour,
    Day,
    Month,
    Year,
}

impl Resolution {
    /// `1 day`, `30 days`: the count is right next to the unit, so a
    /// `Month — 1 days` header on the 1st would be the only visible bug.
    fn label(self, n: usize) -> &'static str {
        match (self, n == 1) {
            (Resolution::Hour, true) => "hour",
            (Resolution::Hour, false) => "hours",
            (Resolution::Day, true) => "day",
            (Resolution::Day, false) => "days",
            (Resolution::Month, true) => "month",
            (Resolution::Month, false) => "months",
            (Resolution::Year, true) => "year",
            (Resolution::Year, false) => "years",
        }
    }
}

#[derive(Default)]
pub struct History {
    buckets: Vec<Bucket>,
    range: Option<Range>,
    /// `None` = follow the newest slot, which is what a glance wants.
    sel: Option<usize>,
    /// Count from the last render; `on_key` needs it and has no clock.
    n: usize,
    /// Chart area from the last render; a click has no layout of its own.
    chart: Rect,
    unavailable: bool,
}

impl History {
    pub fn range(&self) -> Range {
        self.range.unwrap_or(Range::Today)
    }

    pub fn set_range(&mut self, r: Range) {
        if self.range != Some(r) {
            self.range = Some(r);
            self.sel = None;
        }
    }

    pub fn apply(&mut self, ev: ModuleEvent) {
        match ev {
            ModuleEvent::Buckets(b) => {
                self.buckets = b;
                self.unavailable = false;
            }
            ModuleEvent::HistoryUnavailable => {
                self.buckets.clear();
                self.unavailable = true;
            }
            _ => {}
        }
    }

    /// R7. Clock-free: the slot count comes from the last render.
    pub fn on_key(&mut self, key: KeyCode) -> Action {
        let last = self.n.saturating_sub(1);
        match key {
            KeyCode::Left => {
                let cur = self.sel.unwrap_or(last);
                self.sel = Some(cur.saturating_sub(1));
                Action::Redraw
            }
            KeyCode::Right => {
                let cur = self.sel.unwrap_or(last);
                self.sel = Some((cur + 1).min(last));
                Action::Redraw
            }
            _ => Action::None,
        }
    }

    /// One left click selects the bar under the pointer. Mouse capture is on
    /// for clicks only (1000 + 1006): motion tracking would flood the loop.
    pub fn on_mouse(&mut self, col: u16, row: u16) -> Action {
        match slot_at(self.chart, self.n, col, row) {
            Some(i) => {
                self.sel = Some(i);
                Action::Redraw
            }
            None => Action::None,
        }
    }

    pub fn slots(&self, now: DateTime<Utc>, tz: Tz) -> (Vec<Slot>, Resolution) {
        let today = now.with_timezone(&tz).date_naive();
        match self.range() {
            Range::Today => (hour_slots(&self.buckets, today, tz), Resolution::Hour),
            Range::Week => {
                let from = today - Days::new(6);
                (
                    bucket::day_slots(&self.buckets, from, today, tz),
                    Resolution::Day,
                )
            }
            Range::Month => {
                let from = NaiveDate::from_ymd_opt(today.year(), today.month(), 1).unwrap_or(today);
                (
                    bucket::day_slots(&self.buckets, from, today, tz),
                    Resolution::Day,
                )
            }
            Range::All => {
                let first = self
                    .buckets
                    .iter()
                    .map(|b| day_of_hour(b.hour_utc, tz))
                    .min()
                    .unwrap_or(today);
                let days = bucket::day_slots(&self.buckets, first, today, tz);
                let res = if days.len() <= bucket::MAX_BARS {
                    Resolution::Day
                } else {
                    let months = resample(days.clone());
                    if months.len() <= bucket::MAX_BARS {
                        Resolution::Month
                    } else {
                        Resolution::Year
                    }
                };
                (resample(days), res)
            }
        }
    }

    pub fn render(&mut self, f: &mut Frame, area: Rect, ctx: &FrameCtx) {
        let theme = ctx.theme;
        let (now, tz, phase) = (ctx.now, ctx.tz, ctx.phase);
        let roles = theme.roles();
        let style = |r: Role| Style::default().fg(roles.get(r));
        f.render_widget(Block::default().style(crate::modules::screen(theme)), area);

        let (slots, res) = self.slots(now, tz);
        self.n = slots.len();
        let sel = self.sel.map(|i| i.min(slots.len().saturating_sub(1)));
        if let Some(i) = sel {
            self.sel = Some(i);
        }
        let sel = sel.or_else(|| slots.len().checked_sub(1));

        let rows = Layout::vertical([
            Constraint::Length(1), // app header
            Constraint::Length(1), // range · total · coverage
            Constraint::Fill(1),   // chart
            Constraint::Length(1), // selected slot
            Constraint::Length(1), // axis
            Constraint::Length(1), // keys
        ])
        .split(area);

        super::header(f, rows[0], theme);

        f.render_widget(
            Paragraph::new(self.summary(&slots, res, ctx, area.width)),
            rows[1],
        );

        if self.unavailable {
            f.render_widget(
                Paragraph::new(Text::from(vec![
                    Line::from(Span::styled(
                        "  history unavailable — rebuilding (corrupt hourly.tsv)",
                        style(Role::Critical),
                    )),
                    Line::from(Span::styled(
                        "  the fold rebuilds it from raw on its next run",
                        style(Role::Dim),
                    )),
                ]))
                .alignment(Alignment::Center),
                rows[2],
            );
            f.render_widget(Paragraph::new(self.keys(theme)), rows[5]);
            return;
        }

        if slots.iter().all(|s| s.gap) {
            f.render_widget(
                Paragraph::new(Text::from(vec![
                    Line::from(Span::styled(
                        "  no data yet — the first hourly bar needs 1 h of samples",
                        style(Role::Dim),
                    )),
                    Line::from(Span::styled("  r re-checks", style(Role::Dim))),
                ]))
                .alignment(Alignment::Center),
                rows[2],
            );
            f.render_widget(Paragraph::new(self.keys(theme)), rows[5]);
            return;
        }

        self.chart = rows[2];
        f.render_widget(
            Bars {
                slots: &slots,
                sel,
                phase,
                roles,
            },
            rows[2],
        );
        f.render_widget(Paragraph::new(self.detail(&slots, sel, ctx)), rows[3]);
        f.render_widget(Paragraph::new(self.axis(&slots, theme)), rows[4]);
        f.render_widget(Paragraph::new(self.keys(theme)), rows[5]);
    }

    fn summary(
        &self,
        slots: &[Slot],
        res: Resolution,
        ctx: &FrameCtx,
        width: u16,
    ) -> Text<'static> {
        let theme = ctx.theme;
        let (now, tz, tariff) = (ctx.now, ctx.tz, ctx.tariff);
        let roles = theme.roles();
        let dim = Style::default().fg(roles.get(Role::Dim));
        let fg = Style::default().fg(roles.get(Role::Fg));
        let today = now.with_timezone(&tz).date_naive();
        let span = match self.range() {
            Range::Today => format!(
                "Today — {} {}, {}",
                slots.len(),
                res.label(slots.len()),
                today
            ),
            Range::All => match slots.first() {
                Some(s) => format!("All — {} since {}", res.label(0), s.label),
                None => "All — no data".to_string(),
            },
            r => {
                let from = slots.first().map(|s| s.label.clone()).unwrap_or_default();
                format!(
                    "{} — {} {}, {} → {}",
                    r.label(),
                    slots.len(),
                    res.label(slots.len()),
                    from,
                    today
                )
            }
        };
        let mut spans = vec![Span::raw(" "), Span::styled(span, fg)];
        if slots.iter().all(|s| s.gap) {
            // Zero known energy is not the same as zero energy: no total line.
            return Text::from(Line::from(spans));
        }
        let uj: u64 = slots.iter().map(|s| s.uj()).sum();
        let covered: u32 = slots.iter().map(|s| s.cpu_covered_s).sum();
        let expected: u32 = slots.iter().map(|s| s.expected_s).sum();
        let pct = bucket::coverage(covered, expected);
        let kwh = uj as f64 / 3.6e12;
        let mut total = format!("total {kwh:.4} kWh");
        if let Some(m) = tariff.money(kwh, ctx.price) {
            total.push_str(&format!(" ≈ {m}"));
        }
        spans.extend([
            Span::styled("  ·  ", dim),
            Span::styled(total, fg),
            Span::styled("  ·  ", dim),
            Span::styled(
                format!("coverage {}", pct_text(pct)),
                if pct < 90.0 {
                    val_style(theme, Role::Warn)
                } else {
                    dim
                },
            ),
        ]);
        // The rate is the first thing to go when the line runs out of room:
        // it is on the live screen too, and a clipped "$900/kWh margina" is
        // worse than no rate at all.
        if let Some(r) = tariff.rate_short(ctx.price) {
            let used: usize = spans.iter().map(|s| s.content.chars().count()).sum();
            // 5 is the "  ·  " separator, counted exactly: off by one here is
            // the difference between "fits" and "margina".
            if used + r.chars().count() + 5 <= width as usize {
                spans.extend([Span::styled("  ·  ", dim), Span::styled(r, dim)]);
            }
        }
        Text::from(Line::from(spans))
    }

    fn detail(&self, slots: &[Slot], sel: Option<usize>, ctx: &FrameCtx) -> Text<'static> {
        let (theme, tariff) = (ctx.theme, ctx.tariff);
        let roles = theme.roles();
        let style = |r: Role| Style::default().fg(roles.get(r));
        let Some(s) = sel.and_then(|i| slots.get(i)) else {
            return Text::from(Span::styled("  no slots", style(Role::Dim)));
        };
        let mut spans = vec![
            Span::styled(" ▶ ", style(Role::Accent)),
            Span::styled(format!("{}  ", s.label), style(Role::Fg)),
        ];
        if s.gap {
            spans.push(Span::styled("no data", style(Role::Critical)));
        } else {
            let mut kwh = format!("{:.4} kWh", s.kwh());
            if let Some(m) = tariff.money(s.kwh(), ctx.price) {
                kwh.push_str(&format!(" ≈ {m}"));
            }
            spans.push(Span::styled(format!("{kwh}  "), style(Role::Fg)));
            spans.push(Span::styled(
                format!("cpu {}", pct_text(s.cpu_pct())),
                style(Role::Dim),
            ));
            if (s.gpu_pct() - s.cpu_pct()).abs() >= 0.5 {
                spans.push(Span::styled(
                    format!("  gpu {}", pct_text(s.gpu_pct())),
                    style(Role::Warn),
                ));
            }
        }
        Text::from(Line::from(spans))
    }

    /// First and last labels only: 24–48 bars cannot carry one label each.
    fn axis(&self, slots: &[Slot], theme: &Theme) -> Text<'static> {
        let dim = val_style(theme, Role::Dim);
        let (Some(first), Some(last)) = (slots.first(), slots.last()) else {
            return Text::default();
        };
        Text::from(Line::from(vec![
            Span::raw(" "),
            Span::styled(first.label.clone(), dim),
            Span::styled(" … ", dim),
            Span::styled(last.label.clone(), dim),
        ]))
    }

    fn keys(&self, theme: &Theme) -> Text<'static> {
        Text::from(Line::from(Span::styled(
            " ← → select · t w m a range · p price · l live · q quit",
            val_style(theme, Role::Dim),
        )))
    }
}

fn val_style(theme: &Theme, r: Role) -> Style {
    Style::default().fg(theme.roles().get(r))
}

/// `87.5 %` when it has a fraction, `100 %` when it does not.
pub fn pct_text(pct: f64) -> String {
    if (pct - pct.round()).abs() < 0.05 {
        format!("{pct:.0} %")
    } else {
        format!("{pct:.1} %")
    }
}

/// Bars are centred and all the same width, so one function owns the mapping
/// from the screen to a slot; `Bars` and the click handler both use it.
fn bar_layout(area: Rect, n: usize) -> (u16, usize) {
    let cell_w = (area.width as usize / n.max(1)).max(1);
    let used = cell_w * n;
    (area.x + area.width.saturating_sub(used as u16) / 2, cell_w)
}

fn slot_at(area: Rect, n: usize, col: u16, row: u16) -> Option<usize> {
    if n == 0 || !area.contains(Position::new(col, row)) {
        return None;
    }
    let (x0, cell_w) = bar_layout(area, n);
    if col < x0 {
        return None;
    }
    let i = (col - x0) as usize / cell_w;
    (i < n).then_some(i)
}

struct Bars<'a> {
    slots: &'a [Slot],
    sel: Option<usize>,
    phase: u64,
    roles: crate::theme::Roles,
}

impl Widget for Bars<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let n = self.slots.len();
        if n == 0 || area.width == 0 || area.height == 0 {
            return;
        }
        let (x0, cell_w) = bar_layout(area, n);
        let max = self
            .slots
            .iter()
            .filter(|s| !s.gap)
            .map(|s| s.kwh())
            .fold(0.0f64, f64::max);
        let h = area.height;

        for (i, s) in self.slots.iter().enumerate() {
            let x = x0 + (i * cell_w) as u16;
            if x + cell_w as u16 > area.x + area.width {
                break;
            }
            // A gap is absence, not a fault: it recedes so the measured bars
            // are the subject. `critical` is reserved for what is broken.
            let color = if self.sel == Some(i) {
                self.roles.get(Role::Accent)
            } else if s.gap {
                self.roles.get(Role::Dim)
            } else {
                self.roles.get(Role::ChartFill)
            };
            for dx in 0..cell_w as u16 {
                for row in 0..h {
                    let Some(c) = buf.cell_mut(Position::new(x + dx, area.y + row)) else {
                        continue;
                    };
                    if s.gap {
                        c.set_symbol(&anim::glitch(self.phase, i + row as usize).to_string())
                            .set_fg(color);
                        continue;
                    }
                    let bh = if max > 0.0 {
                        ((s.kwh() / max) * h as f64).round() as u16
                    } else {
                        0
                    };
                    let bh = bh.max(1).min(h);
                    if row >= h - bh {
                        let sym = if row == h - bh {
                            anim::tide(self.phase)
                        } else {
                            // 0 at the crest, 1 at the seabed: the deep end
                            // is the dense one, like water
                            let d = (row - (h - bh)) as f64 / bh as f64;
                            anim::shade(d)
                        };
                        c.set_symbol(&sym.to_string()).set_fg(color);
                    }
                }
            }
        }
    }
}
