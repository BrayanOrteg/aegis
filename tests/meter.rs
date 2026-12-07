//! The Windows sampler's file side, against the cases `prune.sh` and
//! `prune_days3.sh` check in the bash one.

use aegis::data::clock::FixedClock;
use aegis::data::store::Store;
use aegis::data::{csv, ingest};
use aegis::meter::{self, HEADER, Reading};
use chrono::DateTime;
use std::fs;

const NOW: i64 = 1_800_000_000;

fn epochs(p: &std::path::Path) -> Vec<i64> {
    csv::rows_all(p).iter().map(|s| s.t_utc).collect()
}

#[test]
fn prune_keeps_two_days_and_everything_unfolded() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("power.csv");
    let ages = [259_200, 216_000, 190_080, 172_700, 60, 0];
    let body: String = ages
        .iter()
        .map(|a| format!("{},50,20,balanced\n", NOW - a))
        .collect();
    for (watermark, kept) in [
        (None, 3),
        (Some(NOW - 216_000), 5), // the fold is stalled
        (Some(NOW - 600), 3),
    ] {
        fs::write(&p, format!("{HEADER}\n{body}")).unwrap();
        meter::prune(&p, NOW, watermark).unwrap();
        assert_eq!(epochs(&p).len(), kept, "watermark {watermark:?}");
        let once = fs::read_to_string(&p).unwrap();
        assert!(once.starts_with(&format!("{HEADER}\n")));
        meter::prune(&p, NOW, watermark).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), once, "idempotent");
    }
}

#[test]
fn unknown_is_an_empty_field_and_nothing_is_no_row() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("new/power.csv");
    meter::prepare(&p).unwrap();
    let gpu_only = Reading {
        gpu_w: Some(0.0),
        ..Default::default()
    };
    meter::append(&p, NOW, &gpu_only).unwrap();
    meter::append(&p, NOW + 5, &Reading::default()).unwrap();
    assert_eq!(
        fs::read_to_string(&p).unwrap(),
        format!("{HEADER}\n{NOW},,0.0,\n")
    );
}

#[test]
fn a_torn_last_row_is_dropped_before_appending() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("power.csv");
    fs::write(
        &p,
        format!("{HEADER}\n{NOW},50,20,balanced\n{},51,2", NOW + 5),
    )
    .unwrap();
    meter::prepare(&p).unwrap();
    let r = Reading {
        cpu_w: Some(40.0),
        gpu_w: Some(10.0),
        profile: Some("balanced"),
    };
    meter::append(&p, NOW + 10, &r).unwrap();
    assert_eq!(epochs(&p), [NOW, NOW + 10]);
}

/// Dual boot with Linux: Windows starts 5 h ahead, an hour is recorded and
/// folded, and then the clock is corrected.
#[test]
fn a_clock_that_ran_ahead_is_repaired() {
    const H5: i64 = 5 * 3600;
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("power.csv");
    let store = Store {
        dir: d.path().into(),
    };
    let rows = |from: i64, n: i64| -> String {
        (0..n)
            .map(|k| format!("{},50.0,20.0,balanced\n", from + k * 5))
            .collect()
    };
    let fold = |now: i64| {
        let clock = FixedClock(DateTime::from_timestamp(now, 0).unwrap());
        ingest::run(&p, &store, &clock).unwrap();
        let h = store.load_hourly().unwrap();
        let uj: u64 = h.iter().map(|b| b.cpu_uj + b.gpu_uj).sum();
        (h.iter().map(|b| b.hour_utc).collect::<Vec<_>>(), uj)
    };
    // an older hour, long folded, whose raw rows are gone
    let old = NOW - 90 * 86_400;
    fs::write(&p, format!("{HEADER}\n{}", rows(old, 720))).unwrap();
    let (_, old_uj) = fold(old + 3600);

    // the same two hours, recorded with and without the clock's jump
    let good = format!("{}{}", rows(NOW, 720), rows(NOW + 3600, 720));
    let ahead = format!("{}{}", rows(NOW + H5, 720), rows(NOW + 3600, 360));
    fs::write(&p, format!("{HEADER}\n{}", rows(NOW + H5, 720))).unwrap();
    fold(NOW + H5 + 3600);
    fs::write(&p, format!("{HEADER}\n{ahead}")).unwrap();
    let now = NOW + 3600 + 1800;
    let (stuck, _) = fold(now);
    assert!(stuck.contains(&(NOW + H5)), "the bug: {stuck:?}");

    // An empty clock battery: today is wrong, not the history.
    let before = (fs::read(&p).unwrap(), store.load_hourly().unwrap().len());
    assert!(!meter::rewind(&p, &store, old - 86_400, H5).unwrap());
    assert!(!meter::rewind(&p, &store, now - 86_400, H5).unwrap());
    let after = (fs::read(&p).unwrap(), store.load_hourly().unwrap().len());
    assert_eq!(before, after);

    assert!(meter::rewind(&p, &store, now, H5).unwrap());
    assert!(!meter::rewind(&p, &store, now, H5).unwrap(), "only once");
    meter::prune(&p, now, store.load_state()).unwrap();
    let mut body = fs::read_to_string(&p).unwrap();
    body += &rows(now, 360);
    fs::write(&p, &body).unwrap();
    assert_eq!(body, format!("{HEADER}\n{good}"));
    let (hours, uj) = fold(now + 1800);
    assert_eq!(hours, [old, NOW, NOW + 3600]);
    // 70 W for 1439 intervals of 5 s
    assert_eq!(uj - old_uj, 70 * 1439 * 5 * 1_000_000);
}
