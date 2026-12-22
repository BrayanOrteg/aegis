//! Free space over time: one row in `space.tsv` per fold (every 10 min).
//!
//! `epoch, volume, total, free, available`, in bytes. `free` counts the blocks
//! reserved for root and `available` does not: used is `total - free`. Rows
//! are only appended, so after a clock correction they may be out of order,
//! and a power cut can leave a short one.

use crate::hw::Space;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

pub use os::system_volume;

pub fn record(dir: &Path, now: i64) -> io::Result<()> {
    let (volume, s) = system_volume()?;
    fs::create_dir_all(dir)?;
    let mut f = OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .open(dir.join("space.tsv"))?;
    let mut last = *b"\n";
    if f.metadata()?.len() > 0 {
        f.seek(SeekFrom::End(-1))?;
        f.read_exact(&mut last)?;
    }
    let newline = if last == *b"\n" { "" } else { "\n" };
    let row = format!(
        "{newline}{now}\t{volume}\t{}\t{}\t{}\n",
        s.total, s.free, s.available
    );
    f.write_all(row.as_bytes())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    pub t: i64,
    pub space: Space,
}

/// The rows of `dir/space.tsv`, oldest first. No file: no rows.
pub fn load(dir: &Path, now: i64) -> Vec<Row> {
    let Ok(data) = fs::read(dir.join("space.tsv")) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&data);
    let mut rows = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() != 5 {
            continue;
        }
        let (Ok(t), Ok(total), Ok(free), Ok(available)) = (
            f[0].parse::<i64>(),
            f[2].parse::<u64>(),
            f[3].parse::<u64>(),
            f[4].parse::<u64>(),
        ) else {
            continue;
        };
        if t <= 0 || t > now || total == 0 || free > total {
            continue;
        }
        rows.push((
            f[1],
            Row {
                t,
                space: Space {
                    total,
                    free,
                    available,
                },
            },
        ));
    }
    let Some(&(volume, _)) = rows.last() else {
        return Vec::new();
    };
    let mut out: Vec<Row> = rows
        .into_iter()
        .filter(|(v, _)| *v == volume)
        .map(|(_, r)| r)
        .collect();
    out.sort_by_key(|r| r.t);
    out
}

/// How much more (or less, negative) is used at `now`, given as `used` bytes,
/// than a day before: `None` without a row between 20 and 48 hours old.
pub fn since_yesterday(rows: &[Row], used: u64, now: i64) -> Option<i64> {
    const HOUR: i64 = 3600;
    let day = rows
        .iter()
        .filter(|r| (20 * HOUR..=48 * HOUR).contains(&(now - r.t)))
        .min_by_key(|r| (now - r.t - 24 * HOUR).abs())?;
    Some(used as i64 - (day.space.total - day.space.free) as i64)
}

/// What could be used one, two… days before `now`, up to `days`, each at about
/// this time of its day; `None` when nothing was noted then.
pub fn days_before(rows: &[Row], now: i64, days: i64) -> Vec<Option<u64>> {
    const HOUR: i64 = 3600;
    let near = |k: i64| {
        let ages = (24 * k - 4) * HOUR..(24 * k + 20) * HOUR;
        rows.iter()
            .filter(|r| ages.contains(&(now - r.t)))
            .min_by_key(|r| (now - r.t - 24 * k * HOUR).abs())
    };
    (1..=days)
        .map(|k| near(k).map(|r| r.space.available))
        .collect()
}

#[cfg(not(windows))]
mod os {
    use crate::hw::Space;

    pub fn system_volume() -> std::io::Result<(String, Space)> {
        let v = rustix::fs::statvfs("/")?;
        let space = Space {
            total: v.f_blocks * v.f_frsize,
            free: v.f_bfree * v.f_frsize,
            available: v.f_bavail * v.f_frsize,
        };
        Ok(("/".into(), space))
    }
}

