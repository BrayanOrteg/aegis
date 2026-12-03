//! Live panel (TP §6) — the first implementer of R7.
//!
//! Owns its own text: CUJ 1 (values + sample age + stale) and CUJ 4 (no data
//! source / collecting) are rendered from module state only, so a snapshot
//! with a `FixedClock` fully pins the screen.

use crate::app::{Action, FrameCtx, ModuleEvent};
use crate::data::bucket::{self, Bucket};
use crate::data::clock::Clock;
use crate::data::csv::Sample;
use crate::theme::{Role, Theme};
use ratatui::Frame;
use ratatui::crossterm::event::KeyEvent;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Paragraph};

/// CUJ 4 wording. `power-meter` is the only writer of the file.
pub const NO_SOURCE: &str = "no data source — is power-meter running?";

/// CUJ 1: older than this and the numbers turn dim and are labeled `stale`.
pub const STALE_S: i64 = 30;
/// The accent hint before `stale` (TP §6).
pub const AGE_WARN_S: i64 = 15;

/// Width bands. The design doc promises "correct at 80×24", a 70×20 degrade
/// band and a refusal under 60×16 but never spelled the intermediate steps out;
/// these four bands are that ladder, named.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Band {
    Refuse,
    Compact,
    Standard,
    Full,
}

pub fn band(w: u16, h: u16) -> Band {
    if w < 60 || h < 16 {
        Band::Refuse
    } else if w < 70 || h < 20 {
        Band::Compact
    } else if w < 90 || h < 28 {
        Band::Standard
    } else {
        Band::Full
    }
}

#[derive(Default)]
pub struct Live {
    samples: Vec<Sample>,
    /// The fold's output: the live panel needs today's running total, which is
    /// bucket data, not the 20-minute sample tail.
    buckets: Vec<Bucket>,
    failed: Option<String>,
}

impl Live {
    pub fn apply(&mut self, ev: ModuleEvent) {
        match ev {
            ModuleEvent::Samples(s) => {
                self.samples = s;
                self.failed = None;
            }
            ModuleEvent::LoadFailed(m) => {
                self.samples.clear();
                self.failed = Some(m);
            }
            ModuleEvent::Buckets(b) => self.buckets = b,
            ModuleEvent::HistoryUnavailable => self.buckets.clear(),
        }
    }

    pub fn latest(&self) -> Option<&Sample> {
        self.samples.iter().max_by_key(|s| s.t_utc)
    }

    /// `None` when there is no sample; the panel has no other time source.
    pub fn age_s(&self, now: i64) -> Option<i64> {
        self.latest().map(|s| (now - s.t_utc).max(0))
    }

    /// R7. The age text changes every second, so a 500 ms tick always redraws.
    pub fn on_tick(&mut self, _now: &dyn Clock) -> bool {
        true
    }

    /// R7. Keys are global for now (`app` owns them); history will take ← →.
    pub fn on_key(&mut self, _key: KeyEvent) -> Action {
        Action::None
    }

