//! NVIDIA GPUs through NVML (`nvml.dll`, installed by the driver): the same
//! source as `nvidia-smi`. Signatures and layouts from NVIDIA's `nvml.h`.
//!
//! The power meter reads only the watts of every card. Sensors reads the
//! rest of one card: NVML has no core voltage, no hot spot and, on a GeForce,
//! no memory temperature, so those stay missing.

use super::{Dll, Lost, Source};
use std::ffi::{c_int, c_uint, c_void};
use std::mem::size_of;
use std::ptr::null_mut;

type Device = *mut c_void;
type Plain = unsafe extern "C" fn() -> c_int;
type Count = unsafe extern "C" fn(*mut c_uint) -> c_int;
type Handle = unsafe extern "C" fn(c_uint, *mut Device) -> c_int;
/// Every call that answers one unsigned number.
type Number = unsafe extern "C" fn(Device, *mut c_uint) -> c_int;
/// A clock or a temperature, by the kind asked for.
type OfKind = unsafe extern "C" fn(Device, c_int, *mut c_uint) -> c_int;
type Utilization = unsafe extern "C" fn(Device, *mut Rates) -> c_int;
type MemoryV2 = unsafe extern "C" fn(Device, *mut Memory2) -> c_int;
type MemoryV1 = unsafe extern "C" fn(Device, *mut Memory1) -> c_int;
type FanRpm = unsafe extern "C" fn(Device, *mut FanSpeed) -> c_int;
type Pci = unsafe extern "C" fn(Device, *mut PciInfo) -> c_int;

/// `nvmlClockType_t`
const CLOCK_GRAPHICS: c_int = 0;
const CLOCK_MEMORY: c_int = 2;
/// `NVML_TEMPERATURE_GPU`
const TEMPERATURE_GPU: c_int = 0;

/// `nvmlUtilization_t`: how much of the last moment the chip, and its memory,
/// were busy, in %.
#[repr(C)]
#[derive(Default)]
struct Rates {
    gpu: c_uint,
    memory: c_uint,
}

/// `nvmlMemory_v2_t`: `used` leaves out what the driver reserves, as Task
/// Manager does.
#[repr(C)]
#[derive(Default)]
struct Memory2 {
    version: c_uint,
    total: u64,
    reserved: u64,
    free: u64,
    used: u64,
}

/// `nvmlMemory_t`, for drivers without the other.
#[repr(C)]
#[derive(Default)]
struct Memory1 {
    total: u64,
    free: u64,
    used: u64,
}

/// `nvmlFanSpeedInfo_v1_t`
#[repr(C)]
#[derive(Default)]
struct FanSpeed {
    version: c_uint,
    fan: c_uint,
    speed: c_uint,
}

/// `nvmlPciInfo_t`
#[repr(C)]
struct PciInfo {
    bus_id_legacy: [u8; 16],
    domain: c_uint,
    bus: c_uint,
    device: c_uint,
    /// The device id in the high 16 bits, the vendor's in the low ones.
    pci_device_id: c_uint,
    pci_subsystem_id: c_uint,
    bus_id: [u8; 32],
}

/// `NVML_STRUCT_VERSION`: a versioned struct tells its size and version.
const fn version<T>(v: c_uint) -> c_uint {
    size_of::<T>() as c_uint | (v << 24)
}

pub struct Nvidia {
    shutdown: Plain,
    power: Number,
    utilization: Option<Utilization>,
    clock: Option<OfKind>,
    temperature: Option<OfKind>,
    memory2: Option<MemoryV2>,
    memory1: Option<MemoryV1>,
    fan_rpm: Option<FanRpm>,
    fan_percent: Option<Number>,
    limit: Option<Number>,
    bus_width: Option<Number>,
    pci: Option<Pci>,
    gpus: Vec<Device>,
    _dll: Dll, // unloaded after `drop` used it
}