#[cfg(windows)]
mod os {
    use crate::hw::Space;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    pub fn system_volume() -> std::io::Result<(String, Space)> {
        let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()) + "\\";
        let wide: Vec<u16> = drive.encode_utf16().chain([0]).collect();
        let (mut available, mut total, mut free) = (0u64, 0u64, 0u64);
        // SAFETY: `wide` ends in NUL and the three outputs outlive the call.
        let ok =
            unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut available, &mut total, &mut free) };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        let space = Space {
            total,
            free,
            available,
        };
        Ok((drive, space))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    const H: i64 = 3600;

    fn write(dir: &Path, bytes: impl AsRef<[u8]>) {
        fs::write(dir.join("space.tsv"), bytes).unwrap();
    }

    fn row(t: i64, total: u64, free: u64) -> Row {
        Row {
            t,
            space: Space {
                total,
                free,
                available: free,
            },
        }
    }

    #[test]
    fn a_day_without_rows_has_nothing_to_say() {
        let now = 100 * 24 * H;
        let rows = [
            row(now - 73 * H, 100, 9),
            row(now - 70 * H, 100, 8),
            row(now - 25 * H, 100, 5),
            row(now - 21 * H, 100, 4),
            row(now - H, 100, 1),
        ];
        assert_eq!(
            days_before(&rows, now, 4),
            [Some(5), None, Some(9), None],
            "the nearest to the same hour"
        );
    }

    #[test]
    fn missing_file_has_no_rows() {
        let dir = tempdir().unwrap();
        assert!(load(dir.path(), 1000).is_empty());
    }

    #[test]
    fn short_and_long_lines_are_skipped() {
        let dir = tempdir().unwrap();
        write(
            dir.path(),
            "100\t/\t1000\t400\n100\t/\t1000\t400\t400\textra\n200\t/\t1000\t400\t400\n",
        );
        assert_eq!(load(dir.path(), 1000), vec![row(200, 1000, 400)]);
    }

    #[test]
    fn garbage_bytes_are_skipped() {
        let dir = tempdir().unwrap();
        write(
            dir.path(),
            b"\xff\xfe broken\n200\t/\t1000\t400\t400\n\x80\x81\n",
        );
        assert_eq!(load(dir.path(), 1000), vec![row(200, 1000, 400)]);
    }

    #[test]
    fn future_rows_are_skipped() {
        let dir = tempdir().unwrap();
        write(
            dir.path(),
            "1000\t/\t1000\t400\t400\n2000\t/\t1000\t400\t400\n",
        );
        assert_eq!(load(dir.path(), 1500), vec![row(1000, 1000, 400)]);
    }

    #[test]
    fn out_of_order_rows_are_sorted_stably() {
        let dir = tempdir().unwrap();
        write(
            dir.path(),
            "300\t/\t1000\t300\t300\n100\t/\t1000\t500\t500\n200\t/\t1000\t400\t400\n200\t/\t1000\t450\t450\n",
        );
        assert_eq!(
            load(dir.path(), 1000),
            vec![
                row(100, 1000, 500),
                row(200, 1000, 400),
                row(200, 1000, 450),
                row(300, 1000, 300),
            ]
        );
    }

    #[test]
    fn other_volume_is_dropped() {
        let dir = tempdir().unwrap();
        write(
            dir.path(),
            "100\t/a\t1000\t400\t400\n200\t/b\t1000\t400\t400\n300\t/a\t1000\t300\t300\n",
        );
        assert_eq!(
            load(dir.path(), 1000),
            vec![row(100, 1000, 400), row(300, 1000, 300)]
        );
    }

    #[test]
    fn since_yesterday_picks_closest_to_24h() {
        let now = 100 * H;
        let rows = vec![row(now - 23 * H, 1000, 600), row(now - 30 * H, 1000, 400)];
        assert_eq!(since_yesterday(&rows, 900, now), Some(500));
    }

    #[test]
    fn since_yesterday_none_without_a_rows_between_20_and_48h() {
        let now = 100 * H;
        assert_eq!(
            since_yesterday(&[row(now - 19 * H, 1000, 600)], 900, now),
            None
        );
        assert_eq!(
            since_yesterday(&[row(now - 49 * H, 1000, 600)], 900, now),
            None
        );
    }

    #[test]
    fn since_yesterday_negative_when_space_was_freed() {
        let now = 100 * H;
        let rows = vec![row(now - 24 * H, 1000, 200)];
        assert_eq!(since_yesterday(&rows, 100, now), Some(-700));
    }

    #[test]
    fn record_is_read_back_by_load() {
        let dir = tempdir().unwrap();
        let now = 1_700_000_000;
        record(dir.path(), now).unwrap();
        let rows = load(dir.path(), now);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].t, now);
        assert!(rows[0].space.total > 0);
        assert!(rows[0].space.free <= rows[0].space.total);
    }
}
