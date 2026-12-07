//! aegis in its own window (Windows). `--tray` starts it hidden, by the clock.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() -> std::io::Result<()> {
    aegis::win::run(std::env::args().any(|a| a == "--tray"))
}

#[cfg(not(windows))]
fn main() {
    eprintln!("aegis-app is for Windows; here, run aegis in a terminal");
    std::process::exit(1);
}
