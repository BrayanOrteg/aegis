//! The fold. `--ingest` entry point and ONLY writer of derived data.
//!
//! Semantics (design doc TP §1 / R4):
//! - fold scope = hours containing at least one row with `epoch > W`
//! - each touched hour is recomputed WHOLE from every raw row inside its
//!   `[hour_start, hour_end)` and REPLACED by key — never summed, no guard:
//!   whole-recompute + replace is idempotent by construction, and the
//!   fold-aware pruner guarantees raw covers every hour it can touch
//! - commit order under lock: `hourly.tsv` (canonical, `.bak` rotated) →
//!   `ingest.state`; a crash before the state update re-folds the same hours
//!   to the same values next run
//! - corrupt `hourly.tsv` → quarantine + rebuild from raw; history older
//!   than raw is flagged lost (never silent)
//! - unreadable `hourly.tsv`, or any write failure → Err, W unmoved

use super::bucket::{Bucket, rollup_hourly};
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

    // hours touched = distinct hours containing a row newer than W, PLUS the
    // preceding hour: a straddling interval [prev_t, t) charges its first
    // seconds to the earlier hour, so that hour must be recomputed whole too.
    let mut touched: std::collections::BTreeSet<i64> = Default::default();
    for r in &rows {
        if r.t_utc > w_old {
            let key = r.t_utc.div_euclid(3600) * 3600;
            touched.insert(key);
            touched.insert(key - 3600);
        }
    }
    let mut replaced = 0usize;
    for b in &fresh {
        if touched.contains(&b.hour_utc) {
            existing.insert(b.hour_utc, b.clone());
            replaced += 1;
        }
    }

    let w_new = last_row_t.max(w_old);
    store
        .save_hourly(&existing.into_values().collect::<Vec<_>>())
        .map_err(IngestError::Write)?;
    store.save_state(w_new).map_err(IngestError::Write)?;

    Ok(Report {
        touched_hours: replaced,
        watermark: w_new,
        history_lost_before: if rebuilt { Some(w_old) } else { None },
        skipped_locked: false,
    })
}
