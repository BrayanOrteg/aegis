//! The hardware on Windows, without administrator rights or extra drivers:
//! the performance counters (PDH) for the CPU and the disks, and the GPU
//! driver's library: ADL for AMD, NVML for NVIDIA. Both stay open between
//! readings.
//!
//! `report` is for `aegis --sensors`: it asks every source the screens use,
//! or may use, and prints what each one answered.
//!
//! It prints no names of people, programs or folders: processes are only
//! counted.
//!
//! # What a real PC answered
//!
//! Ryzen 7 5700X, RX 9060 XT (GDDR6, 16 GB), TUF B550 board, Windows 11,
//! without administrator rights. The GPU was read idle and under a WebGL
//! load; every ADL figure below moved as expected with the load.
//!
//! | screen value | source | answered |
//! |---|---|---|
//! | CPU load, per thread | `% Processor Time`: the time it was busy, as on Linux and in Task Manager since 2025. `% Processor Utility`, Task Manager's before, also counts how fast the clock ran: a third more here (28 for 21) | yes |
//! | CPU clock, per thread | `Processor Frequency` × `% Processor Performance` / 100 | yes, up to ~4740 MHz |
//! | CPU temperature | what AMD Software publishes (`sensors::ryzen`); `Thermal Zone Information` | yes, from AMD Software: 49–61 °C idle, 86 under load. A desktop board has no ACPI thermal zone (`PDH_NO_DATA`), and the sensor itself needs a kernel driver and administrator rights: without AMD Software, `—` |
//! | RAM, swap | `GlobalMemoryStatusEx`, `Paging File % Usage` | yes |
//! | disk traffic | `PhysicalDisk(*)` bytes/sec, `_Total` | yes |
//! | space | `data::space::system_volume` | yes |
//! | GPU name | DXCore `DriverDescription` | yes |
//! | GPU load | ADL sensor 19 | yes, 0–73 % in the test |
//! | GPU core clock | ADL sensor 1 | yes. **0 MHz and ~40 mV are real**: the chip sleeps between frames when idle. Awake idle 30–200 MHz, load ~2600–2800 |
//! | memory clock | ADL sensor 2 | yes, already as sold: 908 idle, 1739, 2502 top. **Do not double it** as Linux does for GDDR6 (2502 here ≈ Linux's 1258 × 2) |
//! | memory load | ADL sensor 20 | yes |
//! | memory peak | `ADL2_Adapter_MemoryInfo2_Get`: kind and MB/s at the top clock | `GDDR6`, 322304 MB/s. At the present clock: × sensor 2 / the top one |
//! | memory's top clock | `ADL2_Adapter_ObservedClockInfo_Get` | 2518 MHz, as sold: 322304 MB/s on 128 bits |
//! | VRAM used / total | ADL `DedicatedVRAMUsage` (MB); DXCore `DedicatedAdapterMemory` | 1714 MB of 17043521536 B; `GPU Adapter Memory` counter agrees |
//! | edge, hot spot, memory °C | ADL sensors 8, 27, 9 | yes |
//! | fan | ADL sensor 14 (rpm), 15 (%) | yes; 0 below ~60 °C (the card stops its fans) |
//! | voltage | ADL sensor 21 (mV) | yes, 450–910 awake |
//! | power limit | ADL `OverdriveN_PowerLimit`, `Overdrive6_PowerControl`, `Overdrive8_Current_SettingX2` | **no**: not supported (-8) on RDNA 4. ADLX might; not tried. Draw `—` |
//! | board power | ADL sensor 73 (W) | yes; the sampler already reads it |
//!
//! An RTX 4070 (driver 610.88), read with `nvidia-smi`, which asks NVML as
//! aegis does: load, core and memory clocks (210 and 405 MHz idle, 10501 MHz
//! memory top for its 21 Gbps), temperature (43 °C idle), VRAM used and total
//! (12282 MiB, 270 of them reserved, which `used` leaves out), the fan asked
//! for in % (0: it stops idle) and the power limit (215 W). No hot spot, no
//! memory temperature and no voltage. The fan in rpm is a newer call that
//! `nvidia-smi` does not print.
//!
//! Sensors 40 and 41 are the PCIe link (here 3 and 16: probably gen 4, x16;
//! Windows itself reports 5 and 16, perhaps the card's internal bridge). 38,
//! 39 and 46–49 are SmartShift, always 0 on a desktop. 58 is not named in the
//! headers.

use super::{Core, Cpu, DiskIo, EVERY, Gpu, MAX_GAP, Ram, Sample, Space, Want};
use crate::sensors::amd::{Amd, PmLog};
use crate::sensors::detect::{self, Vendor};
use crate::sensors::nvidia::{self, Nvidia};
use crate::sensors::ryzen::{self, Ryzen};
use crate::sensors::{cpu, wide};
use std::collections::BTreeMap;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::time::Duration;
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Performance::{
    PDH_FMT_COUNTERVALUE, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY,
    PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
    PdhGetFormattedCounterArrayW, PdhGetFormattedCounterValue, PdhOpenQueryW,
};
use windows_sys::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2,
};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::{
    ALL_PROCESSOR_GROUPS, GetActiveProcessorCount, GetProcessIoCounters, GetProcessTimes,
    IO_COUNTERS, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};

