//! Live screen (TP §6) — the first implementer of R7, drawn as the phosphor
//! oscilloscope (`crate::scope`).
//!
//! Owns its own state: CUJ 1 (values + sample age + stale) and CUJ 4 (no data
//! source / collecting) come from module state only (`reading`), so a snapshot
//! with a `FixedClock` fully pins the screen.

use crate::app::{Action, FrameCtx, ModuleEvent};
use crate::data::bucket::{self, Bucket};
use crate::data::clock::Clock;
use crate::data::csv::Sample;
use crate::scope::blit::blit;
use crate::scope::palette;
use crate::scope::signal::{Animator, Beam};
use crate::scope::view::{self, Point, Reading, Status};
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;

/// CUJ 4 wording. `power-meter` is the only writer of the file.
pub const NO_SOURCE: &str = "no data source — is power-meter running?";

/// CUJ 1: older than this the numbers dim and say `stale`; past `AGE_WARN_S`
/// the age turns to a warning first.
pub use crate::scope::view::{AGE_WARN_S, STALE_S};

pub use crate::scope::view::{Kind, MIN_H, MIN_W, ScopeMode, kind};

pub struct Live {
    samples: Vec<Sample>,
    /// The fold's output: the live panel needs today's running total, which is
    /// bucket data, not the 20-minute sample tail.
    buckets: Vec<Bucket>,
    failed: Option<String>,
    /// `x`: DUAL (Y-T) or X-Y.
    pub mode: ScopeMode,
    /// Cell height / width in pixels; 2.0 until the terminal says otherwise.
    pub aspect: f64,
    /// Eases the beam toward each sample and stages ratio changes.
    anim: Animator,
    /// The beam's last animated frame; `None` until `animate` runs (a still
    /// frame at the current values is drawn then).
    beam: Option<Beam>,
}

impl Default for Live {
    fn default() -> Self {
        Live {
            samples: Vec::new(),
            buckets: Vec::new(),
            failed: None,
            mode: ScopeMode::default(),
            aspect: 2.0,
            anim: Animator::default(),
            beam: None,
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
                self.samples = s;
                self.failed = None;
                changed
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
        }
    }

    /// Advances the beam to `t` seconds (the app's animation clock).
    pub fn animate(&mut self, t: f64) {
        let (cpu, gpu) = self.targets();
        self.beam = Some(self.anim.step(t, cpu, gpu));
    }

    /// What the beam settles on: the newest sample, unknown as 0 (the
    /// beam collapses rather than inventing a size).
    fn targets(&self) -> (f64, f64) {
        let s = self.latest();
        (
            s.and_then(|s| s.cpu_w).unwrap_or(0.0),
            s.and_then(|s| s.gpu_w).unwrap_or(0.0),
        )
    }

    pub fn latest(&self) -> Option<&Sample> {
        self.samples.iter().max_by_key(|s| s.t_utc)
    }

    /// `None` when there is no sample; the panel has no other time source.
    pub fn age_s(&self, now: i64) -> Option<i64> {
        self.latest().map(|s| (now - s.t_utc).max(0))
    }

    /// R7. The age text changes every second, so a tick redraws.
    pub fn on_tick(&mut self, _now: &dyn Clock) -> bool {
        true
    }

    /// R7. `x` switches DUAL ↔ X-Y; every other key is global (`app`).
    pub fn on_key(&mut self, key: KeyEvent) -> Action {
        if key.code == KeyCode::Char('x') {
            self.mode = self.mode.toggled();
            return Action::Redraw;
        }
        Action::None
    }

    pub fn render(&self, f: &mut Frame, area: Rect, ctx: &FrameCtx) {
        if kind(area.width, area.height) == Kind::Refuse {
            super::super::refuse(f, area, ctx.theme, (MIN_W, MIN_H));
            return;
        }
        let g = view::draw(
            &self.reading(ctx),
            area.width,
            area.height,
            self.aspect,
            self.mode,
        );
        blit(&g, &palette::for_theme(ctx.theme), area, f.buffer_mut());
    }

    /// Everything the scope shows, computed from module state only.
    pub fn reading(&self, ctx: &FrameCtx) -> Reading {
        let now = ctx.now.timestamp();
        let mut series: Vec<Point> = self
            .samples
            .iter()
            .filter(|s| s.t_utc > now - view::WINDOW_S && s.t_utc <= now)
            .map(|s| Point {
                t: s.t_utc,
                cpu: s.cpu_w,
                gpu: s.gpu_w,
            })
            .collect();
        series.sort_by_key(|p| p.t);
        series.dedup_by_key(|p| p.t);
        let totals: Vec<f64> = series
            .iter()
            .filter_map(|p| Some(p.cpu? + p.gpu?))
            .collect();
        let newest = self.latest();
        let status = match (&self.failed, newest) {
            (Some(m), _) => Status::NoSource(m.clone()),
            (None, None) => Status::Collecting,
            (None, Some(s)) => Status::Live((now - s.t_utc).max(0)),
        };
        let t = bucket::today(&self.buckets, ctx.now, ctx.tz);
        Reading {
            status,
            series,
            now,
            cpu: newest.and_then(|s| s.cpu_w),
            gpu: newest.and_then(|s| s.gpu_w),
            total: newest.and_then(total),
            avg: (!totals.is_empty()).then(|| totals.iter().sum::<f64>() / totals.len() as f64),
            peak: totals.iter().copied().reduce(f64::max),
            profile: newest.and_then(|s| s.profile.clone()),
            today_kwh: t.kwh,
            today_hours: t.hours,
            money: t.kwh.and_then(|k| ctx.tariff.money(k, ctx.price)),
            rate: ctx.tariff.rate_text(ctx.price),
            label: ctx.tariff.label(ctx.price).map(str::to_string),
            theme: ctx.theme.mode().label(),
            beam: self.beam.unwrap_or_else(|| {
                let (cpu, gpu) = self.targets();
                Beam::still(cpu, gpu)
            }),
        }
    }
}

/// A partial sum would be a lie: if either component is unknown, the total is.
fn total(s: &Sample) -> Option<f64> {
    match (s.cpu_w, s.gpu_w) {
        (Some(c), Some(g)) => Some(c + g),
        _ => None,
    }
}
