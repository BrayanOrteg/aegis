//! One process, as every system describes it. A value that cannot be read is
//! `None`, never 0: another user's GPU, for one.

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(windows)]
pub mod windows;

use super::DiskIo;

/// A part of the GPU with its own clock of busy time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    Graphics,
    Compute,
    /// Encoding and decoding.
    Video,
    Copy,
}

impl Engine {
    pub const ALL: [Engine; 4] = [
        Engine::Graphics,
        Engine::Compute,
        Engine::Video,
        Engine::Copy,
    ];
}

/// What a process does with the GPU. All zeros when it does not use it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuUse {
    /// How busy it kept each engine since the previous reading, in %, in the
    /// order of `Engine::ALL`. `None` until there are two readings.
    pub engines: Option<[f64; 4]>,
    /// Memory on the card that is only its own, in bytes.
    pub vram: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Proc {
    pub pid: i32,
    /// When it started, in ticks since the PC did. With the pid, it tells it
    /// from a later process that got the same pid.
    pub start: u64,
    pub ppid: i32,
    pub pgrp: i32,
    pub session: i32,
    /// Its terminal's device number, 0 without one.
    pub tty: i32,
    pub uid: u32,
    /// As it calls itself.
    pub name: String,
    /// The program's file name; `None` when it is another user's.
    pub exe: Option<String>,
    /// The folder of its program, when known: Windows tells apps apart by it.
    pub folder: Option<String>,
    /// A part of Windows itself: its program is in the Windows folder, or it
    /// is one of the kernel's (`System`, `Registry`). Always false on Linux.
    pub system: bool,
    /// What it runs, when it is an interpreter: a script or a module.
    pub script: Option<String>,
    /// The process Steam puts over a game.
    pub game: bool,
    /// Its systemd unit, as the path of its cgroup.
    pub unit: String,
    /// Its share of the whole CPU since the previous reading, in %, with the
    /// children that ended in between.
    pub cpu: Option<f64>,
    /// CPU time since it started, in seconds.
    pub time: f64,
    /// Memory that is only its own, in bytes.
    pub mem: Option<u64>,
    /// Read only when asked for.
    pub io: Option<DiskIo>,
    pub gpu: Option<GpuUse>,
}
