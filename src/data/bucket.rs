//! Pure rollup math (Canonical Rules R1, R3, R5). No I/O, no clock.

use crate::data::csv::Sample;
use chrono::{DateTime, Datelike, Days, NaiveDate, TimeZone, Utc};
use chrono_tz::Tz;
use std::collections::BTreeMap;

/// R1: the producer's own validity window. Δt above this is a dropped gap,
/// never energy.
pub const MAX_DT: i64 = 15;

pub const HOUR_S: u32 = 3600;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Bucket {
    pub hour_utc: i64,
    pub cpu_uj: u64,
    pub gpu_uj: u64,
    pub cpu_covered_s: u32,
    pub gpu_covered_s: u32,
    pub dropped_gaps: u32,
}

/// R5 grid constants.
pub const MAX_BARS: usize = 48;
pub const MONTH_AFTER_DAYS: usize = 48;
pub const YEAR_AFTER_MONTHS: usize = 48;

/// Fold samples into UTC-hour buckets.
///
/// Interval semantics: row `i` reports the average watts over the interval
/// that ENDS at its timestamp (the producer computes exactly that delta), so
/// `[t(i-1), t(i)]` is charged with row `i`'s watts and split at hour
/// boundaries. An interval with Δt outside `1..=MAX_DT` increments
/// `dropped_gaps` on the hour where it ends and contributes no energy.
pub fn rollup_hourly(samples: &[Sample]) -> Vec<Bucket> {
    let mut sorted: Vec<&Sample> = samples.iter().collect();
    sorted.sort_by_key(|s| s.t_utc);
    let mut map: BTreeMap<i64, Bucket> = BTreeMap::new();

    for pair in sorted.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let dt = b.t_utc - a.t_utc;
        let key_b = b.t_utc.div_euclid(HOUR_S as i64) * HOUR_S as i64;
        if dt <= 0 || dt > MAX_DT {
            if dt > MAX_DT {
                *map.entry(key_b).or_insert(Bucket {
                    hour_utc: key_b,
                    ..Default::default()
                }) += 1; // dropped_gaps
            }
            continue;
        }
        let mut t0 = a.t_utc;
        while t0 < b.t_utc {
            let hour_end = (t0.div_euclid(HOUR_S as i64) + 1) * HOUR_S as i64;
            let seg_end = hour_end.min(b.t_utc);
            let len = (seg_end - t0) as u32;
            let key = t0.div_euclid(HOUR_S as i64) * HOUR_S as i64;
            let bk = map.entry(key).or_insert(Bucket {
                hour_utc: key,
                ..Default::default()
            });
            if let Some(w) = b.cpu_w {
                bk.cpu_uj += (w * len as f64 * 1e6) as u64;
                bk.cpu_covered_s += len;
            }
            if let Some(w) = b.gpu_w {
                bk.gpu_uj += (w * len as f64 * 1e6) as u64;
                bk.gpu_covered_s += len;
            }
            t0 = seg_end;
        }
    }
    map.into_values().collect()
}

impl std::ops::AddAssign<u32> for Bucket {
    fn add_assign(&mut self, n: u32) {
        self.dropped_gaps += n;
    }
}

/// R3: coverage of one component for a bucket of `expected_s`.
pub fn coverage(covered_s: u32, expected_s: u32) -> f64 {
    if expected_s == 0 {
        0.0
    } else {
        covered_s as f64 * 100.0 / expected_s as f64
    }
}

/// True length in seconds of the local civil day `date` (82800 / 86400 /
/// 90000 across DST).
pub fn day_expected_s(date: NaiveDate, tz: Tz) -> u32 {
    let start = local_midnight(date, tz);
    let end = local_midnight(date.checked_add_days(Days::new(1)).unwrap_or(date), tz);
    (end - start).max(0) as u32
}

/// 00:00 local, or the first hour that exists when DST skips midnight
/// (America/Santiago, Asia/Beirut). Falling back to 0 would turn a 23 h day
/// into a 12 000-slot chart.
fn local_midnight(date: NaiveDate, tz: Tz) -> i64 {
    (0..=3)
        .find_map(|h| {
            tz.with_ymd_and_hms(date.year(), date.month(), date.day(), h, 0, 0)
                .earliest()
        })
        .map(|dt| dt.timestamp())
        .unwrap_or(0)
}

pub fn day_of_hour(hour_utc: i64, tz: Tz) -> NaiveDate {
    tz.timestamp_opt(hour_utc, 0)
        .earliest()
        .map(|dt| dt.date_naive())
        .unwrap_or_else(|| NaiveDate::from_ymd_opt(1970, 1, 1).unwrap())
}