/// Seconds between two looks at the free space.
const SPACE_EVERY: f64 = 10.0;
/// Seconds between two searches for a source that is missing: a driver being
/// updated, an external GPU.
const RESCAN: f64 = 60.0;
/// Seconds between two readings of the GPU while Sensors does not show. Its
/// driver costs more than everything else together, so in between the last
/// values hold.
const GPU_EVERY: f64 = 4.0;

pub struct Reader {
    cpu_name: Option<String>,
    counters: Option<Counters>,
    gpu: Option<Card>,
    /// When the GPU was last read, and what it said.
    gpu_last: Option<(f64, Gpu)>,
    scanned: Option<f64>,
    /// When the counters were last collected.
    collected: Option<f64>,
    space: Option<(f64, Option<Space>)>,
    /// The CPU's temperature, from AMD Software.
    ryzen: Ryzen,
    /// Read only while they are wanted.
    processes: Option<super::proc::windows::Reader>,
}

impl Default for Reader {
    fn default() -> Reader {
        Reader::new()
    }
}

impl Reader {
    pub fn new() -> Reader {
        Reader {
            cpu_name: cpu::name().and_then(|n| super::short_cpu_name(&n)),
            counters: None,
            gpu: None,
            gpu_last: None,
            scanned: None,
            collected: None,
            space: None,
            ryzen: Ryzen::default(),
            processes: None,
        }
    }

    /// One reading at `now`, in Unix seconds. What is counted since the
    /// previous reading (loads, clocks, disk traffic) is missing from the
    /// first one and after `MAX_GAP` seconds.
    pub fn read(&mut self, now: f64, want: Want) -> Sample {
        let missing = self.counters.is_none() || self.gpu.is_none();
        if self
            .scanned
            .is_none_or(|at| missing && past(at, now, RESCAN))
        {
            self.scanned = Some(now);
            self.counters = self.counters.take().or_else(Counters::open);
            self.gpu = self.gpu.take().or_else(Card::open);
        }
        let collected = self.counters.as_ref().is_some_and(Counters::collect);
        let before = self.collected.take();
        self.collected = collected.then_some(now);
        let near = collected && before.is_some_and(|at| now > at && now - at <= MAX_GAP);
        let rates = self.counters.as_ref().filter(|_| near);
        let load = rates.and_then(|c| value(c.cpu?)).map(percent);
        let disk_io = rates.and_then(Counters::disk_io);
        Sample {
            t: now as i64,
            cpu: Cpu {
                name: self.cpu_name.clone(),
                load,
                temp: self.ryzen.temp(now),
            },
            cores: match (&self.counters, want.detail) {
                (Some(c), true) => c.cores(near),
                _ => Vec::new(),
            },
            ram: memory(self.counters.as_ref().and_then(|c| value(c.swap?))),
            gpu: self.gpu(now, want.detail),
            disk_io,
            space: self.space(now),
        }
    }

    /// Every process, while the screen wants them.
    pub fn processes(&mut self, now: f64, want: Want) -> Option<Vec<super::proc::Proc>> {
        if !want.processes {
            self.processes = None;
            return None;
        }
        // SAFETY: no arguments but a constant.
        let cpus = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) } as usize;
        let ask = super::proc::windows::Ask { cpus, io: want.io };
        self.processes
            .get_or_insert_with(super::proc::windows::Reader::new)
            .read(now, ask)
    }

    fn gpu(&mut self, now: f64, detail: bool) -> Gpu {
        let Some(card) = &self.gpu else {
            return Gpu::default();
        };
        if !detail && let Some(last) = held(self.gpu_last.as_ref(), now) {
            return last;
        }
        let Some(gpu) = card.read(detail) else {
            // The driver stopped answering: it is opened again later.
            (self.gpu, self.gpu_last) = (None, None);
            return Gpu::default();
        };
        // Held without the detail, which is only for who looks at it now.
        self.gpu_last = Some((now, without_detail(&gpu)));
        gpu
    }

    fn space(&mut self, now: f64) -> Option<Space> {
        if let Some((at, space)) = self.space
            && !past(at, now, SPACE_EVERY)
        {
            return space;
        }
        let space = crate::data::space::system_volume().ok().map(|v| v.1);
        self.space = Some((now, space));
        space
    }
}

/// The GPU's last values, while they still hold.
fn held(last: Option<&(f64, Gpu)>, now: f64) -> Option<Gpu> {
    // Half a reading early: one that comes a little soon must not wait for
    // the next.
    last.filter(|(at, _)| !past(*at, now, GPU_EVERY - EVERY / 2.0))
        .map(|(_, gpu)| gpu.clone())
}

/// Whether `every` seconds went by since `at`, or the clock was set back.
fn past(at: f64, now: f64, every: f64) -> bool {
    !(0.0..every).contains(&(now - at))
}

/// Counted between two instants that are not exactly the counter's, a load
/// may leave its range by a hair.
fn percent(v: f64) -> f64 {
    v.clamp(0.0, 100.0)
}

/// The performance counters, in one query.
struct Counters {
    query: PDH_HQUERY,
    cpu: Option<PDH_HCOUNTER>,
    /// Per thread: load, nominal clock, and the present one in % of it.
    threads: [Option<PDH_HCOUNTER>; 3],
    swap: Option<PDH_HCOUNTER>,
    /// Read and written.
    disks: [Option<PDH_HCOUNTER>; 2],
}

