//! Live screen (TP §6), the first implementer of R7, drawn as the panel
//! (`panel.rs`, after ascii-magic's `smart-home-panel`).
//!
//! Owns its own state: CUJ 1 (values + sample age + stale) and CUJ 4 (no data
//! source / collecting) come from module state only (`data`), so a snapshot
//! with a fixed clock fully pins the screen.

use super::panel::{self, Feed, Hits, PanelData};
use super::stats::{self, DayTrack};
use crate::app::{Action, FrameCtx, ModuleEvent, Now};
use crate::data::bucket::Bucket;
use crate::data::csv::Sample;
use crate::screen::Range;
use crate::ui::wave::Bands;
use chrono::{Datelike, TimeZone, Timelike};
use chrono_tz::Tz;
use ratatui::Frame;
use ratatui::crossterm::event::KeyEvent;
use ratatui::layout::{Position, Rect};
use std::cell::RefCell;

/// CUJ 4 wording. `power-meter` is the only writer of the file.
pub const NO_SOURCE: &str = "sin fuente de datos: ¿está corriendo power-meter?";

pub use super::panel::{AGE_WARN_S, Kind, MIN_H, MIN_W, STALE_S, kind};

pub struct Live {
    samples: Vec<Sample>,
    /// The fold's output: the totals need bucket data, not the sample tail.
    buckets: Vec<Bucket>,
    failed: Option<String>,
    /// Today's peak and measured seconds, from the raw rows.
    day: DayTrack,
    /// The wave's bands (`~/.config/aegis/panel`).
    pub bands: Bands,
    /// The zone `DayTrack` cuts days in; the app sets the local one.
    pub tz: Tz,
    /// The animation clock; the wave's ripple moves with it.
    t: f64,
    /// Where the last frame put its clickable rows.
    hits: RefCell<Hits>,
}

impl Default for Live {
    fn default() -> Self {
        Live {
            samples: Vec::new(),
            buckets: Vec::new(),
            failed: None,
            day: DayTrack::default(),
            bands: Bands::default(),
            tz: chrono_tz::UTC,
            t: 0.0,
            hits: RefCell::new(Hits::new()),
        }
    }
}

impl Live {
    /// Returns whether anything on screen can have changed: the worker
    /// re-sends the same tail every second, and an unchanged tail must not
    /// cost a frame.
    pub fn apply(&mut self, ev: ModuleEvent) -> bool {
        match ev {
            ModuleEvent::Samples(s) => {
                let changed = s != self.samples || self.failed.is_some();
                self.day.feed(&s, self.tz);
                self.samples = s;
                self.failed = None;
                changed
            }
            ModuleEvent::Backfill(mut rows) => {
                // The tail may already be in: replay everything in order, so
                // older rows are not dropped as already seen.
                rows.extend(self.samples.iter().cloned());
                self.day = DayTrack::default();
                self.day.feed(&rows, self.tz)
            }
            ModuleEvent::LoadFailed(m) => {
                let changed = self.failed.as_ref() != Some(&m);
                self.samples.clear();
                self.failed = Some(m);
                changed
            }
            ModuleEvent::Buckets(b) => {
                self.buckets = b;
                true
            }
            ModuleEvent::HistoryUnavailable => {
                self.buckets.clear();
                true
            }
            // not Energy's
            ModuleEvent::Hardware(_)
            | ModuleEvent::Processes(_)
            | ModuleEvent::Close(..)
            | ModuleEvent::Scan(_) => false,
        }
    }

    /// Advances the wave's ripple to `t` seconds (the app's animation clock).
    pub fn animate(&mut self, t: f64) {
        self.t = t;
    }

    /// The last 20 minutes of power, oldest first.
    pub fn samples(&self) -> &[Sample] {
        &self.samples
    }

    pub fn latest(&self) -> Option<&Sample> {
        self.samples.iter().max_by_key(|s| s.t_utc)
    }

    /// `None` when there is no sample; the panel has no other time source.
    pub fn age_s(&self, now: i64) -> Option<i64> {
        self.latest().map(|s| (now - s.t_utc).max(0))
    }

    /// R7. The panel's keys open other levels, so `app` handles them.
    pub fn on_key(&mut self, _key: KeyEvent) -> Action {
        Action::Ignored
    }

