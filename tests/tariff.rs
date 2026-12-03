//! The tariff loader and the money format. Nothing here reads a real config:
//! every case writes its own file, so the suite is portable.

use aegis::tariff::Tariff;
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
    assert_eq!(t.money(0.45), Some("$241".into()), "0.45 × 535.71 = 241.07");
    assert_eq!(t.money(2.1), Some("$1.125".into()));
    assert_eq!(t.money(0.0), Some("$0".into()));
    assert_eq!(t.rate_text(), Some("@ $536/kWh".into()));
    assert_eq!(t.label(), Some("Sample utility A, subsistencia (nov-2026)"));
}

#[test]
fn thousands_are_grouped_from_the_right() {
    let t = load("cop_per_kwh = 1000\n");
    assert_eq!(t.money(1.234567), Some("$1.235".into()));
    assert_eq!(t.money(1234.567), Some("$1.234.567".into()));
}

#[test]
fn no_file_means_no_money_anywhere() {
    let t = Tariff::load(Path::new("/nonexistent/aegis-test/tariff"));
    assert_eq!(t.rate(), None);
    assert_eq!(t.money(2.1), None);
    assert_eq!(t.rate_text(), None);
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
        assert_eq!(t.rate(), None, "{body:?} must not invent a price");
        assert_eq!(t.money(1.0), None, "{body:?}");
    }
}

#[test]
fn a_torn_file_keeps_the_complete_lines_and_drops_the_last_one() {
    let t = load("cop_per_kwh = 535.71\nlabel = Samp");
    assert_eq!(t.money(1.0), Some("$536".into()), "the rate line was whole");
    assert_eq!(t.label(), None, "a half-written line is not a value");
    // the same cut one byte later is a complete file
    assert_eq!(
        load("cop_per_kwh = 535.71\nlabel = Samp\n").label(),
        Some("Samp")
    );
}

#[test]
fn control_characters_never_reach_the_screen() {
    let t = load("cop_per_kwh = 535.71\nlabel = esc[\u{1b}[31mred\u{0}\n");
    let label = t.label().unwrap();
    assert!(!label.chars().any(char::is_control), "{label:?}");
    assert!(label.len() <= 48);
}