impl Counters {
    fn open() -> Option<Counters> {
        let mut query: PDH_HQUERY = null_mut();
        // SAFETY: `query` outlives the call, which fills it.
        if unsafe { PdhOpenQueryW(null(), 0, &mut query) } != 0 {
            return None;
        }
        // SAFETY: the query was just opened.
        let add = |path: &str| unsafe { add(query, path) }.ok();
        Some(Counters {
            query,
            cpu: add(r"\Processor Information(_Total)\% Processor Time"),
            threads: [CPU_LOAD, CPU_BASE, CPU_CLOCK].map(add),
            swap: add(r"\Paging File(_Total)\% Usage"),
            disks: [
                add(r"\PhysicalDisk(_Total)\Disk Read Bytes/sec"),
                add(r"\PhysicalDisk(_Total)\Disk Write Bytes/sec"),
            ],
        })
    }

    fn collect(&self) -> bool {
        // SAFETY: the query is open until `drop`.
        unsafe { PdhCollectQueryData(self.query) == 0 }
    }

    /// One per logical CPU, also before there are rates: how many there are
    /// is already known.
    fn cores(&self, near: bool) -> Vec<Core> {
        // SAFETY: the counters belong to this query.
        let all = |c: Option<PDH_HCOUNTER>| c.and_then(|c| unsafe { values(c) }.ok());
        let [load, base, clock] = self.threads.map(|c| all(c).unwrap_or_default());
        if near {
            cores(&load, &base, &clock)
        } else {
            cores(&Vec::new(), &base, &Vec::new())
        }
    }

    fn disk_io(&self) -> Option<DiskIo> {
        let [read, written] = self.disks;
        Some(DiskIo {
            read: value(read?)?,
            written: value(written?)?,
        })
    }
}

impl Drop for Counters {
    fn drop(&mut self) {
        // SAFETY: opened by `open`, closed only here.
        unsafe { PdhCloseQuery(self.query) };
    }
}

/// # Safety
/// `query` must be open.
pub(super) unsafe fn add(query: PDH_HQUERY, path: &str) -> Result<PDH_HCOUNTER, u32> {
    let mut counter: PDH_HCOUNTER = null_mut();
    match unsafe { PdhAddEnglishCounterW(query, wide(path).as_ptr(), 0, &mut counter) } {
        0 => Ok(counter),
        err => Err(err),
    }
}

/// A counter with one instance. Only for counters of an open query: `Counters`
/// keeps its own open while it lives.
fn value(counter: PDH_HCOUNTER) -> Option<f64> {
    let mut v = PDH_FMT_COUNTERVALUE::default();
    // SAFETY: the counter is valid and `v` outlives the call.
    let err = unsafe { PdhGetFormattedCounterValue(counter, PDH_FMT_DOUBLE, null_mut(), &mut v) };
    // SAFETY: the format asked for is the double.
    (err == 0 && v.CStatus <= VALID).then_some(unsafe { v.Anonymous.doubleValue })
}

/// The threads in Windows' order: by processor group, then by number. PDH
/// lists them as text, `0,10` before `0,2`, with a `_Total` per group.
fn cores(load: &Values, base: &Values, clock: &Values) -> Vec<Core> {
    let mut all: BTreeMap<(u32, u32), [Option<f64>; 3]> = BTreeMap::new();
    for (k, values) in [load, base, clock].into_iter().enumerate() {
        for (name, value) in values {
            if let Some((group, n)) = name.split_once(',')
                && let (Ok(group), Ok(n)) = (group.parse(), n.parse())
            {
                all.entry((group, n)).or_default()[k] = Some(*value);
            }
        }
    }
    all.into_values()
        .map(|[load, base, clock]| Core {
            load: load.map(percent),
            mhz: base.zip(clock).map(|(base, clock)| base * clock / 100.0),
        })
        .collect()
}

/// `swap`: how much of the paging files is in use, in %.
fn memory(swap: Option<f64>) -> Ram {
    let Some(m) = memory_status() else {
        return Ram::default();
    };
    Ram {
        used: Some(m.ullTotalPhys - m.ullAvailPhys),
        total: Some(m.ullTotalPhys),
        // what can be committed is the RAM and the paging files
        swap: swap_used(m.ullTotalPageFile.saturating_sub(m.ullTotalPhys), swap),
    }
}

/// Without a paging file there is no counter either, and nothing in use.
fn swap_used(files: u64, used: Option<f64>) -> Option<u64> {
    if files == 0 {
        return Some(0);
    }
    used.map(|p| (files as f64 * p / 100.0) as u64)
}

fn memory_status() -> Option<MEMORYSTATUSEX> {
    let mut m = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `m` outlives the call and tells its own size.
    (unsafe { GlobalMemoryStatusEx(&mut m) } != 0).then_some(m)
}

/// The card on screen: the AMD or NVIDIA one with the most memory.
struct Card {
    driver: Driver,
    name: Option<String>,
    /// What the memory moves in a second for each MHz of its clock, in bytes.
    bytes_per_mhz: Option<f64>,
}