    /// What a click at `(col, row)` opens, if anything.
    pub fn on_click(&self, col: u16, row: u16) -> Option<Range> {
        self.hits
            .borrow()
            .iter()
            .find(|(r, _)| r.contains(Position::new(col, row)))
            .map(|&(_, range)| range)
    }

    pub fn render(&self, f: &mut Frame, area: Rect, ctx: &FrameCtx) {
        if kind(area.width, area.height) == Kind::Refuse {
            super::super::refuse(f, area, ctx.theme, (MIN_W, MIN_H));
            self.hits.borrow_mut().clear();
            return;
        }
        let hits = panel::draw(f.buffer_mut(), area, &self.data(ctx), ctx.theme.roles());
        *self.hits.borrow_mut() = hits;
    }

    /// The total being drawn, while its sample is fresh.
    pub fn now(&self, now: i64) -> Option<Now> {
        self.age_s(now).filter(|&a| a < STALE_S)?;
        let watts = total(self.latest()?)?;
        Some(Now {
            watts,
            band: self.bands.band(watts),
        })
    }

    /// The always-on-top window: the watts and the wave.
    pub fn render_mini(&self, f: &mut Frame, area: Rect, ctx: &FrameCtx) {
        panel::draw_mini(f.buffer_mut(), area, &self.data(ctx), ctx.theme.roles());
    }

    /// Everything the panel shows, computed from module state only.
    pub fn data(&self, ctx: &FrameCtx) -> PanelData {
        let now = ctx.now.timestamp();
        let now_f = now as f64 + f64::from(ctx.now.timestamp_subsec_millis()) / 1000.0;
        let mut series: Vec<(i64, Option<f64>, Option<f64>)> = self
            .samples
            .iter()
            .filter(|s| (s.t_utc as f64) > now_f - panel::WAVE_S - 20.0 && s.t_utc <= now)
            .map(|s| (s.t_utc, s.cpu_w, s.gpu_w))
            .collect();
        series.sort_by_key(|p| p.0);
        series.dedup_by_key(|p| p.0);
        let newest = self.latest();
        let feed = match (&self.failed, newest) {
            (Some(m), _) => Feed::NoSource(m.clone()),
            (None, None) => Feed::Collecting,
            (None, Some(s)) => Feed::Live((now - s.t_utc).max(0)),
        };
        let today = ctx.now.with_timezone(&ctx.tz).date_naive();
        let peak = self.day.on(today).and_then(|d| d.peak).map(|(t, w)| {
            let at = ctx
                .tz
                .timestamp_opt(t, 0)
                .earliest()
                .map_or_else(String::new, |d| {
                    format!("{:02}:{:02}", d.hour(), d.minute())
                });
            (w, at)
        });
        let totals = stats::totals(&self.buckets, ctx.now, ctx.tz);
        let money = [totals.today, totals.week, totals.month, totals.projection]
            .map(|k| k.and_then(|k| ctx.tariff.money(k, ctx.price)));
        PanelData {
            feed,
            cpu: newest.and_then(|s| s.cpu_w),
            gpu: newest.and_then(|s| s.gpu_w),
            total: newest.and_then(total),
            profile: newest.and_then(|s| s.profile.clone()),
            series,
            now: now_f,
            t: self.t,
            peak,
            coverage: stats::coverage(&self.day, ctx.now, ctx.tz),
            totals,
            money,
            rate: ctx.tariff.rate_text(ctx.price),
            two_rates: ctx.tariff.two_rates(),
            clock: clock(ctx),
            bands: self.bands,
        }
    }
}

/// A partial sum would be a lie: if either component is unknown, the total is.
pub fn total(s: &Sample) -> Option<f64> {
    match (s.cpu_w, s.gpu_w) {
        (Some(c), Some(g)) => Some(c + g),
        _ => None,
    }
}

/// `sáb 6 dic · 19:42`, local.
pub(crate) fn clock(ctx: &FrameCtx) -> String {
    const DAYS: [&str; 7] = ["lun", "mar", "mié", "jue", "vie", "sáb", "dom"];
    const MONTHS: [&str; 12] = [
        "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic",
    ];
    let l = ctx.now.with_timezone(&ctx.tz);
    format!(
        "{} {} {} · {:02}:{:02}",
        DAYS[l.weekday().num_days_from_monday() as usize],
        l.day(),
        MONTHS[l.month0() as usize],
        l.hour(),
        l.minute()
    )
}
