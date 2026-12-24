//! The tariff loader and the money format. Nothing here reads a real config:
//! every case writes its own file, so the suite is portable.

use aegis::tariff::{CURRENCIES, Currency, Price, Tariff};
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
    let t = load("cop_per_kwh = 500\nlabel = Example utility, subsidized rate\n");
    assert_eq!(
        t.money(0.45, Price::Subsistence),
        Some("$225".into()),
        "0.45 × 500 = 225"
    );
    assert_eq!(t.money(2.1, Price::Subsistence), Some("$1.050".into()));
    assert_eq!(t.money(0.0, Price::Subsistence), Some("$0".into()));
    assert_eq!(
        t.rate_text(Price::Subsistence),
        Some("@ $500/kWh".into()),
        "with one rate there is nothing to tell apart"
    );
    assert_eq!(
        t.label(Price::Subsistence),
        Some("Example utility, subsidized rate")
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
        "cop_per_kwh = -500\n",
        "cop_per_kwh = 0\n",
        "cop_per_kwh = 1e9\n",
        "totally not a config\n",
        "cop_per_kwh = 50", // torn mid-number, no newline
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
    let t = load("cop_per_kwh = 500\nlabel = Exam");
    assert_eq!(
        t.money(1.0, Price::Subsistence),
        Some("$500".into()),
        "the rate line was whole"
    );
    assert_eq!(
        t.label(Price::Subsistence),
        None,
        "a torn line is not a value"
    );
    // the same cut one byte later is a complete file
    assert_eq!(
        load("cop_per_kwh = 500\nlabel = Exam\n").label(Price::Subsistence),
        Some("Exam")
    );
}

#[test]
fn control_characters_never_reach_the_screen() {
    let t = load("cop_per_kwh = 500\nlabel = esc[\u{1b}[31mred\u{0}\n");
    let label = t.label(Price::Subsistence).unwrap();
    assert!(!label.chars().any(char::is_control), "{label:?}");
    assert!(label.len() <= 48);
}

#[test]
fn the_two_readings_of_a_two_rate_bill() {
    let t = load(
        "cop_per_kwh = 500\nlabel = Example utility, subsidized rate\n\
         cop_per_kwh_above = 900\nlabel_above = Example utility, full rate\n",
    );
    assert!(t.two_rates());
    assert_eq!(t.money(0.45, Price::Subsistence), Some("$225".into()));
    assert_eq!(t.money(0.45, Price::Full), Some("$405".into()));
    assert_eq!(t.rate_text(Price::Full), Some("@ $900/kWh marginal".into()));
    assert_eq!(t.label(Price::Full), Some("Example utility, full rate"));
}

#[test]
fn a_broken_above_rate_falls_back_to_the_only_rate_that_works() {
    let t = load("cop_per_kwh = 500\ncop_per_kwh_above = hola\nlabel = subsistencia\n");
    assert!(!t.two_rates(), "so `p` does nothing");
    assert_eq!(t.rate(Price::Full), Some(500.0), "money must not vanish");
    assert_eq!(
        t.label(Price::Full),
        Some("subsistencia"),
        "and neither must its source"
    );
}

#[test]
fn an_above_rate_without_a_subsidized_one_is_not_a_tariff() {
    let t = load("cop_per_kwh_above = 900\n");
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

fn money(code: &str) -> &'static Currency {
    CURRENCIES.iter().find(|c| c.code == code).unwrap()
}

