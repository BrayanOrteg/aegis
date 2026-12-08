//! The raw CSV's writer side, as `meter/power-meter` does it on Linux: rows
//! appended every 5 s, and the R4 pruner. Used by the Windows sampler
//! (`src/bin/power-meter.rs`); nothing here is Windows-only, so the tests run
//! everywhere.

use crate::data::store::{Store, replace};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

pub const HEADER: &str = "epoch,cpu_w,gpu_w,profile";
const KEEP_S: i64 = 2 * 86_400;

/// One sample. `None` is an empty field (unknown), never a zero.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reading {
    pub cpu_w: Option<f64>,
    pub gpu_w: Option<f64>,
    pub profile: Option<&'static str>,
}

/// Makes the file ready to append to: the header, and no half-written last
/// row (a power cut), which the next row would otherwise be glued to.
pub fn prepare(csv: &Path) -> io::Result<()> {
    if let Some(dir) = csv.parent() {
        fs::create_dir_all(dir)?;
    }
    let body = match fs::read(csv) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    let whole = body.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
    if whole == 0 {
        return fs::write(csv, format!("{HEADER}\n"));
    }
    if whole < body.len() {
        OpenOptions::new()
            .write(true)
            .open(csv)?
            .set_len(whole as u64)?;
    }
    Ok(())
}

/// Nothing measured, nothing written.
pub fn append(csv: &Path, epoch: i64, r: &Reading) -> io::Result<()> {
    if r.cpu_w.is_none() && r.gpu_w.is_none() {
        return Ok(());
    }
    let watts = |w: Option<f64>| w.map_or_else(String::new, |w| format!("{w:.1}"));
    let row = format!(
        "{epoch},{},{},{}\n",
        watts(r.cpu_w),
        watts(r.gpu_w),
        r.profile.unwrap_or_default()
    );
    OpenOptions::new()
        .append(true)
        .open(csv)?
        .write_all(row.as_bytes())
}

/// R4: keeps rows from `min(now - 2 d, W)` on; `W` is the fold's watermark.
pub fn prune(csv: &Path, now: i64, watermark: Option<i64>) -> io::Result<()> {
    let two_days = now - KEEP_S;
    let cutoff = watermark.map_or(two_days, |w| w.min(two_days));
    let body = String::from_utf8_lossy(&fs::read(csv)?).into_owned();
    let mut out = format!("{HEADER}\n");
    for line in body.lines() {
        let epoch = line.split(',').next().and_then(|t| t.parse::<i64>().ok());
        if epoch.is_some_and(|t| t >= cutoff) {
            out.push_str(line);
            out.push('\n');
        }
    }
    if out == body {
        return Ok(());
    }
    let tmp = csv.with_extension("csv.tmp");
    fs::write(&tmp, out)?;
    replace(&tmp, csv)
}

/// More than this ahead of the clock is a wrong date, not a small correction.
const AHEAD_S: i64 = 60;

/// Repairs what was recorded while the clock ran ahead.
///
/// A PC that also boots Linux starts Windows hours ahead (each reads the
/// hardware clock its own way) until Windows syncs. The rows from the future
/// leave the fold's watermark there too, and nothing new would be folded until
/// the clock caught up. They are real measurements with a wrong date, so they
/// move back by `ahead` seconds; one that still lands in the future is dropped.
/// Then the fold starts again from the first moved row.
///
/// Anything further ahead than `ahead` means that it is today's date that is
/// wrong (an empty clock battery), not the history's: nothing is touched. The
/// files as they were stay next to the new ones, as `*.before-repair`.
///
/// Returns whether there was anything to repair.
pub fn rewind(csv: &Path, store: &Store, now: i64, ahead: i64) -> io::Result<bool> {
    let limit = now + AHEAD_S;
    let body = String::from_utf8_lossy(&fs::read(csv)?).into_owned();
    let mut rows: Vec<(i64, &str)> = body
        .lines()
        .filter_map(|l| {
            let (t, rest) = l.split_once(',')?;
            Some((t.parse().ok()?, rest))
        })
        .collect();
    let future = rows.iter().any(|r| r.0 > limit);
    let stuck = store.load_state().is_some_and(|w| w > limit);
    if !future && !stuck {
        return Ok(false);
    }
    // Before touching anything: an unreadable history stops the repair.
    let mut hours = store
        .load_hourly()
        .map_err(|e| io::Error::other(format!("{e:?}")))?;
    let mut profiles = store.load_profiles()?;

    let newest = rows
        .iter()
        .map(|r| r.0)
        .chain(hours.iter().map(|b| b.hour_utc))
        .chain(store.load_state())
        .max();
    if newest > Some(limit + ahead) {
        return Ok(false);
    }
    for f in [csv, &store.dir.join("hourly.tsv")] {
        if f.exists() {
            let mut copy = f.as_os_str().to_owned();
            copy.push(".before-repair");
            fs::copy(f, copy)?;
        }
    }

    let mut first = None;
    for r in rows.iter_mut().filter(|r| r.0 > limit) {
        r.0 -= ahead;
        if r.0 <= now {
            first = Some(first.map_or(r.0, |f: i64| f.min(r.0)));
        }
    }
    rows.retain(|r| r.0 <= limit);
    rows.sort_by_key(|r| r.0);
    rows.dedup_by_key(|r| r.0);
    if future {
        let mut out = format!("{HEADER}\n");
        for (t, rest) in &rows {
            out += &format!("{t},{rest}\n");
        }
        let tmp = csv.with_extension("csv.tmp");
        fs::write(&tmp, out)?;
        replace(&tmp, csv)?;
    }

    hours.retain(|b| b.hour_utc <= now);
    profiles.retain(|p| p.hour_utc <= now);
    // Where to fold again from. An hour is recomputed whole, so never one that
    // the pruner may have cut into.
    let oldest = rows.first().map_or(now, |r| r.0);
    let whole = if oldest < now - KEEP_S + 7200 {
        oldest + 7200
    } else {
        oldest - 1
    };
    // Rows written after the clock was fixed wait behind the watermark too.
    let last_hour = hours.last().map_or(whole, |b| b.hour_utc - 1);
    let from = first.map_or(last_hour, |f| last_hour.min(f - 1)).max(whole);
    store.save_hourly(&hours)?;
    store.save_profiles(&profiles)?;
    store.save_state(from)?;
    Ok(true)
}
