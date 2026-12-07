//! Intel Arc GPUs through Level Zero Sysman (`ze_loader.dll`, installed by the
//! driver). Layouts from oneAPI's `ze_api.h` and `zes_api.h`.

use super::{Dll, Lost, MAX_GAP, Source};
use std::ffi::{c_int, c_void};
use std::ptr::null_mut;
use std::time::Instant;

type Handle = *mut c_void;
type Init = unsafe extern "C" fn(u32) -> c_int;
type Drivers = unsafe extern "C" fn(*mut u32, *mut Handle) -> c_int;
/// A driver's devices, or a device's power domains.
type Children = unsafe extern "C" fn(Handle, *mut u32, *mut Handle) -> c_int;
type GetProperties = unsafe extern "C" fn(Handle, *mut Properties) -> c_int;
type GetEnergy = unsafe extern "C" fn(Handle, *mut Energy) -> c_int;

/// The start of `zes_device_properties_t`, with room for the rest of it.
#[repr(C)]
struct Properties {
    stype: u32,
    next: *mut c_void,
    core_stype: u32,
    core_next: *mut c_void,
    kind: u32,
    vendor_id: u32,
    device_id: u32,
    rest: [u64; 512],
}

/// `zes_power_energy_counter_t`: microjoules and microseconds, running totals.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Energy {
    uj: u64,
    us: u64,
}

pub struct Intel {
    energy: GetEnergy,
    /// Each GPU's power domains: whole card, package, chip...
    gpus: Vec<Vec<Handle>>,
    last: Option<(Vec<Vec<Energy>>, Instant)>,
    _dll: Dll,
}

impl Intel {
    /// `ids`: the PCI device ids to read.
    pub fn open(ids: &[u32]) -> Option<Intel> {
        Intel::with(Dll::system("ze_loader.dll")?, ids)
    }

    pub fn with(dll: Dll, ids: &[u32]) -> Option<Intel> {
        unsafe {
            let init: Init = dll.get(c"zesInit")?;
            let drivers: Drivers = dll.get(c"zesDriverGet")?;
            let devices: Children = dll.get(c"zesDeviceGet")?;
            let properties: GetProperties = dll.get(c"zesDeviceGetProperties")?;
            let domains: Children = dll.get(c"zesDeviceEnumPowerDomains")?;
            let energy = dll.get(c"zesPowerGetEnergyCounter")?;
            if init(0) != 0 {
                return None;
            }
            let mut gpus = Vec::new();
            for driver in list(|n, out| drivers(n, out))? {
                for device in list(|n, out| devices(driver, n, out))? {
                    let mut p: Properties = std::mem::zeroed();
                    p.stype = 1; // ZES_STRUCTURE_TYPE_DEVICE_PROPERTIES
                    p.core_stype = 3; // ZE_STRUCTURE_TYPE_DEVICE_PROPERTIES
                    if properties(device, &mut p) == 0 && ids.contains(&p.device_id) {
                        gpus.push(list(|n, out| domains(device, n, out))?);
                    }
                }
            }
            let intel = Intel {
                energy,
                gpus,
                last: None,
                _dll: dll,
            };
            (!intel.gpus.is_empty() && intel.counters().is_some()).then_some(intel)
        }
    }

    /// A domain that does not answer reads as zeros, and so never as power;
    /// a GPU where none does is lost.
    fn counters(&self) -> Option<Vec<Vec<Energy>>> {
        let read = |&domain: &Handle| {
            let mut e = Energy::default();
            (unsafe { (self.energy)(domain, &mut e) } == 0).then_some(e)
        };
        self.gpus
            .iter()
            .map(|domains| {
                let all: Vec<_> = domains.iter().map(read).collect();
                all.iter()
                    .any(Option::is_some)
                    .then(|| all.into_iter().map(Option::unwrap_or_default).collect())
            })
            .collect()
    }
}

impl Source for Intel {
    fn watts(&mut self) -> Result<Option<f64>, Lost> {
        let (new, at) = (self.counters().ok_or(Lost)?, Instant::now());
        let w = match &self.last {
            Some((old, then)) if at - *then <= MAX_GAP => old
                .iter()
                .zip(&new)
                .map(|(old, new)| gpu_watts(old, new))
                .sum(),
            _ => None,
        };
        self.last = Some((new, at));
        Ok(w)
    }
}

/// The domains nest (the card holds the package, which holds the chip), so the
/// largest is the most complete one; adding them would count twice.
fn gpu_watts(old: &[Energy], new: &[Energy]) -> Option<f64> {
    old.iter()
        .zip(new)
        .filter(|(a, _)| a.us > 0)
        .filter_map(|(a, b)| {
            let (uj, us) = (b.uj.checked_sub(a.uj)?, b.us.checked_sub(a.us)?);
            (us > 0).then(|| uj as f64 / us as f64)
        })
        .reduce(f64::max)
}

/// Level Zero's way to return a list: first its length, then the items.
fn list(get: impl Fn(*mut u32, *mut Handle) -> c_int) -> Option<Vec<Handle>> {
    let mut n = 0;
    if get(&mut n, null_mut()) != 0 {
        return None;
    }
    let mut out = vec![null_mut(); n as usize];
    if n > 0 && get(&mut n, out.as_mut_ptr()) != 0 {
        return None;
    }
    out.truncate(n as usize);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_widest_domain_wins() {
        let e = |uj, us| Energy { uj, us };
        let old = [e(1_000, 10), e(5_000, 10), e(0, 0)];
        let new = [e(40_001_000, 1_000_010), e(60_005_000, 1_000_010), e(9, 9)];
        assert_eq!(gpu_watts(&old, &new), Some(60.0));
        assert_eq!(gpu_watts(&new, &old), None, "a reset is not a reading");
    }
}