    pub fn render(&self, f: &mut Frame, area: Rect, ctx: &FrameCtx) {
        let theme = ctx.theme;
        f.render_widget(Block::default().style(crate::modules::screen(theme)), area);

        match band(area.width, area.height) {
            Band::Refuse => super::super::refuse(f, area, theme),
            band => {
                let body = self.body(ctx, band);
                let rows =
                    Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).split(area);
                super::header(f, rows[0], theme);
                f.render_widget(Paragraph::new(body), rows[1]);
            }
        }
    }

    fn body(&self, ctx: &FrameCtx, band: Band) -> Text<'static> {
        let theme = ctx.theme;
        let tariff = ctx.tariff;
        let now = ctx.now.timestamp();
        let roles = theme.roles();
        let style = |r: Role| Style::default().fg(roles.get(r));

        if let Some(msg) = &self.failed {
            return Text::from(vec![
                Line::default(),
                Line::from(vec![
                    Span::raw("  "),
                    Span::styled(msg.clone(), style(Role::Warn)),
                ]),
                Line::from(vec![
                    Span::raw("  "),
                    Span::styled("r re-checks", style(Role::Dim)),
                ]),
            ]);
        }
        let Some(newest) = self.latest() else {
            return Text::from(vec![
                Line::default(),
                Line::from(vec![
                    Span::raw("  "),
                    Span::styled("collecting — no samples yet", style(Role::Dim)),
                ]),
                Line::from(vec![
                    Span::raw("  "),
                    Span::styled("r re-checks", style(Role::Dim)),
                ]),
            ]);
        };

        let age = (now - newest.t_utc).max(0);
        let stale = age > STALE_S;
        let ageing = age > AGE_WARN_S;
        let value = if stale {
            style(Role::Dim)
        } else {
            style(Role::Ok)
        };
        let age_style = if stale {
            style(Role::Warn)
        } else if ageing {
            style(Role::Accent)
        } else {
            style(Role::Dim)
        };

        let mut lines = vec![Line::default()];
        lines.push(row(
            theme,
            "TOTAL",
            watts(total(newest)),
            Style::default()
                .fg(roles.get(Role::Accent))
                .add_modifier(Modifier::BOLD),
            band,
        ));
        lines.push(row(theme, "CPU", watts(newest.cpu_w), value, band));
        lines.push(row(theme, "GPU", watts(newest.gpu_w), value, band));
        if band != Band::Compact {
            lines.push(row(
                theme,
                "profile",
                newest.profile.clone().unwrap_or_else(|| "—".into()),
                style(Role::Fg),
                band,
            ));
        }
        lines.push(row(
            theme,
            "sample",
            match (age, stale) {
                (a, true) => format!("{a} s ago — stale"),
                (a, false) => format!("{a} s ago"),
            },
            age_style,
            band,
        ));

        // Compact has no room for a running total; it is the one line the
        // ladder can drop without lying about the present.
        if band != Band::Compact {
            let t = bucket::today(&self.buckets, ctx.now, ctx.tz);
            let value = match t.kwh {
                Some(k) => match tariff.money(k, ctx.price) {
                    Some(m) => format!("{k:.4} kWh ≈ {m}"),
                    None => format!("{k:.4} kWh"),
                },
                None => "—".into(),
            };
            lines.push(row(theme, "today", value, style(Role::Fg), band));
            lines.push(row(
                theme,
                "recorded",
                format!("{} h", t.hours),
                style(Role::Dim),
                band,
            ));
        }

        if band == Band::Full {
            // The sentence is fixed by TP §6, so the price goes on its own
            // line rather than wearing it down.
            lines.push(Line::default());
            lines.push(Line::from(vec![
                Span::raw("  "),
                Span::styled(
                    "kWh = watts summed over time (estimated from 5 s samples)",
                    style(Role::Dim),
                ),
            ]));
            if let Some(rate) = tariff.rate_text(ctx.price) {
                // The source of the price belongs on screen. It can never be
                // clipped: the loader caps a label at 48 chars and this line
                // only exists from 90 columns up, and `  @ $900/kWh marginal`
                // plus ` · ` is 21.
                let line = match tariff.label(ctx.price) {
                    Some(label) => format!("  {rate} · {label}"),
                    None => format!("  {rate}"),
                };
                lines.push(Line::from(Span::styled(line, style(Role::Dim))));
            }
        }
        Text::from(lines)
    }
}

/// Label column, then value. Compact shrinks the column so 60×16 still fits.
fn row(theme: &Theme, label: &str, value: String, value_style: Style, band: Band) -> Line<'static> {
    let pad = if band == Band::Compact { 6 } else { 12 };
    let label_style = Style::default().fg(theme.roles().get(Role::Dim));
    Line::from(vec![
        Span::raw("  "),
        Span::styled(format!("{label:<pad$}"), label_style),
        Span::raw(" "),
        Span::styled(value, value_style),
    ])
}

/// A partial sum would be a lie: if either component is unknown, the total is.
fn total(s: &Sample) -> Option<f64> {
    match (s.cpu_w, s.gpu_w) {
        (Some(c), Some(g)) => Some(c + g),
        _ => None,
    }
}

fn watts(w: Option<f64>) -> String {
    match w {
        Some(v) => format!("{v:.0} W"),
        None => "—".into(),
    }
}
