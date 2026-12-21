pub mod app;
pub mod data;
pub mod disk;
pub mod hw;
pub mod meter;
pub mod modules;
pub mod niri;
pub mod paths;
pub mod screen;
#[cfg(windows)]
pub mod sensors;
pub mod tariff;
pub mod theme;
pub mod ui;
pub mod visibility;
#[cfg(target_os = "linux")]
pub mod wayland;
#[cfg(windows)]
pub mod win;
pub mod window;
