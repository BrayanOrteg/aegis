use aegis::app;
use aegis::data::clock::SystemClock;
use aegis::data::{ingest, store::Store};
use aegis::tariff::Tariff;
use aegis::theme::{Theme, dms};
use aegis::ui::wave::Bands;
use std::path::PathBuf;

/// `$CSV` override is the test seam mirroring the producer (TP §1).
fn csv_path() -> PathBuf {
    match std::env::var("CSV") {
        Ok(p) => PathBuf::from(p),
        Err(_) => PathBuf::from("/var/lib/power-meter/power.csv"), // isolation-gate:allow
    }
}

fn data_dir() -> PathBuf {
    if let Ok(d) = std::env::var("AEGIS_DATA") {
        return PathBuf::from(d);
    }
    let xdg = std::env::var("XDG_DATA_HOME")
        .ok()
        .filter(|s| !s.is_empty());
    match xdg {
        Some(b) if PathBuf::from(&b).is_absolute() => PathBuf::from(b).join("aegis"),
        Some(b) => {
            eprintln!("warning: XDG_DATA_HOME={b:?} is not absolute; using ~/.local/share");
            home().join(".local/share/aegis")
        }
        None => home().join(".local/share/aegis"),
    }
}

/// `$AEGIS_TARIFF` is the test seam. The price is the user's contract, not a
/// measurement, so there is no built-in number: no file, no money on screen.
fn tariff_path() -> PathBuf {
    if let Ok(p) = std::env::var("AEGIS_TARIFF") {
        return PathBuf::from(p);
    }
    config_dir().join("tariff")
}

/// The wave's bands (`bands = 40, 80, 150, 230`); defaults without it.
fn panel_path() -> PathBuf {
    config_dir().join("panel")
}

fn config_dir() -> PathBuf {
    match std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|s| !s.is_empty() && s.starts_with('/'))
    {
        Some(b) => PathBuf::from(b).join("aegis"),
        None => home().join(".config/aegis"),
    }
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()))
}

fn main() {
    let arg = std::env::args().nth(1);
    match arg.as_deref() {
        Some("--ingest") => {
            let store = Store { dir: data_dir() };
            match ingest::run(&csv_path(), &store, &SystemClock) {
                Ok(r) if r.skipped_locked => {
                    println!("ingest: another fold is running, skipped");
                }
                Ok(r) => {
                    println!(
                        "ingest: {} hours folded, watermark {}, history_lost_before {:?}",
                        r.touched_hours, r.watermark, r.history_lost_before
                    );
                }
                Err(e) => {
                    eprintln!("ingest FAILED (watermark unmoved): {e:?}");
                    std::process::exit(1);
                }
            }
        }
        Some("--toggle") => {
            if let Err(e) = aegis::toggle::run(&data_dir(), &config_dir().join("foot.ini")) {
                eprintln!("aegis: {e}");
                std::process::exit(1);
            }
        }
        Some("--dump-theme") => {
            // Resolved role table: the Phase 2 acceptance check.
            print!("{}", Theme::load(dms::default_path()).dump());
        }
        _ => {
            // The floating window's own aegis: back to where it was hidden.
            let resume = (arg.as_deref() == Some("--resume"))
                .then(aegis::view::path)
                .flatten();
            if let Err(e) = app::run(
                csv_path(),
                data_dir(),
                Tariff::load(&tariff_path()),
                Bands::load(&panel_path()),
                resume,
            ) {
                eprintln!("aegis: {e}"); // the terminal is already restored
                std::process::exit(1);
            }
            aegis::toggle::remember(&data_dir());
        }
    }
}
