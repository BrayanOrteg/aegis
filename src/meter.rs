//! The raw CSV's writer side, as `meter/power-meter` does it on Linux: rows
//! appended every 5 s, and the R4 pruner. Used by the Windows sampler
//! (`src/bin/power-meter.rs`); nothing here is Windows-only, so the tests run
//! everywhere.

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
    crate::data::store::replace(&tmp, csv)
}