#[derive(Debug, Clone, PartialEq)]
pub struct DayAgg {
    pub date: NaiveDate,
    pub cpu_uj: u64,
    pub gpu_uj: u64,
    pub cpu_covered_s: u32,
    pub gpu_covered_s: u32,
    pub dropped_gaps: u32,
    pub expected_s: u32,
}

/// Render-time day grouping: every hour bucket belongs to exactly one local
/// day (the day of its UTC start). Nothing is stored.
pub fn group_days(hourly: &[Bucket], tz: Tz) -> Vec<DayAgg> {
    let mut map: BTreeMap<NaiveDate, DayAgg> = BTreeMap::new();
    for b in hourly {
        let d = day_of_hour(b.hour_utc, tz);
        let e = map.entry(d).or_insert_with(|| DayAgg {
            date: d,
            cpu_uj: 0,
            gpu_uj: 0,
            cpu_covered_s: 0,
            gpu_covered_s: 0,
            dropped_gaps: 0,
            expected_s: day_expected_s(d, tz),
        });
        e.cpu_uj += b.cpu_uj;
        e.gpu_uj += b.gpu_uj;
        e.cpu_covered_s += b.cpu_covered_s;
        e.gpu_covered_s += b.gpu_covered_s;
        e.dropped_gaps += b.dropped_gaps;
    }
    map.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(t: i64, cpu: Option<f64>, gpu: Option<f64>) -> Sample {
        Sample {
            t_utc: t,
            cpu_w: cpu,
            gpu_w: gpu,
            profile: None,
        }
    }

    #[test]
    fn boundary_split_moves_seconds_across_the_hour() {
        let h = 3_600_000_i64; // exact hour start
        // interval [h-10, h+5): 10 s belong to the earlier hour, 5 s to h
        let samples = vec![
            s(h - 10, Some(100.0), Some(50.0)),
            s(h + 5, Some(100.0), Some(50.0)),
        ];
        let buckets = rollup_hourly(&samples);
        assert_eq!(buckets.len(), 2);
        assert_eq!(buckets[0].hour_utc, h - 3600);
        assert_eq!(buckets[0].cpu_covered_s, 10);
        assert_eq!(buckets[0].cpu_uj, 1_000_000_000);
        assert_eq!(buckets[1].hour_utc, h);
        assert_eq!(buckets[1].cpu_covered_s, 5);
        assert_eq!(buckets[1].cpu_uj, 500_000_000);
    }

    #[test]
    fn gap_over_cap_is_dropped_not_counted() {
        let samples = vec![s(0, Some(100.0), None), s(16, Some(100.0), None)];
        let buckets = rollup_hourly(&samples);
        assert_eq!(buckets.len(), 1);
        assert_eq!(buckets[0].cpu_uj, 0);
        assert_eq!(buckets[0].dropped_gaps, 1);
    }

    #[test]
    fn empty_gpu_keeps_cpu_joules() {
        let samples = vec![s(0, Some(100.0), Some(10.0)), s(5, Some(100.0), None)];
        let buckets = rollup_hourly(&samples);
        assert_eq!(buckets[0].cpu_uj, 500_000_000);
        assert_eq!(buckets[0].gpu_uj, 0);
        assert_eq!(buckets[0].cpu_covered_s, 5);
        assert_eq!(buckets[0].gpu_covered_s, 0);
    }
}

/// One drawn bar. Owned by the render layer; `expected_s` is the slot's true
/// length (R3), which is what makes coverage honest for DST days.
#[derive(Debug, Clone, PartialEq)]
pub struct Slot {
    pub label: String,
    pub cpu_uj: u64,
    pub gpu_uj: u64,
    pub cpu_covered_s: u32,
    pub gpu_covered_s: u32,
    pub expected_s: u32,
    pub gap: bool,
}

/// An empty slot IS a gap: no data is never the same thing as zero energy.
impl Default for Slot {
    fn default() -> Self {
        Slot {
            label: String::new(),
            cpu_uj: 0,
            gpu_uj: 0,
            cpu_covered_s: 0,
            gpu_covered_s: 0,
            expected_s: 0,
            gap: true,
        }
    }
}

impl Slot {
    pub fn uj(&self) -> u64 {
        self.cpu_uj + self.gpu_uj
    }
    pub fn kwh(&self) -> f64 {
        self.uj() as f64 / 3.6e12
    }
    pub fn cpu_pct(&self) -> f64 {
        coverage(self.cpu_covered_s, self.expected_s)
    }
    pub fn gpu_pct(&self) -> f64 {
        coverage(self.gpu_covered_s, self.expected_s)
    }
    pub fn add(&mut self, o: &Slot) {
        self.cpu_uj += o.cpu_uj;
        self.gpu_uj += o.gpu_uj;
        self.cpu_covered_s += o.cpu_covered_s;
        self.gpu_covered_s += o.gpu_covered_s;
        self.expected_s += o.expected_s;
        self.gap = self.gap && o.gap;
    }
}