/// What one card said. Each value is missing where NVML did not answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    /// %
    pub load: Option<f64>,
    pub core_mhz: Option<f64>,
    pub temp: Option<f64>,
    /// As NVML gives it: half the data rate of a pin (10501 for 21 Gbps).
    pub mem_mhz: Option<f64>,
    /// How much of the time the memory was moving data, in %.
    pub mem_load: Option<f64>,
    /// Bytes.
    pub vram_used: Option<u64>,
    pub vram_total: Option<u64>,
    pub fan_rpm: Option<f64>,
    /// What the driver asks of the fan, in %: for `aegis --sensors`.
    pub fan_percent: Option<f64>,
    /// The power limit in force, in watts.
    pub cap_w: Option<f64>,
    /// The width of the memory bus, in bits.
    pub bus_bits: Option<u32>,
}

impl Reading {
    /// What the memory can move in a second for each MHz of `mem_mhz`, in
    /// bytes: NVML's memory clock is half the data rate of each pin, on GDDR6,
    /// GDDR6X and GDDR7 alike.
    pub fn bytes_per_mhz(&self) -> Option<f64> {
        Some(f64::from(self.bus_bits?) / 8.0 * 2.0 * 1e6)
    }
}

impl Nvidia {
    pub fn open() -> Option<Nvidia> {
        Nvidia::with(Dll::system("nvml.dll")?)
    }

    pub fn with(dll: Dll) -> Option<Nvidia> {
        unsafe {
            let init: Plain = dll.get(c"nvmlInit_v2")?;
            let count: Count = dll.get(c"nvmlDeviceGetCount_v2")?;
            let handle: Handle = dll.get(c"nvmlDeviceGetHandleByIndex_v2")?;
            let shutdown = dll.get(c"nvmlShutdown")?;
            let power = dll.get(c"nvmlDeviceGetPowerUsage")?;
            if init() != 0 {
                return None; // the library is there, the card or driver is not
            }
            let mut nv = Nvidia {
                shutdown,
                power,
                utilization: dll.get(c"nvmlDeviceGetUtilizationRates"),
                clock: dll.get(c"nvmlDeviceGetClockInfo"),
                temperature: dll.get(c"nvmlDeviceGetTemperature"),
                memory2: dll.get(c"nvmlDeviceGetMemoryInfo_v2"),
                memory1: dll.get(c"nvmlDeviceGetMemoryInfo"),
                fan_rpm: dll.get(c"nvmlDeviceGetFanSpeedRPM"),
                fan_percent: dll.get(c"nvmlDeviceGetFanSpeed"),
                limit: dll.get(c"nvmlDeviceGetEnforcedPowerLimit"),
                bus_width: dll.get(c"nvmlDeviceGetMemoryBusWidth"),
                pci: dll.get(c"nvmlDeviceGetPciInfo_v3"),
                gpus: Vec::new(),
                _dll: dll,
            };
            let mut n = 0;
            if count(&mut n) != 0 {
                return None;
            }
            for i in 0..n {
                let mut gpu = null_mut();
                if handle(i, &mut gpu) != 0 {
                    return None;
                }
                nv.gpus.push(gpu);
            }
            (!nv.gpus.is_empty() && nv.total().is_some()).then_some(nv)
        }
    }

    /// Whole-board power, which NVML gives in milliwatts.
    fn total(&self) -> Option<f64> {
        self.gpus
            .iter()
            .map(|&gpu| number(Some(self.power), gpu).map(|mw| f64::from(mw) / 1000.0))
            .sum()
    }

    /// How many cards NVML sees.
    pub fn count(&self) -> usize {
        self.gpus.len()
    }

    /// NVML's number for the card with this PCI device id.
    pub fn find(&self, device_id: u32) -> Option<usize> {
        let pci = self.pci?;
        self.gpus.iter().position(|&gpu| {
            // SAFETY: plain old data, which zeroes are valid for.
            let mut info: PciInfo = unsafe { std::mem::zeroed() };
            // SAFETY: `info` outlives the call and has NVML's layout.
            unsafe { pci(gpu, &mut info) == 0 && info.pci_device_id >> 16 == device_id }
        })
    }