enum Driver {
    /// With the card's memory, as Windows tells it: ADL has only what is used.
    Amd(Amd, Option<u64>),
    /// NVML's number for the card.
    Nvidia(Nvidia, usize),
}

impl Card {
    fn open() -> Option<Card> {
        let found = detect::gpus()?;
        let gpu = biggest(&found)?;
        let name = short_gpu_name(&gpu.name);
        if gpu.vendor == Vendor::Nvidia {
            let nv = Nvidia::open()?;
            let i = nv.find(gpu.device_id)?;
            let bytes_per_mhz = nv.read(i, true)?.bytes_per_mhz();
            return Some(Card {
                driver: Driver::Nvidia(nv, i),
                name,
                bytes_per_mhz,
            });
        }
        let amd = Amd::open(&[gpu.device_id])?;
        Some(Card {
            bytes_per_mhz: amd.bytes_per_mhz(),
            driver: Driver::Amd(amd, gpu.memory),
            name,
        })
    }

    /// `None` when the driver stopped answering.
    fn read(&self, detail: bool) -> Option<Gpu> {
        let mut gpu = match &self.driver {
            Driver::Amd(amd, memory) => {
                let log = amd.sensors()?;
                let mut gpu = Gpu {
                    vram_used: amd.vram_used(),
                    vram_total: *memory,
                    ..always(&log)
                };
                if detail {
                    add_detail(&mut gpu, &log);
                }
                gpu
            }
            Driver::Nvidia(nv, i) => from_nvml(nv.read(*i, detail)?),
        };
        gpu.name = self.name.clone();
        gpu.mem_peak = peak(gpu.mem_mhz, self.bytes_per_mhz);
        Some(gpu)
    }
}

/// What the memory can move at its present clock, in bytes per second.
fn peak(mhz: Option<f64>, bytes_per_mhz: Option<f64>) -> Option<f64> {
    Some(mhz? * bytes_per_mhz?)
}

/// What is held between readings: what the history keeps, and the memory.
fn without_detail(gpu: &Gpu) -> Gpu {
    Gpu {
        name: gpu.name.clone(),
        load: gpu.load,
        core_mhz: gpu.core_mhz,
        edge: gpu.edge,
        vram_used: gpu.vram_used,
        vram_total: gpu.vram_total,
        ..Gpu::default()
    }
}

fn biggest(all: &[detect::Gpu]) -> Option<&detect::Gpu> {
    all.iter()
        .filter(|g| matches!(g.vendor, Vendor::Amd | Vendor::Nvidia) && !g.integrated)
        .max_by_key(|g| g.memory)
}

/// `AMD Radeon RX 9060 XT` → `Radeon RX 9060 XT`, `NVIDIA GeForce RTX 4070`
/// → `GeForce RTX 4070`
fn short_gpu_name(full: &str) -> Option<String> {
    let full = full.trim();
    let name = ["AMD ", "NVIDIA "]
        .iter()
        .find_map(|brand| full.strip_prefix(brand))
        .unwrap_or(full);
    (!name.is_empty()).then(|| name.to_string())
}

/// NVML has no hot spot, no core voltage and, on a GeForce, no memory
/// temperature: they stay missing.
fn from_nvml(r: nvidia::Reading) -> Gpu {
    Gpu {
        load: r.load,
        core_mhz: r.core_mhz,
        edge: r.temp,
        mem_mhz: r.mem_mhz,
        mem_load: r.mem_load,
        vram_used: r.vram_used,
        vram_total: r.vram_total,
        fan: r.fan_rpm,
        cap_w: r.cap_w,
        ..Gpu::default()
    }
}

/// What the history keeps.
fn always(log: &PmLog) -> Gpu {
    Gpu {
        load: log.get(19),
        core_mhz: log.get(1),
        edge: log.get(8),
        ..Gpu::default()
    }
}

/// What only Sensors shows. The power limit stays missing: this driver does
/// not tell it.
fn add_detail(gpu: &mut Gpu, log: &PmLog) {
    gpu.mem_mhz = log.get(2);
    gpu.mem_load = log.get(20);
    gpu.junction = log.get(27);
    gpu.mem_temp = log.get(9);
    gpu.fan = log.get(14);
    gpu.mv = log.get(21);
}

/// Rates are counted between two readings this far apart.
const APART: Duration = Duration::from_secs(2);
/// The counter exists, but nothing here has it: a desktop's thermal zones.
const PDH_NO_DATA: u32 = 0x8000_07d5;
/// Instances of one counter printed before the rest are only counted.
const SHOWN: usize = 20;

/// The highest status of a counter that has a value: `PDH_CSTATUS_VALID_DATA`
/// is 0 and `PDH_CSTATUS_NEW_DATA` 1.
const VALID: u32 = 1;

const CPU_LOAD: &str = r"\Processor Information(*)\% Processor Time";
const CPU_BASE: &str = r"\Processor Information(*)\Processor Frequency";
const CPU_CLOCK: &str = r"\Processor Information(*)\% Processor Performance";