/// Today's bars: one per local hour of `date`. A 23 h or 25 h DST day yields
/// 23 or 25 slots, each 3600 s of real time (R3).
pub fn hour_slots(hourly: &[Bucket], date: NaiveDate, tz: Tz) -> Vec<Slot> {
    let start = local_midnight(date, tz);
    let end = local_midnight(date.checked_add_days(Days::new(1)).unwrap_or(date), tz);
    let n = ((end - start) / HOUR_S as i64).max(1) as usize;
    let mut out: Vec<Slot> = (0..n)
        .map(|i| {
            let t = start + i as i64 * HOUR_S as i64;
            let label = tz
                .timestamp_opt(t, 0)
                .earliest()
                .map(|dt| dt.format("%H:%M").to_string())
                .unwrap_or_default();
            Slot {
                label,
                expected_s: HOUR_S,
                ..Default::default()
            }
        })
        .collect();
    for b in hourly {
        if b.hour_utc < start || b.hour_utc >= end {
            continue;
        }
        let i = ((b.hour_utc - start) / HOUR_S as i64) as usize;
        if let Some(s) = out.get_mut(i) {
            let one = Slot {
                label: String::new(),
                cpu_uj: b.cpu_uj,
                gpu_uj: b.gpu_uj,
                cpu_covered_s: b.cpu_covered_s,
                gpu_covered_s: b.gpu_covered_s,
                expected_s: 0,
                gap: false,
            };
            s.add(&one);
            s.gap = false;
        }
    }
    out
}

/// One bar per local date in `from..=to`, gaps included.
pub fn day_slots(hourly: &[Bucket], from: NaiveDate, to: NaiveDate, tz: Tz) -> Vec<Slot> {
    let mut by_date: BTreeMap<NaiveDate, Slot> = BTreeMap::new();
    for a in group_days(hourly, tz) {
        let label = a.date.format("%Y-%m-%d").to_string();
        by_date.insert(
            a.date,
            Slot {
                label,
                cpu_uj: a.cpu_uj,
                gpu_uj: a.gpu_uj,
                cpu_covered_s: a.cpu_covered_s,
                gpu_covered_s: a.gpu_covered_s,
                expected_s: a.expected_s,
                gap: false,
            },
        );
    }
    let mut out = Vec::new();
    let mut d = from;
    while d <= to {
        match by_date.get(&d) {
            Some(s) => out.push(s.clone()),
            None => out.push(Slot {
                label: d.format("%Y-%m-%d").to_string(),
                expected_s: day_expected_s(d, tz),
                ..Default::default()
            }),
        }
        d = match d.checked_add_days(Days::new(1)) {
            Some(n) => n,
            None => break,
        };
    }
    out
}

/// R5 ladder, applied to a run of day bars: ≤48 days stay daily, then months,
/// then years. Labels are the date prefix, so grouping is a truncation.
pub fn resample(days: Vec<Slot>) -> Vec<Slot> {
    if days.len() <= MAX_BARS {
        return days;
    }
    let months = regroup(&days, 7);
    if months.len() <= MONTH_AFTER_DAYS {
        return months;
    }
    regroup(&days, 4)
}

fn regroup(slots: &[Slot], label_len: usize) -> Vec<Slot> {
    let mut out: Vec<Slot> = Vec::new();
    for s in slots {
        let key: String = s.label.chars().take(label_len).collect();
        match out.last_mut() {
            Some(last) if last.label == key => last.add(s),
            _ => {
                let mut n = Slot {
                    label: key,
                    ..Default::default()
                };
                n.add(s);
                out.push(n);
            }
        }
    }
    out
}

/// Today so far, for the live panel. `kwh` is `None` when no hour of today has
/// any data: a day with no records has no known energy, it does not have zero.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Today {
    pub kwh: Option<f64>,
    pub hours: usize,
}

pub fn today(hourly: &[Bucket], now: DateTime<Utc>, tz: Tz) -> Today {
    let slots = hour_slots(hourly, now.with_timezone(&tz).date_naive(), tz);
    let mut uj = 0u64;
    let mut hours = 0;
    for s in &slots {
        if !s.gap {
            uj += s.uj();
            hours += 1;
        }
    }
    Today {
        kwh: (hours > 0).then(|| uj as f64 / 3.6e12),
        hours,
    }
}
