//! CPU package power, AMD and Intel: the RAPL energy that Windows publishes as
//! the `Energy Meter` performance counter. The same quantity as Linux's
//! `intel-rapl:0`. Every socket is added up.

use super::{Lost, MAX_GAP, Source, wide};
use std::collections::BTreeMap;
use std::ptr::{null, null_mut};
use std::time::Instant;
use windows_sys::Win32::System::Performance::{
    PDH_HCOUNTER, PDH_HQUERY, PDH_RAW_COUNTER_ITEM_W, PdhAddEnglishCounterW, PdhCloseQuery,
    PdhCollectQueryData, PdhGetRawCounterArrayW, PdhOpenQueryW,
};
use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};

/// Per package: (picowatt-hours, milliseconds), both running totals.
type Packages = BTreeMap<String, (i64, i64)>;

pub struct Cpu {
    query: PDH_HQUERY,
    energy: PDH_HCOUNTER,
    time: PDH_HCOUNTER,
    last: Option<(Packages, Instant)>,
}

impl Cpu {
    /// `None` when this PC does not publish package energy. The English name
    /// works on a Windows in any language.
    pub fn open() -> Option<Cpu> {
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
                let path = wide(&format!(r"\Energy Meter(*)\{name}"));
                if PdhAddEnglishCounterW(cpu.query, path.as_ptr(), 0, counter) != 0 {
                    return None;
                }
            }
        }
        cpu.packages().ok().map(|_| cpu)
    }

    fn packages(&self) -> Result<Packages, Lost> {
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return Err(Lost);
        }
        let time = values(self.time)?;
        let out: Packages = values(self.energy)?
            .into_iter()
            .filter(|(name, _)| is_package(name))
            .filter_map(|(name, pwh)| time.get(&name).map(|&ms| (name, (pwh, ms))))
            .collect();
        if out.is_empty() { Err(Lost) } else { Ok(out) }
    }
}

impl Source for Cpu {
    fn watts(&mut self) -> Result<Option<f64>, Lost> {
        let (new, at) = (self.packages()?, Instant::now());
        let w = match &self.last {
            Some((old, then)) if at - *then <= MAX_GAP => mean_watts(old, &new),
            _ => None,
        };
        self.last = Some((new, at));
        Ok(w)
    }
}

impl Drop for Cpu {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

/// `RAPL_Package0_PKG`, not its cores (`..._Core3_CORE`, `..._PP0`) or memory
/// (`..._DRAM`).
fn is_package(instance: &str) -> bool {
    instance.starts_with("RAPL_Package") && instance.ends_with("_PKG")
}

/// `None` if any package went backwards (a reset) or did not advance.
fn mean_watts(old: &Packages, new: &Packages) -> Option<f64> {
    new.iter()
        .map(|(name, &(pwh, ms))| {
            let &(pwh0, ms0) = old.get(name)?;
            let (pwh, ms) = (pwh - pwh0, ms - ms0);
            (pwh > 0 && ms > 0).then(|| pwh as f64 * 3.6e-9 / (ms as f64 / 1000.0))
        })
        .sum()
}

/// A counter's raw value per instance.
fn values(counter: PDH_HCOUNTER) -> Result<BTreeMap<String, i64>, Lost> {
    let (mut bytes, mut n) = (0, 0);
    unsafe {
        PdhGetRawCounterArrayW(counter, &mut bytes, &mut n, null_mut()); // the size
        let mut buf = vec![0u64; (bytes as usize).div_ceil(8)]; // u64: aligned
        let items = buf.as_mut_ptr().cast::<PDH_RAW_COUNTER_ITEM_W>();
        if bytes == 0 || PdhGetRawCounterArrayW(counter, &mut bytes, &mut n, items) != 0 {
            return Err(Lost);
        }
        Ok(std::slice::from_raw_parts(items, n as usize)
            .iter()
            .filter(|i| i.RawValue.CStatus <= 1) // PDH_CSTATUS_VALID_DATA, _NEW_DATA
            .map(|i| {
                let len = (0..).take_while(|&k| *i.szName.add(k) != 0).count();
                let name = std::slice::from_raw_parts(i.szName, len);
                (String::from_utf16_lossy(name), i.RawValue.FirstValue)
            })
            .collect())
    }
}

/// For `aegis --sensors` and the Sensors screen.
pub fn name() -> Option<String> {
    let mut buf = [0u16; 128];
    let mut bytes = size_of_val(&buf) as u32;
    let err = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0").as_ptr(),
            wide("ProcessorNameString").as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if err != 0 {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(name: &str, pwh: i64, ms: i64) -> Packages {
        [(name.to_string(), (pwh, ms))].into()
    }

    /// Two consecutive readings taken from a Ryzen 7 5700X.
    #[test]
    fn energy_counter_units() {
        let old = one("RAPL_Package0_PKG", 130_038_171_595_833, 5_023_771);
        let new = one("RAPL_Package0_PKG", 130_090_021_833_333, 5_025_777);
        let w = mean_watts(&old, &new).unwrap();
        assert!((w - 93.05).abs() < 0.05, "{w}");
        assert_eq!(mean_watts(&new, &old), None, "a reset is not a reading");
        assert_eq!(mean_watts(&new, &new), None);

        // two sockets add up
        let (mut old2, mut new2) = (old, new);
        old2.extend(one("RAPL_Package1_PKG", 0, 0));
        new2.extend(one("RAPL_Package1_PKG", 2_777_777_778, 1000)); // 10 J in 1 s
        let w2 = mean_watts(&old2, &new2).unwrap();
        assert!((w2 - w - 10.0).abs() < 0.01, "{w2}");
    }

    #[test]
    fn only_whole_packages_count() {
        assert!(is_package("RAPL_Package1_PKG"));
        for other in [
            "RAPL_Package0_Core0_CORE",
            "RAPL_Package0_PP0",
            "RAPL_Package0_DRAM",
            "_Total",
        ] {
            assert!(!is_package(other), "{other}");
        }
    }
}