/// `(what it is for, counter)`. The English names work on a Windows in any
/// language.
const COUNTERS: [(&str, &str); 11] = [
    ("CPU load", CPU_LOAD),
    (
        "CPU utility",
        r"\Processor Information(*)\% Processor Utility",
    ),
    ("CPU base clock", CPU_BASE),
    ("CPU clock, % of base", CPU_CLOCK),
    (
        "thermal zones, K",
        r"\Thermal Zone Information(*)\Temperature",
    ),
    ("swap, %", r"\Paging File(*)\% Usage"),
    ("disk read, B/s", r"\PhysicalDisk(*)\Disk Read Bytes/sec"),
    ("disk write, B/s", r"\PhysicalDisk(*)\Disk Write Bytes/sec"),
    ("VRAM per GPU, B", r"\GPU Adapter Memory(*)\Dedicated Usage"),
    (GPU_ENGINES, r"\GPU Engine(*)\Utilization Percentage"),
    (GPU_MEMORY, r"\GPU Process Memory(*)\Dedicated Usage"),
];
/// One instance per process and engine: hundreds, so they are added up.
const GPU_ENGINES: &str = "GPU per process, %";
const GPU_MEMORY: &str = "VRAM per process, B";

pub(super) type Values = Vec<(String, f64)>;

/// What every source answered. Takes `APART` seconds.
pub fn report() -> String {
    let mut out = String::from("\nWhat the other screens will read\n");
    let mut line = |name: &str, value: String| out += &format!("  {name:<22}{value}\n");

    for ((name, _), answer) in COUNTERS.iter().zip(counters(&COUNTERS.map(|c| c.1))) {
        let text = match answer {
            Err(PDH_NO_DATA) => "none on this PC".into(),
            Err(code) => format!("no answer ({code:#010x})"),
            Ok(v) if *name == GPU_ENGINES => engines(&v),
            Ok(v) if *name == GPU_MEMORY => per_process(&v),
            Ok(v) => list(&v),
        };
        line(name, text);
    }

    let ryzen = match ryzen::read() {
        None => "AMD Software does not publish it".into(),
        Some(b) => match ryzen::parse(&b) {
            Some(f) => format!(
                "{:.1} °C · {:.0} MHz · {:.3} V, from AMD Software",
                f.temp, f.mhz, f.volts
            ),
            None => "AMD Software publishes it in a layout aegis does not know".into(),
        },
    };
    line("CPU temperature", ryzen);
    line("RAM", ram().unwrap_or("no answer".into()));
    let space = match crate::data::space::system_volume() {
        Ok((volume, s)) => format!(
            "{volume} total {} · free {} · available {}",
            s.total, s.free, s.available
        ),
        Err(e) => format!("no answer ({e})"),
    };
    line("space, B", space);

    let found = detect::gpus().unwrap_or_default();
    for g in &found {
        let memory = g.memory.map_or("no answer".into(), |b| b.to_string());
        line("GPU's own memory, B", memory);
    }
    for (name, value) in adl(&found).into_iter().chain(nvml(&found)) {
        line(&name, value);
    }
    for (name, value) in processes() {
        line(name, value);
    }
    out
}

/// Each counter's value per instance, or the code PDH answered with.
fn counters(paths: &[&str]) -> Vec<Result<Values, u32>> {
    unsafe {
        let mut query: PDH_HQUERY = null_mut();
        let err = PdhOpenQueryW(null(), 0, &mut query);
        if err != 0 {
            return paths.iter().map(|_| Err(err)).collect();
        }
        let added: Vec<Result<PDH_HCOUNTER, u32>> = paths.iter().map(|p| add(query, p)).collect();
        PdhCollectQueryData(query);
        std::thread::sleep(APART);
        PdhCollectQueryData(query);
        let out = added.into_iter().map(|c| values(c?)).collect();
        PdhCloseQuery(query);
        out
    }
}

/// # Safety
/// `counter` must belong to an open query.
pub(super) unsafe fn values(counter: PDH_HCOUNTER) -> Result<Values, u32> {
    let (mut bytes, mut n) = (0, 0);
    unsafe {
        let ask = |bytes: &mut u32, n: &mut u32, items| {
            PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, bytes, n, items)
        };
        let err = ask(&mut bytes, &mut n, null_mut()); // the size
        if err != PDH_MORE_DATA {
            return if err == 0 { Ok(Vec::new()) } else { Err(err) };
        }
        let mut buf = vec![0u64; (bytes as usize).div_ceil(8)]; // u64: aligned
        let items = buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        let err = ask(&mut bytes, &mut n, items);
        if err != 0 {
            return Err(err);
        }
        Ok(std::slice::from_raw_parts(items, n as usize)
            .iter()
            .filter(|i| i.FmtValue.CStatus <= VALID)
            .map(|i| {
                let len = (0..).take_while(|&k| *i.szName.add(k) != 0).count();
                let name = std::slice::from_raw_parts(i.szName, len);
                let value = i.FmtValue.Anonymous.doubleValue;
                (String::from_utf16_lossy(name), value)
            })
            .collect())
    }
}

fn list(v: &Values) -> String {
    if v.is_empty() {
        return "answers, with no instances".into();
    }
    let mut text: Vec<String> = v
        .iter()
        .take(SHOWN)
        .map(|(name, value)| format!("{name}={value:.1}"))
        .collect();
    if v.len() > SHOWN {
        text.push(format!("and {} more", v.len() - SHOWN));
    }
    text.join(" · ")
}

