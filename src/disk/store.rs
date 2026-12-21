//! The scans that are kept, a file each: `scans/20261220T221500Z.tsv`, named
//! for when it ended (UTC).
//!
//! A header of `key \t value` lines, then the tree in walking order, a line
//! each: depth, bytes, files (`-` for a file, `!` for a folder that did not
//! open) and name. Only `--scan` writes here.

use super::{Node, Scan, What, kinds};
use chrono::{DateTime, Datelike, NaiveDateTime, TimeZone};
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

/// First line of every file; another number is another format.
const VERSION: &str = "aegis-scan\t1";
const NAME: &str = "%Y%m%dT%H%M%SZ.tsv";
/// What the whole folder may take.
pub const LIMIT: u64 = 50 << 20;
/// The last scan of each of these days before today is kept,
const DAYS: i64 = 7;
/// and the last of each of these weeks before this one.
const WEEKS: i64 = 5;

/// A saved scan, before it is read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    pub at: i64,
    pub bytes: u64,
    pub path: PathBuf,
}

/// The saved scans, oldest first. Anything else in the folder is ignored.
pub fn list(dir: &Path) -> Vec<Saved> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    let mut all: Vec<Saved> = entries
        .filter_map(|e| {
            let name = e.file_name();
            let at = NaiveDateTime::parse_from_str(name.to_str()?, NAME).ok()?;
            Some(Saved {
                at: at.and_utc().timestamp(),
                bytes: e.metadata().ok()?.len(),
                path: e.path(),
            })
        })
        .collect();
    all.sort_by_key(|s| s.at);
    all
}

/// The scan at `path`; `None` when it is damaged or from another version.
pub fn load(path: &Path) -> Option<Scan> {
    parse(&fs::read_to_string(path).ok()?)
}

/// Writes `scan` whole or not at all, for the user's eyes only: it has the
/// names of their folders.
pub fn save(dir: &Path, scan: &Scan) -> io::Result<PathBuf> {
    let at = DateTime::from_timestamp(scan.at, 0)
        .ok_or_else(|| io::Error::other("the clock is out of range"))?;
    let path = dir.join(at.format(NAME).to_string());
    let new = dir.join("new");
    // a leftover may have another mode
    let _ = fs::remove_file(&new);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options.open(&new).and_then(|mut f| {
        f.write_all(text(scan).as_bytes())?;
        f.sync_all()
    });
    let done = written.and_then(|()| crate::data::store::replace(&new, &path));
    if done.is_err() {
        let _ = fs::remove_file(&new); // a full disk needs the room
    }
    done.map(|()| path)
}

/// Deletes the scans that `keep` does not want.
pub fn prune<Z: TimeZone>(dir: &Path, now: &DateTime<Z>) {
    let all = list(dir);
    let sizes: Vec<(i64, u64)> = all.iter().map(|s| (s.at, s.bytes)).collect();
    for (scan, keep) in all.iter().zip(keep(&sizes, now, LIMIT)) {
        if !keep {
            let _ = fs::remove_file(&scan.path);
        }
    }
}

/// Which of the scans, given as `(time, bytes)` oldest first, stay: the last
/// of each day for a week and of each week for five, so that there is one
/// from about a day, a week and a month ago however often it is scanned. Past
/// `limit` the oldest go too, never the last one.
pub fn keep<Z: TimeZone>(scans: &[(i64, u64)], now: &DateTime<Z>, limit: u64) -> Vec<bool> {
    let tz = now.timezone();
    let day = |t: i64| {
        let at = tz.timestamp_opt(t, 0).single();
        at.map_or(0, |d| i64::from(d.date_naive().num_days_from_ce()))
    };
    let week = |day: i64| (day - 1).div_euclid(7); // day 1 was a Monday
    let today = day(now.timestamp());
    let mut left = limit;
    let mut newer: Option<i64> = None; // the day of the one after this one
    let mut keep = vec![false; scans.len()];
    for (i, &(at, bytes)) in scans.iter().enumerate().rev() {
        let d = day(at);
        let last_of_day = newer.is_none_or(|n| n != d);
        let last_of_week = newer.is_none_or(|n| week(n) != week(d));
        newer = Some(d);
        let wanted = last_of_day && today - d <= DAYS
            || last_of_week && week(today) - week(d) <= WEEKS
            || i + 1 == scans.len();
        if !wanted {
            continue;
        }
        if bytes > left && i + 1 != scans.len() {
            break; // nor any older one
        }
        left = left.saturating_sub(bytes);
        keep[i] = true;
    }
    keep
}

/// The file's text.
pub fn text(scan: &Scan) -> String {
    let mut out = String::with_capacity(scan.nodes.len() * 40 + 200);
    let kinds = scan.kinds.map(|b| b.to_string()).join(" ");
    let _ = writeln!(
        out,
        "{VERSION}\nat\t{}\nused\t{}\nfiles\t{}\ndenied\t{}\nkinds\t{kinds}\nnodes\t{}",
        scan.at,
        scan.used,
        scan.files,
        scan.denied,
        scan.nodes.len()
    );
    for n in &scan.nodes {
        let _ = write!(out, "{}\t{}\t", n.depth, n.bytes);
        let _ = match n.what {
            What::Folder { files } => write!(out, "{files}"),
            What::File => write!(out, "-"),
            What::Denied => write!(out, "!"),
        };
        let _ = writeln!(out, "\t{}", n.name);
    }
    out
}

/// The scan in a file's text, only if all of it is there and holds together.
pub fn parse(text: &str) -> Option<Scan> {
    fn field<'a>(lines: &mut std::str::Lines<'a>, key: &str) -> Option<&'a str> {
        lines.next()?.strip_prefix(key)?.strip_prefix('\t')
    }
    let mut lines = text.lines();
    // a last line without its end may be half a line
    if !text.ends_with('\n') || lines.next()? != VERSION {
        return None;
    }
    let mut scan = Scan {
        at: field(&mut lines, "at")?.parse().ok()?,
        used: field(&mut lines, "used")?.parse().ok()?,
        files: field(&mut lines, "files")?.parse().ok()?,
        denied: field(&mut lines, "denied")?.parse().ok()?,
        ..Scan::default()
    };
    let kinds: Result<Vec<u64>, _> = field(&mut lines, "kinds")?
        .split(' ')
        .map(str::parse)
        .collect();
    scan.kinds = <[u64; kinds::N]>::try_from(kinds.ok()?).ok()?;
    let count: usize = field(&mut lines, "nodes")?.parse().ok()?;

    // the deepest a line may be, after the one before it
    let mut deepest = 0;
    for line in lines {
        let mut f = line.split('\t');
        let depth: u16 = f.next()?.parse().ok()?;
        let bytes = f.next()?.parse().ok()?;
        let what = match f.next()? {
            "-" => What::File,
            "!" => What::Denied,
            n => What::Folder {
                files: n.parse().ok()?,
            },
        };
        let name = f.next()?.to_string();
        let root = scan.nodes.is_empty();
        if depth > deepest || root != (depth == 0) || f.next().is_some() {
            return None;
        }
        deepest = depth.saturating_add(u16::from(matches!(what, What::Folder { .. })));
        scan.nodes.push(Node {
            depth,
            bytes,
            what,
            name,
        });
    }
    (scan.nodes.len() == count && count > 0).then_some(scan)
}
