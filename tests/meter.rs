//! The Windows sampler's file side, against the cases `prune.sh` and
//! `prune_days3.sh` check in the bash one.

use aegis::data::csv;
use aegis::meter::{self, HEADER, Reading};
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