/// `pid_4321_luid_0x0_0xD3F1_phys_0_eng_3_engtype_VideoDecode` →
/// `(4321, "VideoDecode")`
pub(super) fn engine(instance: &str) -> Option<(u32, &str)> {
    let pid = instance.strip_prefix("pid_")?.split('_').next()?;
    let kind = instance.split_once("engtype_")?.1;
    Some((pid.parse().ok()?, kind))
}

/// The load of each type of engine, and how many processes use it.
fn engines(v: &Values) -> String {
    let mut kinds: BTreeMap<&str, (f64, usize)> = BTreeMap::new();
    for (name, value) in v {
        let kind = engine(name).map_or("unknown name", |e| e.1);
        let k = kinds.entry(kind).or_default();
        k.0 += value;
        k.1 += usize::from(*value > 0.0);
    }
    let text: Vec<String> = kinds
        .iter()
        .map(|(kind, (sum, busy))| format!("{kind}={sum:.1} ({busy} busy)"))
        .collect();
    format!("{} instances: {}", v.len(), text.join(" · "))
}

fn per_process(v: &Values) -> String {
    let sum: f64 = v.iter().map(|p| p.1).sum();
    let some = v.iter().filter(|p| p.1 > 0.0).count();
    format!("{} instances, {some} with memory, {sum:.0} in all", v.len())
}

fn ram() -> Option<String> {
    memory_status().map(|m| {
        let used = m.ullTotalPhys - m.ullAvailPhys;
        format!("used {used} of {} B", m.ullTotalPhys)
    })
}

/// Names of ADL's sensors (`ADL_PMLOG_*`), by number: those the screens use.
fn adl_name(i: usize) -> &'static str {
    match i {
        1 => "core clock, MHz (0: asleep)",
        2 => "memory clock, MHz, as sold",
        3 => "SoC clock, MHz",
        8 => "edge, °C",
        9 => "memory, °C",
        14 => "fan, rpm",
        15 => "fan, %",
        19 => "load, %",
        20 => "memory load, %",
        21 => "voltage, mV",
        22 => "memory voltage, mV",
        23 => "chip power, W",
        27 => "hot spot, °C",
        30 => "graphics power, W",
        38 | 39 | 46..=49 => "SmartShift",
        40 => "PCIe speed, code",
        41 => "PCIe lanes",
        44 => "fabric clock, MHz",
        73 => "board power, W",
        _ => "",
    }
}

/// Every sensor the AMD driver has for each discrete card.
fn adl(found: &[detect::Gpu]) -> Vec<(String, String)> {
    let ids = detect::discrete(found, Vendor::Amd);
    if ids.is_empty() {
        return Vec::new();
    }
    let Some(amd) = Amd::open(&ids) else {
        return vec![("ADL".into(), "no answer".into())];
    };
    let mut out = Vec::new();
    for card in amd.everything() {
        let vram = card
            .vram_mb
            .map_or("no answer".into(), |mb| format!("{mb} MB"));
        out.push(("ADL VRAM used".into(), vram));
        let memory = card
            .memory
            .as_ref()
            .map_or("no answer".into(), |(kind, mb_s)| {
                let mhz = card.top_memory_mhz.map_or("?".into(), |m| m.to_string());
                format!("{kind}, {mb_s} MB/s at its top clock, {mhz} MHz")
            });
        out.push(("ADL memory".into(), memory));
        for (i, value) in card.sensors {
            out.push((
                format!("ADL sensor {i}"),
                format!("{value}  {}", adl_name(i)),
            ));
        }
    }
    out
}

/// What NVML answers for each card it sees, and which one is on screen.
fn nvml(found: &[detect::Gpu]) -> Vec<(String, String)> {
    if detect::discrete(found, Vendor::Nvidia).is_empty() {
        return Vec::new();
    }
    let Some(nv) = Nvidia::open() else {
        return vec![("NVML".into(), "no answer".into())];
    };
    let shown = biggest(found)
        .filter(|g| g.vendor == Vendor::Nvidia)
        .and_then(|g| nv.find(g.device_id));
    let mut out = vec![(
        "NVML cards".into(),
        format!(
            "{}, on screen: {}",
            nv.count(),
            shown.map_or("none".into(), |i| format!("#{i}"))
        ),
    )];
    for i in 0..nv.count() {
        let Some(r) = nv.read(i, true) else {
            out.push((format!("NVML #{i}"), "no answer".into()));
            continue;
        };
        let v =
            |x: Option<f64>, unit: &str| x.map_or("no answer".into(), |x| format!("{x} {unit}"));
        let b = |x: Option<u64>| x.map_or("no answer".into(), |x| x.to_string());
        let fields = [
            ("load", v(r.load, "%")),
            ("core clock", v(r.core_mhz, "MHz")),
            ("temperature", v(r.temp, "°C")),
            ("memory clock", v(r.mem_mhz, "MHz")),
            ("memory load", v(r.mem_load, "%")),
            (
                "memory bus",
                r.bus_bits
                    .map_or("no answer".into(), |b| format!("{b} bits")),
            ),
            ("VRAM used, B", b(r.vram_used)),
            ("VRAM total, B", b(r.vram_total)),
            ("fan", v(r.fan_rpm, "rpm")),
            ("fan asked", v(r.fan_percent, "%")),
            ("power limit", v(r.cap_w, "W")),
        ];
        for (name, value) in fields {
            out.push((format!("NVML #{i} {name}"), value));
        }
    }
    out
}

