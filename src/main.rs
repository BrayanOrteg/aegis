use aegis::app;
use aegis::data::clock::{Clock, SystemClock};
use aegis::data::{ingest, space, store::Store};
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
            if let Err(e) = space::record(&store.dir, SystemClock.now().timestamp()) {
                eprintln!("free space not recorded: {e}");
            }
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
        // What the Disk screen starts; `disk::run` has what it says.
        #[cfg(any(target_os = "linux", windows))]
        Some("--scan") => std::process::exit(aegis::disk::run::child(&paths::data_dir())),
        Some("--dump-theme") => {
            // Resolved role table: the Phase 2 acceptance check.
            print!("{}", Theme::load(dms::default_path()).dump());
        }
        // What the sampler can read on this PC, for when a value is missing,
        // and what Windows can tell the screens it does not have yet.
        #[cfg(windows)]
        Some("--sensors") => {
            print!("{}", aegis::sensors::Sensors::report());
            print!("{}", aegis::hw::windows::report());
        }
        // Every value the Sensors screen shows, and the file it comes from.
        #[cfg(target_os = "linux")]
        Some("--sensors") => {
            use aegis::hw::{EVERY, Want, linux::Reader};
            let mut reader = Reader::new(std::path::Path::new("/"));
            let now = || SystemClock.now().timestamp_millis() as f64 / 1000.0;
            let want = Want {
                detail: true,
                ..Want::default()
            };
            reader.read(now(), want); // loads are counted between two readings
            std::thread::sleep(std::time::Duration::from_secs_f64(EVERY));
            let sample = reader.read(now(), want);
            print!("{}", reader.report(&sample));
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
        }
    }
}
