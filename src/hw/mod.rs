//! The hardware's state: what the PC's sensors say, every `EVERY` seconds.
//!
//! Every value may be missing, and a missing one is drawn as `—`, never as 0.
//! The watts are not here: they come from the sampler's CSV, the one source
//! of power for every screen.

pub mod apps;
pub mod close;
#[cfg(target_os = "linux")]
pub mod linux;
pub mod proc;
#[cfg(windows)]
pub mod windows;

use crate::app::ModuleEvent;
use std::collections::VecDeque;
use std::sync::mpsc::{Sender, channel};

/// Seconds between two readings.
pub const EVERY: f64 = 2.0;
/// Two readings further apart than this (a suspension, a stall) have nothing
/// to say about the time between them.
pub const MAX_GAP: f64 = 10.0;
/// Readings kept: ten minutes.
pub const KEPT: usize = 300;

/// One reading. Loads are percentages (0–100), temperatures °C, memory and
/// space bytes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sample {
    /// Unix time, in seconds.
    pub t: i64,
    pub cpu: Cpu,
    /// One per logical CPU; empty unless asked for (`Want::detail`).
    pub cores: Vec<Core>,
    pub ram: Ram,
    pub gpu: Gpu,
    pub disk_io: Option<DiskIo>,
    pub space: Option<Space>,
}

