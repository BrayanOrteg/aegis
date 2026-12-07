use aegis::app;
use aegis::data::clock::SystemClock;
use aegis::data::{ingest, store::Store};
use aegis::paths;
use aegis::tariff::Tariff;
use aegis::theme::{Theme, dms};
use aegis::ui::wave::Bands;

fn main() {
    let arg = std::env::args().nth(1);
    match arg.as_deref() {
        Some("--ingest") => {
            let store = Store {
                dir: paths::data_dir(),
            };
            match ingest::run(&paths::csv(), &store, &SystemClock) {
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
            let foot_ini = paths::config_dir().join("foot.ini");
            if let Err(e) = aegis::toggle::run(&paths::data_dir(), &foot_ini) {
                eprintln!("aegis: {e}");
                std::process::exit(1);
            }
        }
        Some("--dump-theme") => {
            // Resolved role table: the Phase 2 acceptance check.
            print!("{}", Theme::load(dms::default_path()).dump());
        }
        // What the sampler can read on this PC, for when a value is missing.
        #[cfg(windows)]
        Some("--sensors") => print!("{}", aegis::sensors::Sensors::report()),
        _ => {
            // The floating window's own aegis: back to where it was hidden.
            let resume = (arg.as_deref() == Some("--resume"))
                .then(aegis::view::path)
                .flatten();
            if let Err(e) = app::run(
                paths::csv(),
                paths::data_dir(),
                Tariff::load(&paths::tariff()),
                Bands::load(&paths::panel()),
                resume,
            ) {
                eprintln!("aegis: {e}"); // the terminal is already restored
                std::process::exit(1);
            }
            aegis::toggle::remember(&paths::data_dir());
        }
    }
}
