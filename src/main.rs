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
        Some("--sensors") => {
            let mut s = aegis::sensors::Sensors::default();
            s.read();
            std::thread::sleep(std::time::Duration::from_secs(2));
            let r = s.read();
            let watts = |w: Option<f64>| w.map_or("no sensor".into(), |w| format!("{w:.1} W"));
            println!("cpu      {}", watts(r.cpu_w));
            println!("gpu      {}", watts(r.gpu_w));
            println!("profile  {}", r.profile.unwrap_or("unknown"));
        }
        _ => {
            if let Err(e) = app::run(
                paths::csv(),
                paths::data_dir(),
                Tariff::load(&paths::tariff()),
                Bands::load(&paths::panel()),
            ) {
                eprintln!("aegis: {e}"); // the terminal is already restored
                std::process::exit(1);
            }
            aegis::toggle::remember(&paths::data_dir());
        }
    }
}
