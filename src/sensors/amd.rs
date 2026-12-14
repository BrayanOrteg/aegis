//! AMD GPUs through ADL (`atiadlxx.dll`, installed by the driver). Layouts and
//! numbers from GPUOpen's display-library headers.

use super::{Dll, Lost, Source};
use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr::null_mut;

type Ctx = *mut c_void;
type Alloc = unsafe extern "system" fn(c_int) -> *mut c_void;
type Create = unsafe extern "C" fn(Alloc, c_int, *mut Ctx) -> c_int;
type Destroy = unsafe extern "C" fn(Ctx) -> c_int;
type Count = unsafe extern "C" fn(Ctx, *mut c_int) -> c_int;
type Infos = unsafe extern "C" fn(Ctx, *mut AdapterInfo, c_int) -> c_int;
type PmLogGet = unsafe extern "C" fn(Ctx, c_int, *mut PmLog) -> c_int;
type VramUsage = unsafe extern "C" fn(Ctx, c_int, *mut c_int) -> c_int;
type Od6Power = unsafe extern "C" fn(Ctx, c_int, c_int, *mut c_int) -> c_int;
type MemoryInfo = unsafe extern "C" fn(Ctx, c_int, *mut Memory) -> c_int;
type TopClocks = unsafe extern "C" fn(Ctx, c_int, *mut c_int, *mut c_int) -> c_int;

#[repr(C)]
#[derive(Clone, Copy)]
struct AdapterInfo {
    size: c_int,
    index: c_int,
    udid: [c_char; 256],
    bus: c_int,
    device: c_int,
    function: c_int,
    vendor: c_int,
    name: [c_char; 256],
    display: [c_char; 256],
    present: c_int,
    exist: c_int,
    driver_path: [c_char; 256],
    driver_path_ext: [c_char; 256],
    pnp: [c_char; 256],
    os_display: c_int,
}

/// `ADLMemoryInfo2`.
#[repr(C)]
struct Memory {
    size: i64,
    kind: [c_char; 256],
    /// At its top clock, in MB/s.
    bandwidth: i64,
    hyper: i64,
    invisible: i64,
    visible: i64,
}

/// `ADLPMLogDataOutput`: per sensor, `[supported, value]`.
#[repr(C)]
pub struct PmLog {
    size: c_int,
    sensors: [[c_int; 2]; 256],
}

impl PmLog {
    /// Sensor `i` (`ADL_PMLOG_*`), if the card has it.
    pub fn get(&self, i: usize) -> Option<f64> {
        let [supported, value] = *self.sensors.get(i)?;
        (supported != 0).then(|| f64::from(value))
    }

    /// Made up, for the tests: `(number, value)` of the sensors it has.
    #[cfg(test)]
    pub fn of(sensors: &[(usize, i32)]) -> PmLog {
        let mut log = PmLog {
            size: 0,
            sensors: [[0; 2]; 256],
        };
        for &(i, value) in sensors {
            log.sensors[i] = [1, value];
        }
        log
    }
}

/// `ADL_PMLOG_BOARD_POWER`, else `ADL_PMLOG_ASIC_POWER` (the chip alone), in
/// watts.
const POWER_SENSORS: [usize; 2] = [73, 23];

pub struct Amd {
    ctx: Ctx,
    destroy: Destroy,
    pmlog: Option<PmLogGet>,
    od6: Option<Od6Power>,
    vram: Option<VramUsage>,
    memory: Option<MemoryInfo>,
    top_clocks: Option<TopClocks>,
    /// ADL's index of each discrete GPU.
    gpus: Vec<c_int>,
    _dll: Dll, // unloaded after `drop` used it
}

pub struct Card {
    /// `(number, value)` of every sensor it has.
    pub sensors: Vec<(usize, i32)>,
    /// Memory in use.
    pub vram_mb: Option<i32>,
    /// Its kind (`GDDR6`) and what it moves at its top clock, in MB/s.
    pub memory: Option<(String, i64)>,
    /// That top clock.
    pub top_memory_mhz: Option<i32>,
}

