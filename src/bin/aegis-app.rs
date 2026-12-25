//! aegis in its own window. `--tray` starts it hidden, by the clock; `--scan`
//! is what the Disk screen starts; on Linux, `--toggle` shows or hides the one
//! that is running.
#![cfg_attr(windows, windows_subsystem = "windows")]

fn has(flag: &str) -> bool {
    std::env::args().any(|a| a == flag)
}

#[cfg(windows)]
fn main() -> std::io::Result<()> {
    if has("--scan") {
        std::process::exit(aegis::disk::run::child(&aegis::paths::data_dir()));
    }
    aegis::win::run(has("--tray"))
}

#[cfg(target_os = "linux")]
fn main() {
    if has("--scan") {
        std::process::exit(aegis::disk::run::child(&aegis::paths::data_dir()));
    }
    if let Err(e) = aegis::wayland::run(has("--tray"), has("--toggle")) {
        eprintln!("aegis-app: {e}");
        std::process::exit(1);
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn main() {
    let _ = has;
    eprintln!("aegis-app is for Windows and Linux; here, run aegis in a terminal");
    std::process::exit(1);
}