impl Sample {
    /// The whole CPU's clock: its fastest thread's. A mean would mostly tell
    /// how many of them are asleep.
    pub fn cpu_mhz(&self) -> Option<f64> {
        self.cores.iter().filter_map(|c| c.mhz).reduce(f64::max)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cpu {
    pub name: Option<String>,
    pub load: Option<f64>,
    pub temp: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Core {
    pub load: Option<f64>,
    pub mhz: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ram {
    /// What programs cannot get: total minus available.
    pub used: Option<u64>,
    pub total: Option<u64>,
    /// Swap in use.
    pub swap: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gpu {
    pub name: Option<String>,
    pub load: Option<f64>,
    pub core_mhz: Option<f64>,
    /// As memory is sold: GDDR6 at twice its bus clock.
    pub mem_mhz: Option<f64>,
    /// How much of the time the memory was moving data, in %.
    pub mem_load: Option<f64>,
    /// What the memory can move at its present clock, in bytes per second.
    pub mem_peak: Option<f64>,
    pub vram_used: Option<u64>,
    pub vram_total: Option<u64>,
    /// The chip's edge: the temperature btop shows.
    pub edge: Option<f64>,
    /// The chip's hottest spot.
    pub junction: Option<f64>,
    pub mem_temp: Option<f64>,
    /// Revolutions per minute.
    pub fan: Option<f64>,
    pub mv: Option<f64>,
    /// The power limit, in watts.
    pub cap_w: Option<f64>,
}

impl Gpu {
    /// What the memory is moving, in bytes per second. An estimate: the card
    /// tells how busy its memory is, not the bytes.
    pub fn bandwidth(&self) -> Option<f64> {
        Some(self.mem_peak? * self.mem_load? / 100.0)
    }
}

/// Bytes per second, every physical disk added up.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DiskIo {
    pub read: f64,
    pub written: f64,
}

/// The system volume. `free` counts the blocks reserved for root and
/// `available` does not.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Space {
    pub total: u64,
    pub free: u64,
    pub available: u64,
}

/// What the visible screen needs beyond what is always read: the values the
/// history keeps, the memory and the space. A GPU takes longer to answer for
/// each value than everything else together, so it is not asked for what
/// nobody sees.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Want {
    /// What only Sensors shows: the threads, and the GPU's hottest spot,
    /// memory temperature, clock and load, fan, voltage and power limit.
    pub detail: bool,
    /// The processes, as apps.
    pub processes: bool,
    /// With the processes, what each does with the disk.
    pub io: bool,
}

/// What the app asks of the hardware thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    /// The screen changed.
    Want(Want),
    /// Read now (`r`).
    Refresh,
}

/// Starts the thread that reads the hardware, whatever the screen, and sends
/// each reading as `ModuleEvent::Hardware`, and the apps after it while they
/// are wanted, as `ModuleEvent::Processes`. It is apart from the one that
/// reads the files so that a GPU that does not answer cannot stop the watts.
/// It ends when the app does.
#[cfg(any(target_os = "linux", windows))]
pub fn spawn(tx: Sender<ModuleEvent>) -> Sender<Request> {
    let (ask, asked) = channel();
    std::thread::spawn(move || run(tx, &asked));
    ask
}

/// No reader yet on this system: every value is missing.
#[cfg(not(any(target_os = "linux", windows)))]
pub fn spawn(_: Sender<ModuleEvent>) -> Sender<Request> {
    channel().0
}

#[cfg(any(target_os = "linux", windows))]
fn run(tx: Sender<ModuleEvent>, asked: &std::sync::mpsc::Receiver<Request>) {
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
    /// A load over less time than this is noise.
    const SOON: Duration = Duration::from_millis(300);

    #[cfg(target_os = "linux")]
    let mut reader = linux::Reader::new(std::path::Path::new("/"));
    #[cfg(windows)]
    let mut reader = windows::Reader::new();
    let mut want = Want::default();
    // The first reading has no loads: the second comes right after it.
    let mut wait = SOON;
    loop {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let sample = reader.read(now.unwrap_or_default().as_secs_f64(), want);
        let totals = apps::Totals::from(&sample);
        if tx.send(ModuleEvent::Hardware(Box::new(sample))).is_err() {
            return;
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        if let Some(procs) = reader.processes(now.unwrap_or_default().as_secs_f64(), want) {
            let apps = apps::group(&procs, &totals);
            if tx.send(ModuleEvent::Processes(apps)).is_err() {
                return;
            }
        }
        let done = Instant::now();
        loop {
            let left = (done + wait).saturating_duration_since(Instant::now());
            match asked.recv_timeout(left) {
                Ok(Request::Refresh) => wait = SOON,
                Ok(Request::Want(w)) => {
                    let new = |f: fn(&Want) -> bool| f(&w) && !f(&want);
                    if new(|w| w.detail) || new(|w| w.processes) || new(|w| w.io) {
                        wait = SOON;
                    }
                    want = w;
                }
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        wait = Duration::from_secs_f64(EVERY);
    }
}

/// `AMD Ryzen 7 5700X 8-Core Processor` → `Ryzen 7 5700X`
fn short_cpu_name(full: &str) -> Option<String> {
    let mut name = full.to_string();
    for noise in ["(R)", "(TM)", "AMD ", "Intel ", "CPU "] {
        name = name.replace(noise, "");
    }
    let name = name.split(" @ ").next()?;
    let words: Vec<&str> = name
        .split_whitespace()
        .filter(|w| !w.ends_with("-Core") && *w != "Processor")
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// The values that keep their last ten minutes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Series {
    CpuLoad,
    CpuTemp,
    GpuLoad,
    GpuTemp,
    GpuClock,
    Vram,
    Ram,
    DiskRead,
    DiskWritten,
}

const N_SERIES: usize = 9;

/// `NAN` for a value that could not be read.
#[derive(Clone, Copy, Debug)]
struct Point {
    t: i64,
    v: [f32; N_SERIES],
}

/// The last `KEPT` readings, in memory only (13 KB).
#[derive(Clone, Debug, Default)]
pub struct History(VecDeque<Point>);

impl History {
    pub fn push(&mut self, s: &Sample) {
        // A second reading in the same second, or a clock set back: the
        // points stay in order.
        while self.0.back().is_some_and(|p| p.t >= s.t) {
            self.0.pop_back();
        }
        if self.0.len() == KEPT {
            self.0.pop_front();
        }
        let bytes = |b: Option<u64>| b.map(|b| b as f64);
        // in the order of `Series`
        let v = [
            s.cpu.load,
            s.cpu.temp,
            s.gpu.load,
            s.gpu.edge,
            s.gpu.core_mhz,
            bytes(s.gpu.vram_used),
            bytes(s.ram.used),
            s.disk_io.map(|d| d.read),
            s.disk_io.map(|d| d.written),
        ];
        self.0.push_back(Point {
            t: s.t,
            v: v.map(|v| v.map_or(f32::NAN, |v| v as f32)),
        });
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `(t, value)`, oldest first.
    pub fn series(&self, s: Series) -> impl Iterator<Item = (i64, Option<f64>)> + '_ {
        self.0.iter().map(move |p| {
            let v = p.v[s as usize];
            (p.t, (!v.is_nan()).then_some(f64::from(v)))
        })
    }
}

/// The newest reading and the ones before it: what the screens draw from.
#[derive(Clone, Debug, Default)]
pub struct Hardware {
    pub last: Option<Sample>,
    pub history: History,
}

impl Hardware {
    pub fn apply(&mut self, s: Sample) {
        self.history.push(&s);
        self.last = Some(s);
    }

    /// The newest reading, unless it is too old to be called current: a GPU
    /// that stops answering holds its thread, and the numbers with it.
    pub fn fresh(&self, now: i64) -> Option<&Sample> {
        self.last.as_ref().filter(|_| self.stale(now).is_none())
    }

    /// Seconds since the newest reading, when it is too old.
    pub fn stale(&self, now: i64) -> Option<i64> {
        let age = now - self.last.as_ref()?.t;
        (age as f64 > MAX_GAP).then_some(age)
    }
}

/// `points` (time order) as `n` columns that span the last `span` seconds up
/// to `now`: the mean of each column's points. A column without points takes
/// the one before it if it is at most `gap` seconds old, and is `None`
/// otherwise. The columns' limits are fixed in time, so the curve moves by
/// whole columns and a point never changes column while it is on screen.
pub fn columns(
    points: impl Iterator<Item = (i64, Option<f64>)>,
    now: i64,
    span: f64,
    n: usize,
    gap: f64,
) -> Vec<Option<f64>> {
    grouped(points, now, span, n, gap, |sum, count, _| {
        sum / f64::from(count)
    })
}

/// The same with the highest of each column: a short peak keeps its height.
pub fn peaks(
    points: impl Iterator<Item = (i64, Option<f64>)>,
    now: i64,
    span: f64,
    n: usize,
    gap: f64,
) -> Vec<Option<f64>> {
    grouped(points, now, span, n, gap, |_, _, most| most)
}

/// `of` gets each column's sum, count and highest.
fn grouped(
    points: impl Iterator<Item = (i64, Option<f64>)>,
    now: i64,
    span: f64,
    n: usize,
    gap: f64,
    of: impl Fn(f64, u32, f64) -> f64,
) -> Vec<Option<f64>> {
    if n == 0 {
        return Vec::new();
    }
    let step = span / n as f64;
    let last = (now as f64 / step).floor(); // the column `now` is in
    let first = last - (n - 1) as f64;
    let mut sums = vec![(0.0, 0u32, f64::MIN); n];
    // The newest point before each column's end, for the empty ones.
    let mut newest: Vec<Option<(i64, Option<f64>)>> = vec![None; n];
    let mut before = None;
    for (t, v) in points.filter(|p| p.0 <= now) {
        let k = (t as f64 / step).floor() - first;
        if k < 0.0 {
            before = Some((t, v));
            continue;
        }
        let k = (k as usize).min(n - 1);
        newest[k] = Some((t, v));
        if let Some(v) = v {
            sums[k].0 += v;
            sums[k].1 += 1;
            sums[k].2 = v.max(sums[k].2);
        }
    }
    (0..n)
        .map(|k| {
            if newest[k].is_some() {
                before = newest[k];
                let (sum, count, most) = sums[k];
                return (count > 0).then(|| of(sum, count, most));
            }
            let start = (first + k as f64) * step;
            before
                .filter(|&(t, _)| start - t as f64 <= gap)
                .and_then(|(_, v)| v)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(t: i64, load: Option<f64>) -> Sample {
        Sample {
            t,
            cpu: Cpu {
                load,
                ..Cpu::default()
            },
            ..Sample::default()
        }
    }

    #[test]
    fn the_history_keeps_ten_minutes_in_order() {
        let mut h = History::default();
        for i in 0..400 {
            h.push(&at(i * 2, Some(i as f64)));
        }
        assert_eq!(h.len(), KEPT);
        assert_eq!(h.series(Series::CpuLoad).next(), Some((200, Some(100.0))));
        // the clock set back one minute
        h.push(&at(740, None));
        let last: Vec<_> = h.series(Series::CpuLoad).skip(h.len() - 2).collect();
        assert_eq!(last, [(738, Some(369.0)), (740, None)]);
        assert!(std::mem::size_of::<Point>() * KEPT < 20_000);
    }

    #[test]
    fn a_cpu_name_without_its_noise() {
        let short = |s| short_cpu_name(s);
        assert_eq!(
            short("AMD Ryzen 7 5700X 8-Core Processor").as_deref(),
            Some("Ryzen 7 5700X")
        );
        assert_eq!(
            short("Intel(R) Core(TM) i7-9750H CPU @ 2.60GHz").as_deref(),
            Some("Core i7-9750H")
        );
        assert_eq!(short(""), None);
    }

    #[test]
    fn a_column_is_the_mean_of_its_points() {
        let pts = [(0, Some(10.0)), (2, Some(30.0)), (5, Some(50.0)), (7, None)];
        let c = columns(pts.into_iter(), 9, 10.0, 2, 10.0);
        assert_eq!(c, [Some(20.0), Some(50.0)]);
    }

    #[test]
    fn a_gap_stays_a_gap() {
        let pts = [(0, Some(1.0)), (2, Some(1.0)), (50, Some(3.0))];
        let c = columns(pts.into_iter(), 59, 60.0, 12, 5.0);
        assert_eq!(c[0], Some(1.0));
        assert_eq!(c[1], Some(1.0), "5 s after 0–2 is still the same");
        assert!(c[2..10].iter().all(Option::is_none), "{c:?}");
        assert_eq!(c[10], Some(3.0));
    }

    /// More columns than readings: each reading holds until the next.
    #[test]
    fn narrow_columns_have_no_holes() {
        let pts = (0..30).map(|i| (i * 2, Some(i as f64)));
        let c = columns(pts, 59, 60.0, 60, 5.0);
        assert!(c.iter().all(Option::is_some), "{c:?}");
    }

    #[test]
    fn an_old_reading_is_not_current() {
        let mut hw = Hardware::default();
        assert_eq!(hw.stale(100), None, "nothing read yet");
        hw.apply(at(100, Some(1.0)));
        assert!(hw.fresh(110).is_some());
        assert!(hw.fresh(111).is_none());
        assert_eq!(hw.stale(111), Some(11));
    }
}