    /// The card's values; with `detail`, also those only Sensors shows.
    /// `None` when it stopped answering altogether.
    pub fn read(&self, gpu: usize, detail: bool) -> Option<Reading> {
        let dev = *self.gpus.get(gpu)?;
        let rates = self.rates(dev);
        let mut r = Reading {
            load: rates.as_ref().map(|r| f64::from(r.gpu)),
            core_mhz: of_kind(self.clock, dev, CLOCK_GRAPHICS).map(f64::from),
            temp: of_kind(self.temperature, dev, TEMPERATURE_GPU).map(f64::from),
            ..Reading::default()
        };
        if r.load.is_none() && r.core_mhz.is_none() && r.temp.is_none() {
            return None;
        }
        (r.vram_used, r.vram_total) = self.vram(dev).unzip();
        if detail {
            r.mem_load = rates.map(|r| f64::from(r.memory));
            r.mem_mhz = of_kind(self.clock, dev, CLOCK_MEMORY).map(f64::from);
            r.fan_rpm = self.fan_rpm(dev);
            r.fan_percent = number(self.fan_percent, dev).map(f64::from);
            r.cap_w = number(self.limit, dev).map(|mw| f64::from(mw) / 1000.0);
            r.bus_bits = number(self.bus_width, dev);
        }
        Some(r)
    }

    fn rates(&self, dev: Device) -> Option<Rates> {
        let mut r = Rates::default();
        // SAFETY: `r` outlives the call and has NVML's layout.
        (unsafe { self.utilization?(dev, &mut r) } == 0).then_some(r)
    }

    /// `(used, total)` in bytes.
    fn vram(&self, dev: Device) -> Option<(u64, u64)> {
        let mut m = Memory2 {
            version: version::<Memory2>(2),
            ..Memory2::default()
        };
        // SAFETY: `m` outlives the call, has NVML's layout and tells its own
        // version.
        if let Some(f) = self.memory2
            && unsafe { f(dev, &mut m) } == 0
        {
            return Some((m.used, m.total));
        }
        let mut m = Memory1::default();
        // SAFETY: as above.
        (unsafe { self.memory1?(dev, &mut m) } == 0).then_some((m.used, m.total))
    }

    /// The first fan: a card's fans turn together.
    fn fan_rpm(&self, dev: Device) -> Option<f64> {
        let mut f = FanSpeed {
            version: version::<FanSpeed>(1),
            ..FanSpeed::default()
        };
        // SAFETY: `f` outlives the call, has NVML's layout and tells its own
        // version.
        (unsafe { self.fan_rpm?(dev, &mut f) } == 0).then(|| f64::from(f.speed))
    }
}

fn number(f: Option<Number>, dev: Device) -> Option<c_uint> {
    let mut v = 0;
    // SAFETY: `v` outlives the call.
    (unsafe { f?(dev, &mut v) } == 0).then_some(v)
}

fn of_kind(f: Option<OfKind>, dev: Device, kind: c_int) -> Option<c_uint> {
    let mut v = 0;
    // SAFETY: `v` outlives the call.
    (unsafe { f?(dev, kind, &mut v) } == 0).then_some(v)
}

impl Source for Nvidia {
    fn watts(&mut self) -> Result<Option<f64>, Lost> {
        self.total().map(Some).ok_or(Lost)
    }
}

impl Drop for Nvidia {
    fn drop(&mut self) {
        unsafe { (self.shutdown)() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_match_nvml_h() {
        // 4 bytes of version, 4 of padding, then four 64-bit counts
        assert_eq!(version::<Memory2>(2), 40 | 2 << 24);
        assert_eq!(version::<FanSpeed>(1), 12 | 1 << 24);
        assert_eq!(size_of::<PciInfo>(), 68);
        assert_eq!(size_of::<Rates>(), 8);
    }

    #[test]
    fn bandwidth_from_the_bus() {
        // RTX 4070: 192 bits, NVML's 10501 MHz for 21 Gbps GDDR6X, 504 GB/s
        let r = Reading {
            bus_bits: Some(192),
            ..Reading::default()
        };
        let peak = r.bytes_per_mhz().unwrap() * 10501.0;
        assert!((peak / 1e9 - 504.0).abs() < 0.1, "{peak}");
    }
}
