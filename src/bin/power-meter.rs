//! The Windows sampler: what `meter/power-meter`, its service and the fold's
//! timer do on Linux, in one background process. Every 5 s a row in the CSV,
//! every 10 min the fold, every 15 min the R4 pruner.
//!
//! A GUI-subsystem program, so it runs without a console window. It has
//! nowhere to print: `aegis --sensors` shows what it can read.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() -> std::io::Result<()> {
    use aegis::data::clock::{Clock, SystemClock, local_tz};
    use aegis::data::{ingest, space, store::Store};
    use aegis::{meter, paths, sensors::Sensors};
    use chrono::Offset;
    use std::os::windows::fs::OpenOptionsExt;
    use std::time::{Duration, Instant};

    const EVERY: Duration = Duration::from_secs(5);
    const FOLD_S: i64 = 600;
    const PRUNE_S: i64 = 900;

    let csv = paths::csv();
    let store = Store {
        dir: paths::data_dir(),
    };
    std::fs::create_dir_all(&store.dir)?;
    // One sampler at a time: the file stays open, unshared, until we exit.
    let Ok(_only) = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .open(store.dir.join("power-meter.lock"))
    else {
        return Ok(());
    };
    meter::prepare(&csv)?;
    // Sharing the PC with Linux puts Windows' clock ahead by the UTC offset,
    // and only west of Greenwich. No other jump is taken for that one.
    let start = SystemClock.now();
    let offset = start.with_timezone(&local_tz()).offset().fix();
    let dual_boot = -i64::from(offset.local_minus_utc());
    if dual_boot > 0 {
        // left by an earlier run
        let _ = meter::rewind(&csv, &store, start.timestamp(), dual_boot);
    }
    let mut clock = (start.timestamp(), Instant::now());

    let mut sensors = Sensors::default();
    sensors.read(); // the CPU's watts need an earlier reading
    // The first fold waits a minute, to have something to fold.
    let mut folded = SystemClock.now().timestamp() - FOLD_S + 60;
    let mut pruned = 0;
    let mut next = Instant::now() + EVERY;
    loop {
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
        // After a sleep or a stall, start counting again from now.
        next = (next + EVERY).max(Instant::now() + EVERY / 2);

        let now = SystemClock.now().timestamp();
        // Windows corrected its clock.
        let ahead = clock.0 + clock.1.elapsed().as_secs() as i64 - now;
        if dual_boot > 0 && (ahead - dual_boot).abs() < 600 {
            let _ = meter::rewind(&csv, &store, now, ahead);
            (folded, pruned) = (now, now);
        }
        clock = (now, Instant::now());
        // A failed write costs one sample; the next one tries again.
        let _ = meter::append(&csv, now, &sensors.read());
        if (now - folded).abs() >= FOLD_S {
            folded = now;
            let _ = space::record(&store.dir, now);
            let _ = ingest::run(&csv, &store, &SystemClock);
        }
        if (now - pruned).abs() >= PRUNE_S {
            pruned = now;
            let _ = meter::prune(&csv, now, store.load_state());
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("this sampler is for Windows; on Linux use meter/power-meter (make install-meter)");
    std::process::exit(1);
}
