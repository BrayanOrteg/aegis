//! What Windows can tell about the hardware and the processes, for
//! `aegis --sensors`. Not a reader yet: it asks every source the screens may
//! use and prints what each one answered, so the reader is written from a
//! real PC's output and not from what the documentation promises.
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
//! | CPU load, per thread | `% Processor Utility` (Task Manager's; may pass 100: clamp) | yes |
//! | CPU clock, per thread | `Processor Frequency` × `% Processor Performance` / 100 | yes, up to ~4740 MHz |
//! | CPU temperature | `Thermal Zone Information` | **no**: a desktop board has no ACPI thermal zone (`PDH_NO_DATA`); a Ryzen's own sensor needs a kernel driver and administrator rights. Draw `—` |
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
//! Sensors 40 and 41 are the PCIe link (here 3 and 16: probably gen 4, x16;
//! Windows itself reports 5 and 16, perhaps the card's internal bridge). 38,
//! 39 and 46–49 are SmartShift, always 0 on a desktop. 58 is not named in the
//! headers.

use crate::sensors::amd::Amd;
use crate::sensors::detect::{self, Gpu, Vendor};
use crate::sensors::wide;
use std::collections::BTreeMap;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::time::Duration;
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Performance::{
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhOpenQueryW,
};
use windows_sys::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2,
};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::{
    GetProcessIoCounters, GetProcessTimes, IO_COUNTERS, OpenProcess,
    PROCESS_QUERY_LIMITED_INFORMATION,
};

/// Rates are counted between two readings this far apart.
const APART: Duration = Duration::from_secs(2);
/// The counter exists, but nothing here has it: a desktop's thermal zones.
const PDH_NO_DATA: u32 = 0x8000_07d5;
/// Instances of one counter printed before the rest are only counted.
const SHOWN: usize = 20;

/// `(what it is for, counter)`. The English names work on a Windows in any
/// language.
const COUNTERS: [(&str, &str); 11] = [
    ("CPU load", r"\Processor Information(*)\% Processor Utility"),
    ("CPU time", r"\Processor Information(*)\% Processor Time"),
    (
        "CPU base clock",
        r"\Processor Information(*)\Processor Frequency",
    ),
    (
        "CPU clock, % of base",
        r"\Processor Information(*)\% Processor Performance",
    ),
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

type Values = Vec<(String, f64)>;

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
    for (name, value) in adl(&found) {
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
        let added: Vec<Result<PDH_HCOUNTER, u32>> = paths
            .iter()
            .map(|p| {
                let mut c: PDH_HCOUNTER = null_mut();
                match PdhAddEnglishCounterW(query, wide(p).as_ptr(), 0, &mut c) {
                    0 => Ok(c),
                    err => Err(err),
                }
            })
            .collect();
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
unsafe fn values(counter: PDH_HCOUNTER) -> Result<Values, u32> {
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
            .filter(|i| i.FmtValue.CStatus <= 1) // PDH_CSTATUS_VALID_DATA, _NEW_DATA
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
fn engine(instance: &str) -> Option<(u32, &str)> {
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
    let mut m = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    (unsafe { GlobalMemoryStatusEx(&mut m) } != 0).then(|| {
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
fn adl(found: &[Gpu]) -> Vec<(String, String)> {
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

/// Closes the handle when dropped.
struct Handle(HANDLE);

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
