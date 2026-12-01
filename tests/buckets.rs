use aegis::data::bucket::{MAX_DT, coverage, day_expected_s, group_days, rollup_hourly};
use aegis::data::csv::Sample;
use chrono::{NaiveDate, TimeZone};
use chrono_tz::Europe::Madrid;

fn s(t: i64, cpu: Option<f64>, gpu: Option<f64>) -> Sample {
    Sample {
        t_utc: t,
        cpu_w: cpu,
        gpu_w: gpu,
        profile: None,
    }
}

fn gen_day(start: i64, len_s: i64, cpu: f64, gpu: f64) -> Vec<Sample> {
    (0..=len_s / 5)
        .map(|k| s(start + k * 5, Some(cpu), Some(gpu)))
        .collect()
}

#[test]
fn t1_fixture_kwh_matches_hand_math() {
    // 4 samples, 3 intervals x 5 s at 100 W CPU / 50 W GPU
    let samples = vec![
        s(0, Some(100.0), Some(50.0)),
        s(5, Some(100.0), Some(50.0)),
        s(10, Some(100.0), Some(50.0)),
        s(15, Some(100.0), Some(50.0)),
    ];
    let buckets = rollup_hourly(&samples);
    assert_eq!(buckets.len(), 1);
    assert_eq!(buckets[0].cpu_uj, 1_500_000_000); // 15 s * 100 W
    assert_eq!(buckets[0].gpu_uj, 750_000_000); // 15 s * 50 W
    let kwh = buckets[0].cpu_uj as f64 / 3.6e12; // 1 kWh = 3.6e6 J = 3.6e12 µJ
    assert!((kwh - 1500.0 / 3.6e6).abs() < 1e-12);
    assert_eq!(MAX_DT, 15); // R1, the producer's own window
}

#[test]
fn t2_dst_days_have_true_expected_seconds_and_exact_totals() {
    // Madrid spring-forward 2026-03-29: 23 h. Autumn 2026-10-25: 25 h.
    let spring = NaiveDate::from_ymd_opt(2026, 3, 29).unwrap();
    let autumn = NaiveDate::from_ymd_opt(2026, 10, 25).unwrap();
    assert_eq!(day_expected_s(spring, Madrid), 82_800);
    assert_eq!(day_expected_s(autumn, Madrid), 90_000);

    let start = Madrid
        .with_ymd_and_hms(2026, 3, 29, 0, 0, 0)
        .earliest()
        .unwrap()
        .timestamp();
    let end = Madrid
        .with_ymd_and_hms(2026, 3, 30, 0, 0, 0)
        .earliest()
        .unwrap()
        .timestamp();
    let rows = gen_day(start, end - start, 100.0, 50.0);
    let hourly = rollup_hourly(&rows);
    let days = group_days(&hourly, Madrid);

    let d = days
        .iter()
        .find(|d| d.date == spring)
        .expect("spring day present");
    assert_eq!(d.expected_s, 82_800);
    assert_eq!(d.cpu_covered_s, 82_800); // rows span [start, end] inclusive: 16560 intervals x 5 s
    assert_eq!(d.cpu_uj, 82_800_u64 * 100 * 1_000_000);

    // Σ hours == Σ days exactly (grouping loses nothing)
    let he: u64 = hourly.iter().map(|b| b.cpu_uj).sum();
    let de: u64 = days.iter().map(|x| x.cpu_uj).sum();
    assert_eq!(he, de);
}

#[test]
fn t3_coverage_is_derivable() {
    // a 3 h gap in a day: (86400-10800)/86400 = 87.5 % exactly
    assert!((coverage(75_600, 86_400) - 87.5).abs() < 1e-9);
    assert!((coverage(3_600, 3_600) - 100.0).abs() < 1e-9);
    assert_eq!(coverage(0, 0), 0.0);
}
