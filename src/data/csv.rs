//! The only CSV reader in the program (Canonical Rule R2).
//!
//! `epoch,cpu_w,gpu_w[,profile]` — an EMPTY field means *unknown*; a literal
//! `0.0` is a *real measurement*. A non-numeric epoch drops the row; a
//! non-numeric watt becomes `None` for that component only, keeping the
//! other joules. Only the final line may be dropped, and only when
//! unterminated (mid-write by the producer).

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub t_utc: i64,
    pub cpu_w: Option<f64>,
    pub gpu_w: Option<f64>,
    pub profile: Option<String>,
}

pub fn parse_line(line: &str) -> Option<Sample> {
    let f: Vec<&str> = line.split(',').collect();
    if f.len() < 3 {
        return None;
    }
    let t = f[0].trim().parse::<i64>().ok()?;
    let watt = |s: &str| s.trim().parse::<f64>().ok();
    Some(Sample {
        t_utc: t,
        cpu_w: watt(f[1]),
        gpu_w: watt(f[2]),
        profile: f
            .get(3)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
    })
}

fn to_samples(text: &str) -> Vec<Sample> {
    let unterminated = !text.is_empty() && !text.ends_with('\n');
    let mut lines: Vec<&str> = text.lines().collect();
    if unterminated {
        lines.pop(); // only the final line may be incomplete
    }
    lines
        .iter()
        .filter(|l| !l.starts_with("epoch,"))
        .filter_map(|l| parse_line(l))
        .collect()
}

/// All rows with `t_utc > watermark` (plus the full-scan fold path uses
/// [`rows_all`]). The raw file is bounded by R4 to ~2 days ≈ 35 k rows, so a
/// full read is the honest cost here.
pub fn rows_since(path: &Path, watermark: i64) -> Vec<Sample> {
    rows_all(path)
        .into_iter()
        .filter(|s| s.t_utc > watermark)
        .collect()
}

pub fn rows_all(path: &Path) -> Vec<Sample> {
    let mut buf = String::new();
    match File::open(path) {
        Ok(mut f) => {
            if f.read_to_string(&mut buf).is_err() {
                return Vec::new();
            }
        }
        Err(_) => return Vec::new(),
    }
    to_samples(&buf)
}

/// Last `n` rows, read from the tail (live panel path).
pub fn tail_rows(path: &Path, n: usize) -> Vec<Sample> {
    let mut f = match File::open(path) {
        Ok(f) => f,
        Err(_) => return Vec::new(),
    };
    let size = match f.metadata() {
        Ok(m) => m.len(),
        Err(_) => return Vec::new(),
    };
    let window = (n as u64 + 2) * 64; // generous fixed window, rows are ~32 B
    let start = size.saturating_sub(window.max(4096));
    if f.seek(SeekFrom::Start(start)).is_err() {
        return Vec::new();
    }
    let mut buf = Vec::new();
    if f.read_to_end(&mut buf).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&buf).into_owned();
    // If we started mid-file, the first partial line is not "the final line"
    // and must be dropped as garbage instead.
    let mut samples = if start > 0 {
        let cut = text.find('\n').map(|i| &text[i + 1..]).unwrap_or("");
        to_samples(cut)
    } else {
        to_samples(&text)
    };
    if samples.len() > n {
        samples.drain(0..samples.len() - n);
    }
    samples
}