/// ADL asks for memory only for the lists it allocates itself, and none of the
/// calls here returns one.
unsafe extern "system" fn no_alloc(_: c_int) -> *mut c_void {
    null_mut()
}

impl Amd {
    /// `ids`: the PCI device ids to read.
    pub fn open(ids: &[u32]) -> Option<Amd> {
        Amd::with(Dll::system("atiadlxx.dll")?, ids)
    }

    pub fn with(dll: Dll, ids: &[u32]) -> Option<Amd> {
        unsafe {
            let create: Create = dll.get(c"ADL2_Main_Control_Create")?;
            let count: Count = dll.get(c"ADL2_Adapter_NumberOfAdapters_Get")?;
            let infos: Infos = dll.get(c"ADL2_Adapter_AdapterInfo_Get")?;
            let mut amd = Amd {
                ctx: null_mut(),
                destroy: dll.get(c"ADL2_Main_Control_Destroy")?,
                pmlog: dll.get(c"ADL2_New_QueryPMLogData_Get"),
                od6: dll.get(c"ADL2_Overdrive6_CurrentPower_Get"),
                vram: dll.get(c"ADL2_Adapter_DedicatedVRAMUsage_Get"),
                memory: dll.get(c"ADL2_Adapter_MemoryInfo2_Get"),
                top_clocks: dll.get(c"ADL2_Adapter_ObservedClockInfo_Get"),
                gpus: Vec::new(),
                _dll: dll,
            };
            if create(no_alloc, 1, &mut amd.ctx) != 0 {
                return None;
            }
            let mut n = 0;
            if count(amd.ctx, &mut n) != 0 || n <= 0 {
                return None;
            }
            let mut list = vec![std::mem::zeroed::<AdapterInfo>(); n as usize];
            let bytes = size_of_val(&list[..]) as c_int;
            if infos(amd.ctx, list.as_mut_ptr(), bytes) != 0 {
                return None;
            }
            // One card shows up once per display output.
            let mut seen = Vec::new();
            for a in &list {
                let at = (a.bus, a.device, a.function);
                let id = device_id(&CStr::from_ptr(a.pnp.as_ptr()).to_string_lossy());
                if id.is_some_and(|id| ids.contains(&id)) && !seen.contains(&at) {
                    seen.push(at);
                    amd.gpus.push(a.index);
                }
            }
            (!amd.gpus.is_empty() && amd.total().is_some()).then_some(amd)
        }
    }

    fn total(&self) -> Option<f64> {
        self.gpus.iter().map(|&g| self.one(g)).sum()
    }

    fn one(&self, gpu: c_int) -> Option<f64> {
        self.sensor_watts(gpu).or_else(|| {
            // Cards from before the sensor log (Polaris and older): 1/256 W.
            let mut v = 0;
            (unsafe { self.od6?(self.ctx, gpu, 0, &mut v) } == 0).then(|| f64::from(v) / 256.0)
        })
    }

    /// The sensors of the first card, all in one question.
    pub fn sensors(&self) -> Option<PmLog> {
        self.log(*self.gpus.first()?)
    }

    /// The first card's memory in use, in bytes.
    pub fn vram_used(&self) -> Option<u64> {
        let mb = self.vram_mb(*self.gpus.first()?)?;
        Some(u64::try_from(mb).ok()? << 20)
    }

    /// What the first card's memory can move in a second for each MHz of the
    /// clock its sensor tells, in bytes.
    pub fn bytes_per_mhz(&self) -> Option<f64> {
        let gpu = *self.gpus.first()?;
        bytes_per_mhz(self.memory(gpu)?.1, self.top_memory_mhz(gpu)?)
    }

    fn top_memory_mhz(&self, gpu: c_int) -> Option<i32> {
        let (mut core, mut memory) = (0, 0);
        let err = unsafe { self.top_clocks?(self.ctx, gpu, &mut core, &mut memory) };
        (err == 0).then_some(memory)
    }

