//! Watts on Windows, without administrator rights or extra drivers.
//!
//! - CPU: the package's RAPL energy counter, which Windows publishes as the
//!   `Energy Meter` performance counter. The same quantity as Linux's
//!   `intel-rapl:0`.
//! - GPU: the board power the AMD driver reports through its own library
//!   (ADL). Other brands read as unknown.
//! - Profile: the power plan, named as `powerprofilesctl` names them.

use crate::meter::Reading;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE, LocalFree};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows_sys::Win32::System::Performance::{
    PDH_HCOUNTER, PDH_HQUERY, PDH_RAW_COUNTER, PdhAddEnglishCounterW, PdhCloseQuery,
    PdhCollectQueryData, PdhGetRawCounterValue, PdhOpenQueryW,
};
use windows_sys::Win32::System::Power::PowerGetActiveScheme;
use windows_sys::core::GUID;

/// An average over more than this hides a sleep or a stall (as on Linux).
const MAX_GAP: Duration = Duration::from_secs(15);

/// Opens each source when first needed, and again after it fails (a GPU
/// driver update, for one).
#[derive(Default)]
pub struct Sensors {
    cpu: Option<Cpu>,
    gpu: Option<Gpu>,
}

impl Sensors {
    /// The CPU's value is its mean since the previous call, so the first call
    /// has none.
    pub fn read(&mut self) -> Reading {
        self.cpu = self.cpu.take().or_else(Cpu::open);
        let cpu_w = match self.cpu.as_mut().map(Cpu::watts) {
            Some(Ok(w)) => w,
            _ => {
                self.cpu = None;
                None
            }
        };
        self.gpu = self.gpu.take().or_else(Gpu::open);
        let gpu_w = self.gpu.as_ref().and_then(Gpu::watts);
        if gpu_w.is_none() {
            self.gpu = None;
        }
        Reading {
            cpu_w,
            gpu_w,
            profile: profile(),
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// A DLL from System32 only, never from the current directory.
fn system_dll(name: &str) -> Option<HMODULE> {
    let h = unsafe {
        LoadLibraryExW(
            wide(name).as_ptr(),
            null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    };
    (!h.is_null()).then_some(h)
}

struct Cpu {
    query: PDH_HQUERY,
    energy: PDH_HCOUNTER,
    time: PDH_HCOUNTER,
    last: Option<(i64, i64, Instant)>,
}

impl Cpu {
    /// The English name works on a Windows in any language.
    fn open() -> Option<Cpu> {
        let mut cpu = Cpu {
            query: null_mut(),
            energy: null_mut(),
            time: null_mut(),
            last: None,
        };
        unsafe {
            if PdhOpenQueryW(null(), 0, &mut cpu.query) != 0 {
                return None;
            }
            for (name, counter) in [("Energy", &mut cpu.energy), ("Time", &mut cpu.time)] {
                let path = wide(&format!(r"\Energy Meter(RAPL_Package0_PKG)\{name}"));
                if PdhAddEnglishCounterW(cpu.query, path.as_ptr(), 0, counter) != 0 {
                    return None;
                }
            }
        }
        Some(cpu)
    }

    /// `Err`: the counter stopped answering. `Ok(None)`: no usable interval.
    fn watts(&mut self) -> Result<Option<f64>, ()> {
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return Err(());
        }
        let (pwh, ms, at) = (raw(self.energy)?, raw(self.time)?, Instant::now());
        let before = self.last.replace((pwh, ms, at));
        Ok(before.and_then(|(pwh0, ms0, at0)| {
            (at - at0 <= MAX_GAP)
                .then(|| mean_watts(pwh - pwh0, ms - ms0))
                .flatten()
        }))
    }
}

impl Drop for Cpu {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

fn raw(counter: PDH_HCOUNTER) -> Result<i64, ()> {
    let mut v: PDH_RAW_COUNTER = unsafe { std::mem::zeroed() };
    let status = unsafe { PdhGetRawCounterValue(counter, null_mut(), &mut v) };
    // 0 and 1 are PDH_CSTATUS_VALID_DATA and _NEW_DATA
    if status == 0 && v.CStatus <= 1 {
        Ok(v.FirstValue)
    } else {
        Err(())
    }
}

/// The counter's units: picowatt-hours and milliseconds. A counter that went
/// backwards was reset.
fn mean_watts(pwh: i64, ms: i64) -> Option<f64> {
    (pwh > 0 && ms > 0).then(|| pwh as f64 * 3.6e-9 / (ms as f64 / 1000.0))
}

type Alloc = unsafe extern "system" fn(i32) -> *mut c_void;
type Create = unsafe extern "system" fn(Alloc, i32, *mut *mut c_void) -> i32;
type Destroy = unsafe extern "system" fn(*mut c_void) -> i32;
type Count = unsafe extern "system" fn(*mut c_void, *mut i32) -> i32;
type Query = unsafe extern "system" fn(*mut c_void, i32, *mut PmLog) -> i32;

/// ADL's `ADLPMLogDataOutput`: per sensor, `[supported, value]`.
#[repr(C)]
struct PmLog {
    size: i32,
    sensors: [[i32; 2]; 256],
}

/// Whole-board power, else the chip's (older cards), in watts.
const POWER_SENSORS: [usize; 2] = [73, 23];

struct Gpu {
    dll: HMODULE,
    ctx: *mut c_void,
    destroy: Destroy,
    query: Query,
    adapter: i32,
}

/// ADL asks for memory only for the lists it returns, and none of the calls
/// here returns one.
unsafe extern "system" fn no_alloc(_: i32) -> *mut c_void {
    null_mut()
}

impl Gpu {
    fn open() -> Option<Gpu> {
        let dll = system_dll("atiadlxx.dll")?;
        let gpu = unsafe { Gpu::start(dll) };
        if gpu.is_none() {
            unsafe { FreeLibrary(dll) };
        }
        gpu
    }

    unsafe fn start(dll: HMODULE) -> Option<Gpu> {
        unsafe {
            let f = |name: &std::ffi::CStr| GetProcAddress(dll, name.as_ptr().cast());
            type Raw = unsafe extern "system" fn() -> isize;
            let create = std::mem::transmute::<Raw, Create>(f(c"ADL2_Main_Control_Create")?);
            let destroy = std::mem::transmute::<Raw, Destroy>(f(c"ADL2_Main_Control_Destroy")?);
            let count = std::mem::transmute::<Raw, Count>(f(c"ADL2_Adapter_NumberOfAdapters_Get")?);
            let query = std::mem::transmute::<Raw, Query>(f(c"ADL2_New_QueryPMLogData_Get")?);

            let mut ctx = null_mut();
            if create(no_alloc, 1, &mut ctx) != 0 {
                return None;
            }
            let mut n = 0;
            count(ctx, &mut n);
            // One card shows up once per display output: the first that
            // answers is enough.
            let found = (0..n).find(|&a| board_watts(query, ctx, a).is_some());
            let Some(adapter) = found else {
                destroy(ctx);
                return None;
            };
            Some(Gpu {
                dll,
                ctx,
                destroy,
                query,
                adapter,
            })
        }
    }

    fn watts(&self) -> Option<f64> {
        unsafe { board_watts(self.query, self.ctx, self.adapter) }
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        unsafe {
            (self.destroy)(self.ctx);
            FreeLibrary(self.dll);
        }
    }
}

unsafe fn board_watts(query: Query, ctx: *mut c_void, adapter: i32) -> Option<f64> {
    let mut log = PmLog {
        size: size_of::<PmLog>() as i32,
        sensors: [[0; 2]; 256],
    };
    if unsafe { query(ctx, adapter, &mut log) } != 0 {
        return None;
    }
    POWER_SENSORS
        .iter()
        .map(|&i| log.sensors[i])
        .find(|s| s[0] != 0)
        .map(|s| f64::from(s[1]))
}

/// Windows 11's power mode (Settings > Power) sits on top of the plan; the
/// plan answers when the mode is the neutral one.
fn profile() -> Option<&'static str> {
    overlay().and_then(profile_name).or_else(|| {
        let mut p: *mut GUID = null_mut();
        if unsafe { PowerGetActiveScheme(null_mut(), &mut p) } != 0 || p.is_null() {
            return None;
        }
        let plan = unsafe { *p }.data1;
        unsafe { LocalFree(p.cast()) };
        profile_name(plan)
    })
}

/// Not in the SDK's headers, so it may be missing.
fn overlay() -> Option<u32> {
    type Raw = unsafe extern "system" fn() -> isize;
    type Get = unsafe extern "system" fn(*mut GUID) -> u32;
    static GET: std::sync::OnceLock<Option<Get>> = std::sync::OnceLock::new();
    let get = (*GET.get_or_init(|| unsafe {
        let dll = system_dll("powrprof.dll")?;
        let f = GetProcAddress(dll, c"PowerGetActualOverlayScheme".as_ptr().cast())?;
        Some(std::mem::transmute::<Raw, Get>(f))
    }))?;
    let mut id = GUID::from_u128(0);
    (unsafe { get(&mut id) } == 0).then_some(id.data1)
}

/// By the first field of Windows' own GUIDs. A custom plan has no name here.
fn profile_name(guid: u32) -> Option<&'static str> {
    match guid {
        0xa1841308 | 0x961cc777 => Some("power-saver"),
        0x381b4222 => Some("balanced"),
        // high performance, ultimate performance, "best performance" mode
        0x8c5e7fda | 0xe9a42b02 | 0xded574b5 => Some("performance"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two consecutive readings taken from a Ryzen 7 5700X.
    #[test]
    fn energy_counter_units() {
        let w = mean_watts(130_090_021_833_333 - 130_038_171_595_833, 2006).unwrap();
        assert!((w - 93.05).abs() < 0.05, "{w}");
        assert_eq!(mean_watts(-5, 2000), None, "a reset is not a reading");
        assert_eq!(mean_watts(5, 0), None);
    }
}