/// Closes the handle when dropped.
pub(super) struct Handle(pub(super) HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// How many processes there are and how many answer each question without
/// administrator rights.
fn processes() -> Vec<(&'static str, String)> {
    let Some(pids) = pids() else {
        return vec![("processes", "no answer".into())];
    };
    let (mut opened, mut times, mut memory, mut private, mut io) = (0, 0, 0, 0, 0);
    for pid in &pids {
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, *pid);
            if h.is_null() {
                continue;
            }
            let h = Handle(h);
            opened += 1;
            let mut t: [FILETIME; 4] = zeroed();
            let [a, b, c, d] = &mut t;
            times += usize::from(GetProcessTimes(h.0, a, b, c, d) != 0);
            let mut m = PROCESS_MEMORY_COUNTERS_EX2::default();
            let size = size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
            let ok = GetProcessMemoryInfo(h.0, (&raw mut m).cast(), size) != 0;
            memory += usize::from(ok);
            private += usize::from(ok && m.PrivateWorkingSetSize > 0);
            let mut counters = IO_COUNTERS::default();
            io += usize::from(GetProcessIoCounters(h.0, &mut counters) != 0);
        }
    }
    vec![
        (
            "processes",
            format!("{}, {opened} can be opened", pids.len()),
        ),
        ("with CPU time", times.to_string()),
        (
            "with memory",
            format!("{memory}, {private} with their private part"),
        ),
        ("with disk traffic", io.to_string()),
    ]
}

