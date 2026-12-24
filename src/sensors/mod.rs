//! Watts on Windows, without administrator rights or extra drivers.
//!
//! Windows says which GPUs there are (`detect`), and each brand is read
//! through the library its own driver installs:
//!
//! | | source |
//! |---|---|
//! | CPU (AMD, Intel) | RAPL package energy, published by Windows (`cpu`) |
//! | AMD GPU | ADL (`amd`) |
//! | NVIDIA GPU | NVML (`nvidia`) |
//! | Intel GPU | Level Zero Sysman (`intel`) |
//!
//! Only discrete GPUs are read: an integrated one is inside the CPU package
//! and already counted there. So without a discrete GPU the GPU's share is a
//! true 0 W. With several, it is their sum, and unknown if any cannot be read:
//! a partial sum would be a lie.

pub mod amd;
pub mod cpu;
pub mod detect;
pub mod intel;
pub mod nvidia;
mod profile;
pub mod ryzen;

use crate::meter::Reading;
use detect::{Gpu, Vendor};
use std::ffi::CStr;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};

/// How often to look for new hardware, and to retry what failed (a driver
/// update, an external GPU).
const RESCAN: Duration = Duration::from_secs(60);

/// An average over more than this hides a sleep or a stall (as on Linux).
const MAX_GAP: Duration = Duration::from_secs(15);

/// The source stopped answering and must be opened again.
#[derive(Debug)]
pub struct Lost;

pub trait Source {
    /// `Ok(None)`: working, but no value yet (an energy counter needs two
    /// readings).
    fn watts(&mut self) -> Result<Option<f64>, Lost>;
}

type Slot = Option<Box<dyn Source>>;

#[derive(Default)]
pub struct Sensors {
    cpu: Slot,
    /// `None`: Windows could not say.
    found: Option<Vec<Gpu>>,
    /// One per brand that has a discrete GPU here.
    gpus: Vec<(Vendor, Slot)>,
    scanned: Option<Instant>,
}

impl Sensors {
    /// Energy counters give their mean since the previous call, so the first
    /// call has no CPU value.
    pub fn read(&mut self) -> Reading {
        if self.scanned.is_none_or(|t| t.elapsed() >= RESCAN) {
            self.scanned = Some(Instant::now());
            self.scan();
        }
        let cpu_w = watts(&mut self.cpu);
        // Read every one, even after a miss: their counters need the cadence.
        let each: Vec<Option<f64>> = self.gpus.iter_mut().map(|(_, s)| watts(s)).collect();
        Reading {
            cpu_w,
            gpu_w: self.found.as_ref().and_then(|_| sum(&each)),
            profile: profile::current(),
        }
    }

    fn scan(&mut self) {
        if self.cpu.is_none() {
            self.cpu = cpu::Cpu::open().map(|c| Box::new(c) as _);
        }
        let found = detect::gpus();
        if found != self.found {
            let all = found.as_deref().unwrap_or_default();
            self.gpus = [Vendor::Amd, Vendor::Nvidia, Vendor::Intel]
                .into_iter()
                .filter(|&v| !detect::discrete(all, v).is_empty())
                .map(|v| (v, None))
                .collect();
            self.found = found;
        }
        let all = self.found.as_deref().unwrap_or_default();
        for (vendor, slot) in self.gpus.iter_mut().filter(|(_, s)| s.is_none()) {
            let ids = detect::discrete(all, *vendor);
            *slot = match vendor {
                Vendor::Amd => amd::Amd::open(&ids).map(|s| Box::new(s) as _),
                Vendor::Nvidia => nvidia::Nvidia::open().map(|s| Box::new(s) as _),
                Vendor::Intel => intel::Intel::open(&ids).map(|s| Box::new(s) as _),
                Vendor::Other => None,
            };
        }
    }

    /// `aegis --sensors`: what is in this PC and what can be read, for when a
    /// value is missing (and for bug reports).
    pub fn report() -> String {
        let mut s = Sensors::default();
        s.read();
        std::thread::sleep(Duration::from_secs(2));
        let r = s.read();
        let show = |w: Option<f64>| w.map_or("cannot be read".into(), |w| format!("{w:.1} W"));
        let name = cpu::name().unwrap_or("unknown CPU".into());
        let mut out = format!("CPU      {}\n         {name}\n", show(r.cpu_w));
        out += &format!("GPU      {}\n", show(r.gpu_w));
        for g in s.found.as_deref().unwrap_or_default() {
            let how = match (g.integrated, g.vendor) {
                (true, _) => "integrated: counted in the CPU",
                (_, Vendor::Other) => "unsupported brand: ignored",
                (_, v) if s.gpus.iter().any(|(x, s)| *x == v && s.is_some()) => "read",
                _ => "its driver does not report power",
            };
            let id = format!("{:04x}:{:04x}", g.vendor_id, g.device_id);
            out += &format!("         {} [{id}] ({how})\n", g.name);
        }
        if s.found.is_none() {
            out += "         Windows did not list the GPUs\n";
        }
        out + &format!("Profile  {}\n", r.profile.unwrap_or("unknown"))
    }
}

/// Reads a source, and drops it when it is lost: the next scan opens it again.
fn watts(slot: &mut Slot) -> Option<f64> {
    match slot.as_mut()?.watts() {
        Ok(w) => w,
        Err(Lost) => {
            *slot = None;
            None
        }
    }
}

/// All or nothing; the sum of no GPUs is 0.
fn sum(each: &[Option<f64>]) -> Option<f64> {
    each.iter().try_fold(0.0, |total, w| w.map(|w| total + w))
}

/// A driver's library, unloaded when dropped.
pub struct Dll(HMODULE);

// A module handle is valid from any thread.
unsafe impl Send for Dll {}
unsafe impl Sync for Dll {}

impl Dll {
    /// From System32 only, never from the current directory.
    pub fn system(name: &str) -> Option<Dll> {
        let h = unsafe {
            LoadLibraryExW(
                wide(name).as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        (!h.is_null()).then_some(Dll(h))
    }

    /// Any library, by full path: to try a brand without its hardware.
    pub fn at(path: &str) -> Option<Dll> {
        let h = unsafe { LoadLibraryExW(wide(path).as_ptr(), std::ptr::null_mut(), 0) };
        (!h.is_null()).then_some(Dll(h))
    }

    /// # Safety
    /// `F` must be the function's real signature, as an `extern fn` type, and
    /// must not be called after the `Dll` is dropped.
    unsafe fn get<F: Copy>(&self, name: &CStr) -> Option<F> {
        const { assert!(size_of::<F>() == size_of::<usize>()) };
        let f = unsafe { GetProcAddress(self.0, name.as_ptr().cast()) }?;
        Some(unsafe { std::mem::transmute_copy(&f) })
    }
}

impl Drop for Dll {
    fn drop(&mut self) {
        unsafe { FreeLibrary(self.0) };
    }
}

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpus_add_up_or_are_unknown() {
        assert_eq!(sum(&[]), Some(0.0), "no discrete GPU");
        assert_eq!(sum(&[Some(40.0), Some(2.5)]), Some(42.5));
        assert_eq!(sum(&[Some(40.0), None]), None);
    }
}
