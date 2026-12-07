//! NVIDIA GPUs through NVML (`nvml.dll`, installed by the driver): the same
//! source as `nvidia-smi`. Signatures from NVIDIA's `nvml.h`.

use super::{Dll, Lost, Source};
use std::ffi::{c_int, c_uint, c_void};
use std::ptr::null_mut;

type Device = *mut c_void;
type Plain = unsafe extern "C" fn() -> c_int;
type Count = unsafe extern "C" fn(*mut c_uint) -> c_int;
type Handle = unsafe extern "C" fn(c_uint, *mut Device) -> c_int;
type Power = unsafe extern "C" fn(Device, *mut c_uint) -> c_int;

pub struct Nvidia {
    shutdown: Plain,
    power: Power,
    gpus: Vec<Device>,
    _dll: Dll, // unloaded after `drop` used it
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
            .map(|&gpu| {
                let mut mw = 0;
                (unsafe { (self.power)(gpu, &mut mw) } == 0).then(|| f64::from(mw) / 1000.0)
            })
            .sum()
    }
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
