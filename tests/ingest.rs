use aegis::data::clock::FixedClock;
use aegis::data::store::Store;
use aegis::data::{ingest, space};
use chrono::{TimeZone, Utc};
use std::fs;
use std::path::PathBuf;

fn clock_at(secs: i64) -> FixedClock {
    FixedClock(Utc.timestamp_opt(secs, 0).unwrap())
}

fn h0() -> i64 {
    1_800_000_000 // multiple of 3600: exact hour boundary
}

fn rows_text(from: i64, count: i64) -> String {
    (0..count)
        .map(|k| format!("{},100.0,50.0,balanced\n", from + k * 5))
        .collect()
}

struct Fixture {
    dir: tempfile::TempDir,
    csv: PathBuf,
}

impl Fixture {
    fn new() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let csv = dir.path().join("power.csv");
        fs::write(&csv, "epoch,cpu_w,gpu_w,profile\n").unwrap();
        Fixture { dir, csv }
    }
    fn store(&self) -> Store {
        Store {
            dir: self.dir.path().to_path_buf(),
        }
    }
    fn write_csv(&self, body: &str) {
        fs::write(&self.csv, format!("epoch,cpu_w,gpu_w,profile\n{body}")).unwrap();
    }
    fn append_csv(&self, body: &str) {
        let mut cur = fs::read_to_string(&self.csv).unwrap();
        cur.push_str(body);
        fs::write(&self.csv, cur).unwrap();
    }
    fn hourly_bytes(&self) -> Vec<u8> {
        fs::read(self.store().hourly_path()).unwrap_or_default()
    }
}

#[test]
fn t4_two_tranche_fold_equals_one_shot_and_is_a_noop_without_new_rows() {
    let base = h0();
    let all = rows_text(base, 1440); // 2 full hours, split lands MID-hour
    let half = rows_text(base, 720); // 1 h — the original bug lived here

    // one-shot
    let a = Fixture::new();
    a.write_csv(&all);
    ingest::run(&a.csv, &a.store(), &clock_at(base + 7200)).unwrap();
    let bytes_one_shot = a.hourly_bytes();
    assert!(!bytes_one_shot.is_empty());

    // two tranches: half, fold, then full, fold
    let b = Fixture::new();
    b.write_csv(&half);
    let r1 = ingest::run(&b.csv, &b.store(), &clock_at(base + 3600)).unwrap();
    assert_eq!(r1.touched_hours, 1);
    b.append_csv(&all[half.len()..]);
    let r2 = ingest::run(&b.csv, &b.store(), &clock_at(base + 7200)).unwrap();
    assert_eq!(r2.touched_hours, 2); // hour 0 re-folded WHOLE, not kept as half
    assert_eq!(b.hourly_bytes(), bytes_one_shot);

    // third run with no new rows changes nothing at all
    let before = b.hourly_bytes();
    let r3 = ingest::run(&b.csv, &b.store(), &clock_at(base + 7200)).unwrap();
    assert_eq!(r3.touched_hours, 0);
    assert_eq!(b.hourly_bytes(), before);
}

#[test]
fn t5_unterminated_last_line_dropped_empty_gpu_keeps_cpu() {
    let base = h0();
    let f = Fixture::new();
    // 3 rows: complete, complete-with-empty-gpu, and an unterminated last one
    let body = format!(
        "{},100.0,50.0,balanced\n{},100.0,,balanced\n{},100.0,50.0,balanced",
        base + 55,
        base + 60,
        base + 65
    );
    f.write_csv(&body); // no trailing newline: the last row is mid-write
    let r = ingest::run(&f.csv, &f.store(), &clock_at(base + 300)).unwrap();
    assert_eq!(r.watermark, base + 60); // the unterminated row is NOT consumed
    let hourly = String::from_utf8(f.hourly_bytes()).unwrap();
    // cpu joules of the empty-gpu row survived: covered 60 s? (2 intervals of 5 s each
    // minus the first row without predecessor = 5 s) — gpu covered 0
    assert!(
        hourly.contains("\t5\t0\t"),
        "cpu covered 5 s, gpu covered 0: {hourly}"
    );
}

