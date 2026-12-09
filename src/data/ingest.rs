//! The fold. `--ingest` entry point and ONLY writer of derived data.
//!
//! Semantics (design doc TP §1 / R4):
//! - fold scope = every hour the raw rows cover, not only those after W: rows
//!   can arrive behind W when the clock was ahead and then got corrected (dual
//!   boot), and a quarantined history is rebuilt from all there is
//! - each hour is recomputed WHOLE from its raw rows and REPLACED by key, never
//!   summed, so folding twice changes nothing. The one exception: an hour the
//!   pruner already cut into covers less than what is stored, and stays
//! - W (the newest row folded) only tells the pruner what it may drop
//! - commit order under lock: `hourly.tsv` (canonical, `.bak` rotated) →
//!   `profiles.tsv` (the same hours by power profile) → `ingest.state`; a crash before the state update re-folds the same hours
//!   to the same values next run
//! - corrupt `hourly.tsv` → quarantine + rebuild from raw; history older
//!   than raw is flagged lost (never silent)
//! - unreadable `hourly.tsv`, or any write failure → Err, W unmoved

use super::bucket::{Bucket, ProfileHour, rollup_hourly, rollup_profiles};
use super::clock::Clock;
use super::csv;
use super::store::{self, LoadError, Store};
use std::collections::BTreeMap;
use std::io;
use std::path::Path;

#[derive(Debug, PartialEq)]
pub struct Report {
    pub touched_hours: usize,
    pub watermark: i64,
    pub history_lost_before: Option<i64>,
    pub skipped_locked: bool,
}

#[derive(Debug)]
pub enum IngestError {
    /// The history exists but cannot be read: folding now would replace it.
    Read(io::Error),
    Write(io::Error),
}

pub fn run(csv_path: &Path, store: &Store, clock: &dyn Clock) -> Result<Report, IngestError> {
    let now = clock.now().timestamp();
    // First run on a fresh machine: the data dir does not exist yet, and
    // without it the lock file cannot be created (which reads as "locked").
    std::fs::create_dir_all(&store.dir).map_err(IngestError::Write)?;
    let locked = store::acquire_lock(&store.lock_path(), now).unwrap_or(false);
    if !locked {
        return Ok(Report {
            touched_hours: 0,
            watermark: store.load_state().unwrap_or(0),
            history_lost_before: None,
            skipped_locked: true,
        });
    }
    let result = fold(csv_path, store, now);
    store::release_lock(&store.lock_path());
    result
}

fn fold(csv_path: &Path, store: &Store, now: i64) -> Result<Report, IngestError> {
    let rows = csv::rows_all(csv_path);
    let w_old = store.load_state().unwrap_or(0);

    let mut existing: BTreeMap<i64, Bucket> = match store.load_hourly() {
        Ok(b) => b.into_iter().map(|b| (b.hour_utc, b)).collect(),
        Err(LoadError::Io(e)) => return Err(IngestError::Read(e)),
        Err(LoadError::Corrupt) => {
            // quarantine + rebuild from raw; anything older than raw is lost
            let _ = store.quarantine_hourly(now);
            BTreeMap::new()
        }
    };
    let rebuilt = existing.is_empty() && w_old > 0;

    let fresh = rollup_hourly(&rows);
    let last_row_t = rows.iter().map(|r| r.t_utc).max().unwrap_or(w_old);

    let covered = |b: &Bucket| b.cpu_covered_s + b.gpu_covered_s;
    let mut replaced = 0usize;
    for b in fresh {
        let old = existing.get(&b.hour_utc);
        if old.is_none_or(|old| *old != b && covered(&b) >= covered(old)) {
            existing.insert(b.hour_utc, b);
            replaced += 1;
        }
    }

    let w_new = last_row_t.max(w_old);
    store
        .save_hourly(&existing.into_values().collect::<Vec<_>>())
        .map_err(IngestError::Write)?;
    fold_profiles(&rows, store)?;
    store.save_state(w_new).map_err(IngestError::Write)?;

    Ok(Report {
        touched_hours: replaced,
        watermark: w_new,
        history_lost_before: if rebuilt { Some(w_old) } else { None },
        skipped_locked: false,
    })
}

/// The rules of `hourly.tsv`: an hour is replaced whole, unless the raw rows
/// left cover less of it than what is stored.
fn fold_profiles(rows: &[csv::Sample], store: &Store) -> Result<(), IngestError> {
    let by_hour = |all: Vec<ProfileHour>| {
        let mut hours: BTreeMap<i64, Vec<ProfileHour>> = BTreeMap::new();
        for p in all {
            hours.entry(p.hour_utc).or_default().push(p);
        }
        hours
    };
    let covered = |hour: &[ProfileHour]| hour.iter().map(|p| p.covered_s).sum::<u32>();
    let mut stored = by_hour(store.load_profiles().map_err(IngestError::Read)?);
    for (hour, fresh) in by_hour(rollup_profiles(rows)) {
        if stored
            .get(&hour)
            .is_none_or(|old| covered(&fresh) >= covered(old))
        {
            stored.insert(hour, fresh);
        }
    }
    let all: Vec<ProfileHour> = stored.into_values().flatten().collect();
    store.save_profiles(&all).map_err(IngestError::Write)
}
