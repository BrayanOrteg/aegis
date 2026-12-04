//! The tariff loader and the money format. Nothing here reads a real config:
//! every case writes its own file, so the suite is portable.

use aegis::tariff::{Price, Tariff};
use std::io::Write;
use std::path::Path;

fn load(text: &str) -> Tariff {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tariff");
    // no trailing newline on purpose in some cases: a torn file must not crash
    let mut f = std::fs::File::create(&path).unwrap();
    f.write_all(text.as_bytes()).unwrap();
    f.flush().unwrap();
    Tariff::load(Path::new(&path))
}

#[test]
fn a_real_tariff_prices_energy_in_whole_pesos() {
    let t = load("cop_per_kwh = 535.71\nlabel = Sample utility A, subsistencia (nov-2026)\n");
    assert_eq!(
        t.money(0.45, Price::Subsistence),
        Some("$241".into()),
        "0.45 × 535.71 = 241.07"
    );
    assert_eq!(t.money(2.1, Price::Subsistence), Some("$1.125".into()));
    assert_eq!(t.money(0.0, Price::Subsistence), Some("$0".into()));
    assert_eq!(
        t.rate_text(Price::Subsistence),
        Some("@ $536/kWh media".into())
    );
    assert_eq!(
        t.label(Price::Subsistence),
        Some("Sample utility A, subsistencia (nov-2026)")
    );
    assert!(!t.two_rates(), "one rate is not a choice");
}

#[test]
fn thousands_are_grouped_from_the_right() {
    let t = load("cop_per_kwh = 1000\n");
    assert_eq!(t.money(1.234567, Price::Subsistence), Some("$1.235".into()));
    assert_eq!(
        t.money(1234.567, Price::Subsistence),
        Some("$1.234.567".into())
    );
}

#[test]
fn no_file_means_no_money_anywhere() {
    let t = Tariff::load(Path::new("/nonexistent/aegis-test/tariff"));
    assert_eq!(t.rate(Price::Subsistence), None);
    assert_eq!(t.rate(Price::Full), None);
    assert_eq!(t.money(2.1, Price::Subsistence), None);
    assert_eq!(t.rate_text(Price::Subsistence), None);
    assert!(!t.two_rates());
}

#[test]
fn a_rate_that_is_not_a_price_leaves_the_price_unknown() {
    for body in [
        "",
        "cop_per_kwh =\n",
        "cop_per_kwh = once\n",
        "cop_per_kwh = -535\n",
        "cop_per_kwh = 0\n",
        "cop_per_kwh = 1e9\n",
        "totally not a config\n",
        "cop_per_kwh = 535.7", // torn mid-number, no newline
    ] {
        let t = load(body);
        assert_eq!(
            t.rate(Price::Subsistence),
            None,
            "{body:?} must not invent a price"
        );
        assert_eq!(t.money(1.0, Price::Subsistence), None, "{body:?}");
    }
}

#[test]
fn a_torn_file_keeps_the_complete_lines_and_drops_the_last_one() {
    let t = load("cop_per_kwh = 535.71\nlabel = Samp");
    assert_eq!(
        t.money(1.0, Price::Subsistence),
        Some("$536".into()),
        "the rate line was whole"
    );
    assert_eq!(
        t.label(Price::Subsistence),
        None,
        "a torn line is not a value"
    );
    // the same cut one byte later is a complete file
    assert_eq!(
        load("cop_per_kwh = 535.71\nlabel = Samp\n").label(Price::Subsistence),
        Some("Samp")
    );
}

#[test]
fn control_characters_never_reach_the_screen() {
    let t = load("cop_per_kwh = 535.71\nlabel = esc[\u{1b}[31mred\u{0}\n");
    let label = t.label(Price::Subsistence).unwrap();
    assert!(!label.chars().any(char::is_control), "{label:?}");
    assert!(label.len() <= 48);
}

#[test]
fn the_two_readings_of_a_real_sample_bill() {
    // the published november-2026 utility-A pair for town, tension 1
    let t = load(
        "cop_per_kwh = 535.71\nlabel = Sample utility A, subsistencia (nov-2026)\n\
         cop_per_kwh_above = 960.38\nlabel_above = Sample utility A, tarifa plena (nov-2026)\n",
    );
    assert!(t.two_rates());
    assert_eq!(t.money(0.45, Price::Subsistence), Some("$241".into()));
    assert_eq!(t.money(0.45, Price::Full), Some("$432".into()));
    assert_eq!(t.rate_text(Price::Full), Some("@ $960/kWh marginal".into()));
    assert_eq!(t.rate_short(Price::Full), Some("@ $960 marginal".into()));
    assert_eq!(
        t.label(Price::Full),
        Some("Sample utility A, tarifa plena (nov-2026)")
    );
}

#[test]
fn a_broken_above_rate_falls_back_to_the_only_rate_that_works() {
    let t = load("cop_per_kwh = 535.71\ncop_per_kwh_above = hola\nlabel = subsistencia\n");
    assert!(!t.two_rates(), "so `p` does nothing");
    assert_eq!(t.rate(Price::Full), Some(535.71), "money must not vanish");
    assert_eq!(
        t.label(Price::Full),
        Some("subsistencia"),
        "and neither must its source"
    );
}

#[test]
fn an_above_rate_without_a_subsidized_one_is_not_a_tariff() {
    let t = load("cop_per_kwh_above = 960.38\n");
    assert_eq!(t.rate(Price::Subsistence), None);
    assert!(!t.two_rates());
    assert_eq!(
        t.rate(Price::Full),
        None,
        "a lone above-rate is a typo, not a price"
    );
}

#[test]
fn the_shipped_example_is_a_working_two_rate_tariff() {
    // `make install` copies this on a fresh machine; a broken example would
    // show either no money or a wrong one.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("config/tariff.example");
    let t = Tariff::load(&path);
    assert!(t.two_rates(), "the example must exercise both readings");
    assert_eq!(t.rate(Price::Full), Some(900.0));
    assert_eq!(t.rate(Price::Subsistence), Some(500.0));
    assert!(
        t.label(Price::Full).is_some_and(|l| !l.is_empty()),
        "the money must say where its number comes from"
    );
}
