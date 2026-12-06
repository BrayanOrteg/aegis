//! The panel's numbers that are not the newest sample: today's peak and
//! coverage (from the raw rows) and the day / week / month totals, average day
//! and month projection (from the hourly fold). Pure: no I/O, no clock.

use crate::data::bucket::{Bucket, MAX_DT, group_days};
use crate::data::csv::Sample;
use chrono::{DateTime, Datelike, Days, NaiveDate, TimeZone, Utc};
use chrono_tz::Tz;

/// µJ in a kWh.
const UJ_PER_KWH: f64 = 3.6e12;
/// How far back the average day looks.
const AVG_DAYS: u64 = 30;

/// Today's raw-row facts, kept up to date from each CSV tail. The fold only
/// knows hourly energy; the peak watt and the seconds actually measured need
/// the rows themselves.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DayTrack {
    date: Option<NaiveDate>,
    last_t: Option<i64>,
    /// Highest total watts today, and when.
    pub peak: Option<(i64, f64)>,
    /// Seconds today covered by intervals the producer vouches for (`MAX_DT`).
    pub covered_s: i64,
}

impl DayTrack {
    /// Feed rows (any order, repeats welcome): only rows newer than the last
    /// one seen count, and a row on another local day starts the day over.
    /// Returns whether anything changed.
    pub fn feed(&mut self, rows: &[Sample], tz: Tz) -> bool {
        let mut new: Vec<&Sample> = rows
            .iter()
            .filter(|s| self.last_t.is_none_or(|t| s.t_utc > t))
            .collect();
        if new.is_empty() {
            return false;
        }
        new.sort_by_key(|s| s.t_utc);
        for s in new {
            if self.last_t.is_some_and(|t| s.t_utc <= t) {
                continue; // a duplicate timestamp within this batch
            }
            let date = local_date(s.t_utc, tz);
            if self.date != Some(date) {
                *self = DayTrack {
                    date: Some(date),
                    ..DayTrack::default()
                };
            }
            if let Some(prev) = self.last_t {
                let dt = s.t_utc - prev;
                if (1..=MAX_DT).contains(&dt) {
                    self.covered_s += dt;
                }
            }
            if let (Some(c), Some(g)) = (s.cpu_w, s.gpu_w)
                && self.peak.is_none_or(|(_, w)| c + g > w)
            {
                self.peak = Some((s.t_utc, c + g));
            }
            self.last_t = Some(s.t_utc);
        }
        true
    }

    /// Facts for `today`; a track still on yesterday knows nothing of today.
    pub fn on(&self, today: NaiveDate) -> Option<&DayTrack> {
        (self.date == Some(today)).then_some(self)
    }
}

/// Totals for the right-hand box and the status row. `None` = no data for
/// that span (never zero: a span with no records has no known energy).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Totals {
    pub today: Option<f64>,
    pub week: Option<f64>,
    pub month: Option<f64>,
    /// Mean kWh of the days before today that have data, last 30 days.
    pub avg_day: Option<f64>,
    pub avg_days: usize,
    /// This month's kWh at the pace so far.
    pub projection: Option<f64>,
    /// The last seven local days, oldest first, today last.
    pub days: [(NaiveDate, Option<f64>); 7],
}

pub fn totals(hourly: &[Bucket], now: DateTime<Utc>, tz: Tz) -> Totals {
    let today = now.with_timezone(&tz).date_naive();
    let monday = today
        .checked_sub_days(Days::new(u64::from(today.weekday().num_days_from_monday())))
        .unwrap_or(today);
    let first = today.with_day(1).unwrap_or(today);
    let since = today.checked_sub_days(Days::new(AVG_DAYS)).unwrap_or(today);

    let mut t = Totals::default();
    for (i, slot) in t.days.iter_mut().enumerate() {
        let date = today
            .checked_sub_days(Days::new(6 - i as u64))
            .unwrap_or(today);
        *slot = (date, None);
    }
    let add = |slot: &mut Option<f64>, kwh: f64| *slot = Some(slot.unwrap_or(0.0) + kwh);
    let mut avg_sum = 0.0;
    for d in group_days(hourly, tz) {
        let kwh = (d.cpu_uj + d.gpu_uj) as f64 / UJ_PER_KWH;
        if d.date > today {
            continue;
        }
        if d.date == today {
            add(&mut t.today, kwh);
        }
        if d.date >= monday {
            add(&mut t.week, kwh);
        }
        if d.date >= first {
            add(&mut t.month, kwh);
        }
        if let Some(slot) = t.days.iter_mut().find(|(date, _)| *date == d.date) {
            slot.1 = Some(kwh);
        }
        if d.date < today && d.date >= since {
            avg_sum += kwh;
            t.avg_days += 1;
        }
    }
    t.avg_day = (t.avg_days > 0).then(|| avg_sum / t.avg_days as f64);
    t.projection = t.month.and_then(|m| {
        let start = midnight(first, tz);
        let next = first
            .checked_add_months(chrono::Months::new(1))
            .map(|d| midnight(d, tz))?;
        let done = (now.timestamp() - start) as f64;
        // An hour in, a projection is noise: wait for one.
        (done >= 3600.0).then(|| m * (next - start) as f64 / done)
    });
    t
}

/// Today's share of seconds measured so far, 0–1.
pub fn coverage(track: &DayTrack, now: DateTime<Utc>, tz: Tz) -> Option<f64> {
    let today = now.with_timezone(&tz).date_naive();
    let t = track.on(today)?;
    let elapsed = now.timestamp() - midnight(today, tz);
    (elapsed > 0).then(|| (t.covered_s as f64 / elapsed as f64).clamp(0.0, 1.0))
}

fn local_date(t: i64, tz: Tz) -> NaiveDate {
    tz.timestamp_opt(t, 0)
        .earliest()
        .map_or(NaiveDate::MIN, |d| d.date_naive())
}

/// 00:00 local, or the first hour that exists when DST skips midnight.
pub fn midnight(date: NaiveDate, tz: Tz) -> i64 {
    (0..=3)
        .find_map(|h| {
            tz.with_ymd_and_hms(date.year(), date.month(), date.day(), h, 0, 0)
                .earliest()
        })
        .map_or(0, |d| d.timestamp())
}
