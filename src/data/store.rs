//! Persistence of derived data. Single-writer invariant: only `--ingest`
//! calls the write functions; the TUI uses the read functions only.

use crate::data::bucket::{Bucket, ProfileHour};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum LoadError {
    Corrupt,
    /// There may be a history, but it cannot be read right now.
    Io(io::Error),
}

/// Renames `from` over `to`. On Windows an antivirus or indexer can hold a
/// fresh file for a moment, so a refusal is retried.
pub fn replace(from: &Path, to: &Path) -> io::Result<()> {
    let mut tries = if cfg!(windows) { 10 } else { 0 };
    loop {
        match fs::rename(from, to) {
            Err(e) if tries > 0 && e.kind() != io::ErrorKind::NotFound => {
                tries -= 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            done => return done,
        }
    }
}

pub struct Store {
    pub dir: PathBuf,
}

impl Store {
    pub fn hourly_path(&self) -> PathBuf {
        self.dir.join("hourly.tsv")
    }
    pub fn bak_path(&self) -> PathBuf {
        self.dir.join("hourly.tsv.bak")
    }
    /// Next to `hourly.tsv` and not in it: older versions take a line
    /// with more columns for a corrupt history.
    pub fn profiles_path(&self) -> PathBuf {
        self.dir.join("profiles.tsv")
    }
    pub fn state_path(&self) -> PathBuf {
        self.dir.join("ingest.state")
    }
    pub fn lock_path(&self) -> PathBuf {
        self.dir.join("hourly.tsv.lock")
    }
    fn corrupt_path(&self, now_epoch: i64) -> PathBuf {
        self.dir.join(format!("hourly.tsv.corrupt-{now_epoch}"))
    }

    /// Parse `hourly.tsv`. Any malformed line marks the whole file corrupt
    /// (quarantine is ingest's job, never the TUI's).
    pub fn load_hourly(&self) -> Result<Vec<Bucket>, LoadError> {
        let text = match fs::read_to_string(self.hourly_path()) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            // read, but not text: damaged, and trying again will not help
            Err(e) if e.kind() == io::ErrorKind::InvalidData => return Err(LoadError::Corrupt),
            Err(e) => return Err(LoadError::Io(e)),
        };
        let mut out = Vec::new();
        for line in text.lines() {
            if line.is_empty() {
                continue;
            }
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() != 6 {
                return Err(LoadError::Corrupt);
            }
            let parse = |s: &str| s.parse::<u64>().ok();
            match (
                parse(f[0]),
                parse(f[1]),
                parse(f[2]),
                parse(f[3]),
                parse(f[4]),
                parse(f[5]),
            ) {
                (Some(h), Some(c), Some(g), Some(cc), Some(gc), Some(dg)) => out.push(Bucket {
                    hour_utc: h as i64,
                    cpu_uj: c,
                    gpu_uj: g,
                    cpu_covered_s: cc as u32,
                    gpu_covered_s: gc as u32,
                    dropped_gaps: dg as u32,
                }),
                _ => return Err(LoadError::Corrupt),
            }
        }
        Ok(out)
    }

    /// Canonical sorted write: tmp → copy the previous file to `.bak` → rename
    /// over it. `hourly.tsv` is whole at every step, so a power cut never
    /// leaves the next fold without a history.
    pub fn save_hourly(&self, buckets: &[Bucket]) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let mut sorted: Vec<&Bucket> = buckets.iter().collect();
        sorted.sort_by_key(|b| b.hour_utc);
        let mut body = String::with_capacity(sorted.len() * 48);
        for b in sorted {
            body.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\t{}\n",
                b.hour_utc, b.cpu_uj, b.gpu_uj, b.cpu_covered_s, b.gpu_covered_s, b.dropped_gaps
            ));
        }
        let tmp = self.write_tmp("hourly.tsv.tmp", &body)?;
        if self.hourly_path().exists() {
            let _ = fs::copy(self.hourly_path(), self.bak_path());
        }
        replace(&tmp, &self.hourly_path())
    }

    fn write_tmp(&self, name: &str, body: &str) -> io::Result<PathBuf> {
        let tmp = self.dir.join(name);
        let mut f = fs::File::create(&tmp)?;
        f.write_all(body.as_bytes())?;
        f.sync_all()?; // on disk before it takes the old one's place
        Ok(tmp)
    }

    /// A damaged line is skipped: it costs that line, not the history.
    pub fn load_profiles(&self) -> io::Result<Vec<ProfileHour>> {
        let bytes = match fs::read(self.profiles_path()) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let parse = |line: &str| {
            let f: Vec<&str> = line.split('\t').collect();
            let [hour, profile, covered, cpu, gpu] = f[..] else {
                return None;
            };
            Some(ProfileHour {
                hour_utc: hour.parse().ok()?,
                profile: profile.into(),
                covered_s: covered.parse().ok()?,
                cpu_uj: cpu.parse().ok()?,
                gpu_uj: gpu.parse().ok()?,
            })
        };
        let text = String::from_utf8_lossy(&bytes);
        Ok(text.lines().filter_map(parse).collect())
    }

    /// Writes them in the order given: by hour, then by name.
    pub fn save_profiles(&self, profiles: &[ProfileHour]) -> io::Result<()> {
        let body: String = profiles
            .iter()
            .map(|p| {
                format!(
                    "{}\t{}\t{}\t{}\t{}\n",
                    p.hour_utc, p.profile, p.covered_s, p.cpu_uj, p.gpu_uj
                )
            })
            .collect();
        replace(
            &self.write_tmp("profiles.tsv.tmp", &body)?,
            &self.profiles_path(),
        )
    }

    pub fn load_state(&self) -> Option<i64> {
        let t = fs::read_to_string(self.state_path()).ok()?;
        t.trim().parse::<i64>().ok()
    }

    pub fn save_state(&self, watermark: i64) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let tmp = self.dir.join("ingest.state.tmp");
        fs::write(&tmp, format!("{watermark}\n"))?;
        replace(&tmp, &self.state_path())
    }

    pub fn quarantine_hourly(&self, now_epoch: i64) -> io::Result<PathBuf> {
        let dst = self.corrupt_path(now_epoch);
        replace(&self.hourly_path(), &dst)?;
        Ok(dst)
    }
}

/// Non-blocking best-effort lock (no external deps): create-new pid file;
/// an existing fresh lock (< 15 min) means another ingest is running. An older
/// one was left by a fold that died, and is removed; so is one from the future
/// (the clock was ahead, then corrected).
pub fn acquire_lock(path: &Path, now_epoch: i64) -> io::Result<bool> {
    if let Ok(meta) = fs::metadata(path) {
        let fresh = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| (now_epoch - d.as_secs() as i64).abs() < 900)
            .unwrap_or(false);
        if fresh {
            return Ok(false);
        }
        fs::remove_file(path)?;
    }
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(mut f) => {
            let _ = writeln!(&mut f, "{}", std::process::id());
            Ok(true)
        }
        Err(_) => Ok(false),
    }
}

pub fn release_lock(path: &Path) {
    let _ = fs::remove_file(path);
}