#[test]
fn t7_history_survives_raw_pruning() {
    let base = h0();
    let f = Fixture::new();
    // 3 days of rows, folded once (W ends at the last row)
    let mut all = String::new();
    for day in 0..3 {
        all.push_str(&rows_text(base + day * 86400, 17280)); // 24 h at 5 s
    }
    f.write_csv(&all);
    let end = base + 3 * 86400;
    ingest::run(&f.csv, &f.store(), &clock_at(end)).unwrap();
    let full = f.hourly_bytes();
    assert!(!full.is_empty());

    // the pruner deletes everything older than 2 days (W is fresh, so
    // R4's cutoff is now-2d) — history must not change on the next fold
    let kept: String = all
        .lines()
        .filter(|l| {
            l.split(',')
                .next()
                .unwrap_or("0")
                .parse::<i64>()
                .unwrap_or(0)
                >= end - 172800
        })
        .map(|l| format!("{l}\n"))
        .collect();
    f.write_csv(&kept);
    let r = ingest::run(&f.csv, &f.store(), &clock_at(end + 60)).unwrap();
    assert_eq!(r.touched_hours, 0);
    assert_eq!(f.hourly_bytes(), full); // CUJ 6: history survived the raw data
}

#[test]
fn t_first_run_creates_its_own_data_dir() {
    let f = Fixture::new();
    f.write_csv(&rows_text(h0(), 60));
    let nested = f.dir.path().join("aegis").join("data");
    let store = Store {
        dir: nested.clone(),
    };
    assert!(!nested.exists());
    let r = ingest::run(&f.csv, &store, &clock_at(h0() + 600)).unwrap();
    assert!(
        !r.skipped_locked,
        "a missing dir must not look like a held lock"
    );
    assert!(store.hourly_path().exists(), "hourly.tsv must be written");
}

/// A fold killed midway (a shutdown) leaves its lock behind.
#[test]
fn t_a_stale_lock_does_not_stop_the_fold() {
    let f = Fixture::new();
    f.write_csv(&rows_text(h0(), 10));
    fs::write(f.store().lock_path(), "1").unwrap();
    // A clock far past the lock file's real mtime.
    let r = ingest::run(&f.csv, &f.store(), &clock_at(4_000_000_000)).unwrap();
    assert!(!r.skipped_locked);
    assert!(!f.store().lock_path().exists());
}

/// A history that cannot be read is not an empty one: the fold must not
/// replace it.
#[test]
fn t_unreadable_history_is_left_alone() {
    let f = Fixture::new();
    f.write_csv(&rows_text(h0(), 10));
    fs::create_dir(f.store().hourly_path()).unwrap(); // any read of it fails
    assert!(ingest::run(&f.csv, &f.store(), &clock_at(h0() + 60)).is_err());
    assert!(f.store().hourly_path().is_dir());
    assert_eq!(f.store().load_state(), None);
}

/// Bytes that are not text are damage, not a busy file: set it aside and
/// rebuild every hour the raw rows still have.
#[test]
fn t_a_garbled_history_is_rebuilt_from_all_the_raw_rows() {
    let f = Fixture::new();
    f.write_csv(&rows_text(h0(), 3 * 720));
    let clock = clock_at(h0() + 3 * 3600);
    ingest::run(&f.csv, &f.store(), &clock).unwrap();
    let good = f.hourly_bytes();
    fs::write(f.store().hourly_path(), b"180\xff\xfe\n").unwrap();
    ingest::run(&f.csv, &f.store(), &clock).unwrap();
    assert_eq!(f.hourly_bytes(), good);
}

/// Dual boot: the clock runs 5 h ahead, then is corrected. The rows that
/// follow are older than the watermark and still count.
#[test]
fn t_rows_after_a_clock_correction_are_folded() {
    let f = Fixture::new();
    let ahead = h0() + 5 * 3600;
    f.write_csv(&rows_text(ahead, 360));
    ingest::run(&f.csv, &f.store(), &clock_at(ahead + 1800)).unwrap();
    f.append_csv(&rows_text(h0(), 721));
    ingest::run(&f.csv, &f.store(), &clock_at(h0() + 3600)).unwrap();
    let hours = f.store().load_hourly().unwrap();
    assert_eq!((hours[0].hour_utc, hours[0].cpu_covered_s), (h0(), 3600));
}