    /// Everything each card says, for `aegis --sensors`.
    pub fn everything(&self) -> Vec<Card> {
        self.gpus
            .iter()
            .map(|&gpu| {
                let sensors = self.log(gpu).map_or_else(Vec::new, |log| {
                    let all = log.sensors.iter().enumerate();
                    all.filter(|(_, s)| s[0] != 0)
                        .map(|(i, s)| (i, s[1]))
                        .collect()
                });
                Card {
                    sensors,
                    vram_mb: self.vram_mb(gpu),
                    memory: self.memory(gpu),
                    top_memory_mhz: self.top_memory_mhz(gpu),
                }
            })
            .collect()
    }

    fn memory(&self, gpu: c_int) -> Option<(String, i64)> {
        let mut m: Memory = unsafe { std::mem::zeroed() };
        if unsafe { self.memory?(self.ctx, gpu, &mut m) } != 0 {
            return None;
        }
        let kind = unsafe { CStr::from_ptr(m.kind.as_ptr()) };
        Some((kind.to_string_lossy().into_owned(), m.bandwidth))
    }

    fn vram_mb(&self, gpu: c_int) -> Option<i32> {
        let mut mb = 0;
        (unsafe { self.vram?(self.ctx, gpu, &mut mb) } == 0).then_some(mb)
    }

    fn log(&self, gpu: c_int) -> Option<PmLog> {
        let mut log = PmLog {
            size: size_of::<PmLog>() as c_int,
            sensors: [[0; 2]; 256],
        };
        (unsafe { self.pmlog?(self.ctx, gpu, &mut log) } == 0).then_some(log)
    }

    fn sensor_watts(&self, gpu: c_int) -> Option<f64> {
        let log = self.log(gpu)?;
        POWER_SENSORS
            .iter()
            .map(|&i| log.sensors[i])
            .find(|s| s[0] != 0)
            .map(|s| f64::from(s[1]))
    }
}

impl Source for Amd {
    fn watts(&mut self) -> Result<Option<f64>, Lost> {
        self.total().map(Some).ok_or(Lost)
    }
}

impl Drop for Amd {
    fn drop(&mut self) {
        if !self.ctx.is_null() {
            unsafe { (self.destroy)(self.ctx) };
        }
    }
}

/// `mb_s`: what the memory moves at `top_mhz`.
fn bytes_per_mhz(mb_s: i64, top_mhz: i32) -> Option<f64> {
    (mb_s > 0 && top_mhz > 0).then(|| mb_s as f64 * 1e6 / f64::from(top_mhz))
}

/// `PCI\VEN_1002&DEV_7590&SUBSYS_...` → `0x7590`
fn device_id(pnp: &str) -> Option<u32> {
    let (_, rest) = pnp.split_once("DEV_")?;
    u32::from_str_radix(rest.get(..4)?, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_id_from_windows_name() {
        let pnp = r"PCI\VEN_1002&DEV_7590&SUBSYS_A4931DA2&REV_C0\6&2C06CC76&0&00000019";
        assert_eq!(device_id(pnp), Some(0x7590));
        assert_eq!(device_id(""), None);
        assert_eq!(device_id("DEV_7"), None);
    }

    #[test]
    fn a_sensor_the_card_lacks_is_not_a_zero() {
        let log = PmLog::of(&[(1, 0), (8, 48)]); // asleep: a real 0
        assert_eq!(log.get(1), Some(0.0));
        assert_eq!(log.get(8), Some(48.0));
        assert_eq!(log.get(19), None);
        assert_eq!(log.get(256), None);
    }

    /// What an RX 9060 XT answered: GDDR6 on 128 bits moves 128 bytes per
    /// tick of the clock it is sold at.
    #[test]
    fn memory_speed_for_each_mhz() {
        assert_eq!(bytes_per_mhz(322_304, 2518), Some(128e6));
        assert_eq!(bytes_per_mhz(322_304, 0), None);
        assert_eq!(bytes_per_mhz(0, 2518), None);
    }
}