#[test]
fn each_currency_is_written_its_way() {
    for (code, v, amount) in [
        ("COP", 1665.4, "$1.665"),
        ("USD", 0.284, "US$0.28"),
        ("USD", 1234.6, "US$1,235"),
        ("EUR", 0.284, "0,28 €"),
        ("EUR", 1234.6, "1.235 €"),
        ("PEN", 12.0, "S/ 12.00"),
        ("USD", 999.996, "US$1,000"),
    ] {
        assert_eq!(money(code).amount(v), amount);
    }
    // a rate keeps the decimals that count
    assert_eq!(money("EUR").rate(0.1734), "0,1734 €");
    assert_eq!(money("EUR").rate(0.2), "0,20 €");
    assert_eq!(money("COP").rate(960.3785), "$960");
    // an axis has no use for zeros
    assert_eq!(money("USD").round(0.5), "US$0.5");
    assert_eq!(money("COP").round(2.5), "$2,5");
    assert_eq!(money("COP").round(2000.0), "$2.000");
}

#[test]
fn a_price_is_read_with_a_comma_or_a_point() {
    for (code, text, v) in [
        ("COP", "900", Some(900.0)),
        ("COP", "960,3785", Some(960.3785)),
        ("COP", "960.38", Some(960.38)),
        ("COP", "1.050", Some(1050.0)),
        ("USD", "1,050", Some(1050.0)),
        ("USD", "0,28", Some(0.28)),
        ("EUR", "0.283", Some(0.283)),
        ("EUR", "1.234,56", Some(1234.56)),
        ("USD", "1.2.3", None),
        ("USD", ",", None),
        ("USD", "", None),
        ("USD", "0", None),
        ("USD", "1e3", None),
        ("USD", "-1", None),
    ] {
        assert_eq!(money(code).parse(text), v, "{code} {text:?}");
    }
    for c in &CURRENCIES {
        for v in [960.3785, 0.1234, 1234.0, 0.283] {
            assert_eq!(c.parse(&c.typed(v)), Some(v), "{} {v}", c.code);
        }
    }
}

#[test]
fn an_unknown_currency_leaves_the_price_unknown() {
    let t = load("currency = ZZZ\nprice_per_kwh = 3\n");
    assert_eq!(t.money(1.0, Price::Full), None);
    let t = load("price_per_kwh = 0.28\ncurrency = eur\n");
    assert_eq!(t.money(1.0, Price::Full), Some("0,28 €".into()));
}

#[test]
fn saving_changes_the_prices_and_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("new folder").join("tariff");
    // the first time there is not even a folder
    Tariff::save(&path, money("USD"), (Some(0.28), None)).unwrap();
    let t = Tariff::load(&path);
    assert_eq!(t.prices(), (Some(0.28), None));
    assert_eq!(t.rate_text(Price::Full), Some("@ US$0.28/kWh".into()));

    let mine = "# my bill\ncop_per_kwh = 500\nlabel = mine\n\n\
                cop_per_kwh_above = 900\nother = 1\ncop_per_kwh = 4";
    std::fs::write(&path, mine).unwrap();
    Tariff::save(&path, money("COP"), (Some(960.3785), Some(535.5))).unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "# my bill\nprice_per_kwh = 535.5\nlabel = mine\n\n\
         price_per_kwh_above = 960.3785\nother = 1\ncurrency = COP\n"
    );
    let t = Tariff::load(&path);
    assert_eq!(t.prices(), (Some(960.3785), Some(535.5)));

    // one price, and then none
    Tariff::save(&path, money("COP"), (Some(700.0), None)).unwrap();
    assert_eq!(Tariff::load(&path).prices(), (Some(700.0), None));
    Tariff::save(&path, money("COP"), (None, None)).unwrap();
    let t = Tariff::load(&path);
    assert_eq!(t.prices(), (None, None));
    assert_eq!(t.label(Price::Subsistence), Some("mine"));
    let files = std::fs::read_dir(path.parent().unwrap()).unwrap().count();
    assert_eq!(files, 1, "nothing is left behind");
}

#[test]
fn a_file_that_cannot_be_read_is_not_written_over() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tariff");
    std::fs::write(&path, b"cop_per_kwh = 500 \xff\n").unwrap();
    assert!(Tariff::save(&path, money("USD"), (Some(1.0), None)).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"cop_per_kwh = 500 \xff\n");
}