/// The pruner cuts the oldest hour in the middle; what was folded stays.
#[test]
fn t_a_half_pruned_hour_keeps_its_stored_value() {
    let f = Fixture::new();
    f.write_csv(&rows_text(h0(), 721));
    ingest::run(&f.csv, &f.store(), &clock_at(h0() + 3600)).unwrap();
    f.write_csv(&rows_text(h0() + 1800, 720));
    ingest::run(&f.csv, &f.store(), &clock_at(h0() + 5400)).unwrap();
    let hours = f.store().load_hourly().unwrap();
    assert_eq!(hours[0].cpu_covered_s, 3600);
    assert!(hours[1].cpu_covered_s > 1700);
}

/// A lock written while the clock was ahead is not "fresh" for hours.
#[test]
fn t_a_lock_from_the_future_does_not_stop_the_fold() {
    let f = Fixture::new();
    f.write_csv(&rows_text(h0(), 10));
    fs::write(f.store().lock_path(), "1").unwrap();
    // A clock far behind the lock file's real mtime.
    let r = ingest::run(&f.csv, &f.store(), &clock_at(1_000_000_000)).unwrap();
    assert!(!r.skipped_locked);
}

/// Each power profile gets its own share of the hour, kept after the raw rows
/// are gone. An unknown profile has no share.
#[test]
fn t_profiles_split_the_hour_and_outlive_the_raw_rows() {
    let f = Fixture::new();
    let row = |k: i64, profile: &str| format!("{},100.0,50.0,{profile}\n", h0() + k * 5);
    let body: String = (0..=720)
        .map(|k| match k {
            0..=240 => row(k, "power-saver"),
            241..=600 => row(k, "balanced"),
            _ => row(k, ""),
        })
        .collect();
    f.write_csv(&body);
    ingest::run(&f.csv, &f.store(), &clock_at(h0() + 3600)).unwrap();
    let profiles = f.store().load_profiles().unwrap();
    let got: Vec<_> = profiles
        .iter()
        .map(|p| (p.hour_utc, p.profile.as_str(), p.covered_s, p.cpu_uj))
        .collect();
    let uj = |s: u64| s * 100 * 1_000_000;
    assert_eq!(
        got,
        [
            (h0(), "balanced", 1800, uj(1800)),
            (h0(), "power-saver", 1200, uj(1200)),
        ]
    );

    // the pruner leaves only the end of that hour
    f.write_csv(&(500..=720).map(|k| row(k, "balanced")).collect::<String>());
    ingest::run(&f.csv, &f.store(), &clock_at(h0() + 3700)).unwrap();
    assert_eq!(f.store().load_profiles().unwrap(), profiles);
}

/// Older versions call `hourly.tsv` corrupt, and set it aside, when a line
/// does not have exactly six fields.
#[test]
fn t_hourly_keeps_its_six_columns() {
    let f = Fixture::new();
    f.write_csv(&rows_text(h0(), 10));
    ingest::run(&f.csv, &f.store(), &clock_at(h0() + 60)).unwrap();
    let hourly = String::from_utf8(f.hourly_bytes()).unwrap();
    assert!(hourly.lines().all(|l| l.split('\t').count() == 6));
}

/// A power cut leaves half a row: the next one starts on its own line.
#[test]
fn t_free_space_is_appended_after_a_torn_row() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("new");
    space::record(&dir, h0()).unwrap();
    let file = dir.join("space.tsv");
    let mut text = fs::read_to_string(&file).unwrap();
    text.push_str("180000");
    fs::write(&file, &text).unwrap();
    space::record(&dir, h0() + 600).unwrap();
    let text = fs::read_to_string(&file).unwrap();
    let lines: Vec<Vec<&str>> = text.lines().map(|l| l.split('\t').collect()).collect();
    assert_eq!(lines.len(), 3);
    for (line, t) in [(&lines[0], h0()), (&lines[2], h0() + 600)] {
        assert_eq!(line[0], t.to_string());
        let n: Vec<u64> = line[2..].iter().map(|v| v.parse().unwrap()).collect();
        assert_eq!(n.len(), 3);
        assert!(n[0] >= n[1] && n[1] >= n[2] && n[0] > 0, "{n:?}");
    }
}