fn pids() -> Option<Vec<u32>> {
    unsafe {
        let h = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if h == INVALID_HANDLE_VALUE {
            return None;
        }
        let h = Handle(h);
        let mut e = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut pids = Vec::new();
        let mut more = Process32FirstW(h.0, &mut e) != 0;
        while more {
            pids.push(e.th32ProcessID);
            more = Process32NextW(h.0, &mut e) != 0;
        }
        Some(pids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_engine_instance_names_its_process_and_type() {
        let name = "pid_4321_luid_0x00000000_0x0000D3F1_phys_0_eng_3_engtype_VideoDecode";
        assert_eq!(engine(name), Some((4321, "VideoDecode")));
        assert_eq!(
            engine("pid_1_luid_0x0_0x1_phys_0_eng_0_engtype_"),
            Some((1, ""))
        );
        assert_eq!(engine("_Total"), None);
    }

    fn named(values: &[(&str, f64)]) -> Values {
        values.iter().map(|(n, v)| (n.to_string(), *v)).collect()
    }

    /// As this PC's Windows lists them: text order, with totals.
    #[test]
    fn threads_go_by_number() {
        let load = named(&[
            ("0,0", 2.3),
            ("0,1", 104.0),
            ("0,10", 7.0),
            ("0,2", 10.4),
            ("0,_Total", 3.7),
            ("1,0", 50.0),
            ("_Total", 3.7),
        ]);
        let base = named(&[("0,0", 3401.0), ("0,1", 3401.0), ("_Total", 3401.0)]);
        let clock = named(&[("0,0", 100.0), ("_Total", 127.2)]);
        let c = cores(&load, &base, &clock);
        let loads: Vec<_> = c.iter().map(|c| c.load.unwrap()).collect();
        assert_eq!(loads, [2.3, 100.0, 10.4, 7.0, 50.0], "and at most 100 %");
        assert_eq!(c[0].mhz, Some(3401.0));
        assert_eq!(c[1].mhz, None, "its present clock did not come");
        assert_eq!(c[2].mhz, None);
    }

    #[test]
    fn swap_without_a_paging_file_is_zero_and_not_missing() {
        assert_eq!(swap_used(0, None), Some(0));
        assert_eq!(swap_used(1000, Some(25.0)), Some(250));
        assert_eq!(swap_used(1000, None), None);
    }

    fn gpu(vendor: Vendor, integrated: bool, memory: Option<u64>) -> detect::Gpu {
        detect::Gpu {
            vendor,
            vendor_id: 0,
            device_id: 0,
            name: String::new(),
            integrated,
            memory,
        }
    }

    #[test]
    fn the_amd_or_nvidia_card_with_the_most_memory() {
        let all = [
            gpu(Vendor::Amd, true, Some(64)),
            gpu(Vendor::Amd, false, Some(8)),
            gpu(Vendor::Amd, false, Some(16)),
            gpu(Vendor::Nvidia, false, Some(32)),
            gpu(Vendor::Intel, false, Some(48)),
        ];
        assert_eq!(biggest(&all), Some(&all[3]));
        assert_eq!(biggest(&all[..3]), Some(&all[2]));
        assert_eq!(biggest(&all[4..]), None, "not read yet");
        assert_eq!(biggest(&[]), None);
    }

    #[test]
    fn a_gpu_name_as_on_linux() {
        let short = |s| short_gpu_name(s);
        assert_eq!(
            short("AMD Radeon RX 9060 XT").as_deref(),
            Some("Radeon RX 9060 XT")
        );
        assert_eq!(
            short("NVIDIA GeForce RTX 4070").as_deref(),
            Some("GeForce RTX 4070")
        );
        assert_eq!(short(""), None);
    }

    /// An RX 9060 XT at its top memory clock, 46 % busy.
    #[test]
    fn the_gpu_from_its_driver_sensors() {
        let log = PmLog::of(&[
            (1, 0),
            (2, 2518),
            (8, 48),
            (9, 56),
            (14, 0),
            (19, 3),
            (20, 46),
            (21, 40),
            (27, 50),
        ]);
        let mut g = always(&log);
        assert_eq!((g.load, g.edge), (Some(3.0), Some(48.0)));
        assert_eq!(g.core_mhz, Some(0.0), "asleep, not missing");
        assert_eq!((g.mem_mhz, g.junction, g.fan), (None, None, None));
        add_detail(&mut g, &log);
        assert_eq!(g.mem_mhz, Some(2518.0), "already as sold");
        g.mem_peak = peak(g.mem_mhz, Some(128e6));
        assert_eq!(g.mem_peak, Some(322.304e9));
        assert_eq!(g.bandwidth().map(|b| (b / 1e9).round()), Some(148.0));
        assert_eq!((g.junction, g.mem_temp), (Some(50.0), Some(56.0)));
        assert_eq!((g.fan, g.mv), (Some(0.0), Some(40.0)));
        assert_eq!(g.cap_w, None, "the driver does not tell it");
    }

    #[test]
    fn a_card_that_tells_nothing_has_nothing() {
        let log = PmLog::of(&[]);
        let mut g = always(&log);
        add_detail(&mut g, &log);
        assert_eq!(g, Gpu::default());
    }

    /// An RTX 4070 idle, as `nvidia-smi` read it: NVML has no hot spot, memory
    /// temperature or voltage, which stay missing rather than 0.
    #[test]
    fn the_gpu_from_nvml() {
        let r = nvidia::Reading {
            load: Some(2.0),
            core_mhz: Some(210.0),
            temp: Some(43.0),
            mem_mhz: Some(405.0),
            mem_load: Some(40.0),
            vram_used: Some(1640 << 20),
            vram_total: Some(12282 << 20),
            fan_rpm: Some(0.0),
            fan_percent: Some(0.0),
            cap_w: Some(215.0),
            bus_bits: Some(192),
        };
        let g = from_nvml(r);
        assert_eq!(
            (g.load, g.core_mhz, g.edge),
            (Some(2.0), Some(210.0), Some(43.0))
        );
        assert_eq!(
            (g.fan, g.cap_w),
            (Some(0.0), Some(215.0)),
            "stopped, not missing"
        );
        assert_eq!((g.junction, g.mem_temp, g.mv), (None, None, None));
        let held = without_detail(&g);
        assert_eq!((held.load, held.vram_used), (g.load, g.vram_used));
        assert_eq!((held.mem_mhz, held.fan, held.cap_w), (None, None, None));
    }

    /// Readings come every 2 s, a little early or late.
    #[test]
    fn out_of_sight_the_gpu_is_read_every_second_time() {
        let last = (100.0, Gpu::default());
        assert!(held(Some(&last), 102.1).is_some());
        assert!(held(Some(&last), 103.9).is_none());
        assert!(held(Some(&last), 99.0).is_none(), "the clock was set back");
        assert!(held(None, 100.0).is_none());
    }

    /// Runs against the real system, which may be a virtual machine without a
    /// GPU: what is checked is what any Windows has.
    #[test]
    fn the_reader_reads_this_pc() {
        let mut reader = Reader::new();
        let detail = Want {
            detail: true,
            ..Want::default()
        };
        let first = reader.read(1000.0, detail);
        assert_eq!(first.t, 1000);
        assert_eq!((first.cpu.load, first.disk_io), (None, None), "no rates");
        let threads = first.cores.len();
        assert!(threads > 0);
        assert!(first.cores.iter().all(|c| *c == Core::default()));
        let (used, total) = (first.ram.used.unwrap(), first.ram.total.unwrap());
        assert!(0 < used && used < total);
        assert!(first.space.is_some());

        std::thread::sleep(Duration::from_millis(300));
        let s = reader.read(1002.0, detail);
        let ok = |v: f64| (0.0..=100.0).contains(&v);
        assert!(s.cpu.load.is_some_and(ok), "{:?}", s.cpu);
        assert_eq!(s.cores.len(), threads);
        assert!(s.cores.iter().all(|c| c.load.is_none_or(ok)));
        assert!(s.cpu.temp.is_none_or(|t| (1.0..=125.0).contains(&t)));
        assert_eq!(s.gpu.cap_w, None);

        std::thread::sleep(Duration::from_millis(300));
        let s = reader.read(1020.0, Want::default());
        assert_eq!((s.cpu.load, s.disk_io), (None, None), "after a gap");
        assert!(s.cores.is_empty(), "nobody sees them");
        assert_eq!((s.gpu.junction, s.gpu.mem_mhz), (None, None));
    }

    /// Runs against the real system: whatever it lacks, it says so.
    #[test]
    fn every_source_says_something() {
        let text = report();
        for (name, _) in COUNTERS {
            assert!(text.contains(name), "{name} in {text}");
        }
        assert!(text.contains("can be opened"), "{text}");
        assert!(text.contains("RAM"), "{text}");
        println!("{text}"); // `--nocapture` shows it
    }
}
