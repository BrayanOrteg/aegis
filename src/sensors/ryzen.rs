//! A Ryzen's temperature, as AMD Software (Adrenalin) publishes it, without
//! administrator rights or a driver of aegis's own.
//!
//! The sensor sits behind the SMU, which only a kernel driver reaches. AMD
//! Software installs one (`AMDRyzenMasterDriverV32`, open to administrators
//! only) and a scheduled task, `AMDRyzenMasterSDKTask`, that starts
//! `CPUMetricsServer.exe` elevated at logon. That server reads the CPU with
//! the Ryzen Master Monitoring SDK and leaves the figures in a named file
//! mapping of the session, which its own window reads and any user may open.
//!
//! The layout is AMD's and not published. It was read on a Ryzen 7 5700X
//! with AMD Software 26.20.31.05, under an all-core load of 30 s: the
//! temperature went from 49–61 °C idle to 86 and back, and the clock matched
//! Windows' own (4470 for 4472 MHz). Before 456 are fixed limits. The clock
//! and the voltage are not used: they are read to tell the layout is still
//! this one, as any value out of its range means `None`, never a number that
//! could be another field.

/// The mapping's name, in the session's namespace.
pub const NAME: &str = "954b280e-5529-4492-bab2-bb7a502552f8";

/// Offsets of the `f64`s read, in bytes.
const CLOCK: usize = 456;
const VOLTS: usize = 464;
const TEMP: usize = 472;
/// How much of the mapping is read.
pub const LEN: usize = TEMP + 8;

/// The server writes several times a second while it lives. Bytes that do not
/// change for this long, in seconds, are the last of a server that stopped
/// while someone else kept the mapping open.
const STILL: f64 = 20.0;

/// What one look at the mapping found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Figures {
    /// °C.
    pub temp: f64,
    /// The cores' effective clock, MHz.
    pub mhz: f64,
    /// The cores' voltage, V.
    pub volts: f64,
}

/// The figures in `bytes`, if each one is in its range.
pub fn parse(bytes: &[u8]) -> Option<Figures> {
    let at = |o: usize| Some(f64::from_le_bytes(bytes.get(o..o + 8)?.try_into().ok()?));
    let f = Figures {
        temp: at(TEMP)?,
        mhz: at(CLOCK)?,
        volts: at(VOLTS)?,
    };
    let fits = (1.0..=125.0).contains(&f.temp)
        && (100.0..=10_000.0).contains(&f.mhz)
        && (0.2..=2.5).contains(&f.volts);
    fits.then_some(f)
}

/// Reads the mapping each time it is asked, and forgets it in between: when
/// AMD Software ends, the mapping ends with it.
#[derive(Default)]
pub struct Ryzen {
    /// The last bytes read, and since when they have not changed.
    last: Option<([u8; LEN], f64)>,
}

impl Ryzen {
    /// The temperature at `now`, in Unix seconds.
    pub fn temp(&mut self, now: f64) -> Option<f64> {
        let Some(bytes) = read() else {
            self.last = None;
            return None;
        };
        self.figures(bytes, now).map(|f| f.temp)
    }

    fn figures(&mut self, bytes: [u8; LEN], now: f64) -> Option<Figures> {
        let since = match self.last {
            Some((old, since)) if old[CLOCK..] == bytes[CLOCK..] && now >= since => since,
            _ => now,
        };
        self.last = Some((bytes, since));
        parse(&bytes).filter(|_| now - since < STILL)
    }
}

/// The mapping's first `LEN` bytes, if AMD Software publishes it.
pub fn read() -> Option<[u8; LEN]> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Memory::{
        FILE_MAP_READ, MEMORY_BASIC_INFORMATION, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile,
        VirtualQuery,
    };
    let name = super::wide(NAME);
    // SAFETY: `name` ends in a zero and outlives the call; the handle and
    // the view are closed below, and the view is read only within the size
    // `VirtualQuery` tells.
    unsafe {
        let mapping = OpenFileMappingW(FILE_MAP_READ, 0, name.as_ptr());
        if mapping.is_null() {
            return None;
        }
        let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
        let mut out = None;
        if !view.Value.is_null() {
            let mut info: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
            let size = size_of::<MEMORY_BASIC_INFORMATION>();
            if VirtualQuery(view.Value, &mut info, size) == size && info.RegionSize >= LEN {
                let mut bytes = [0; LEN];
                std::ptr::copy_nonoverlapping(view.Value.cast::<u8>(), bytes.as_mut_ptr(), LEN);
                out = Some(bytes);
            }
            UnmapViewOfFile(view);
        }
        CloseHandle(mapping);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(temp: f64, mhz: f64, volts: f64) -> [u8; LEN] {
        let mut b = [0; LEN];
        b[TEMP..TEMP + 8].copy_from_slice(&temp.to_le_bytes());
        b[CLOCK..CLOCK + 8].copy_from_slice(&mhz.to_le_bytes());
        b[VOLTS..VOLTS + 8].copy_from_slice(&volts.to_le_bytes());
        b
    }

    /// Figures taken from the 5700X, idle and under load.
    #[test]
    fn it_reads_what_amd_software_wrote() {
        let f = parse(&bytes(58.525, 2432.736, 1.199)).unwrap();
        assert_eq!((f.temp, f.mhz, f.volts), (58.525, 2432.736, 1.199));
        assert_eq!(parse(&bytes(86.05, 4470.0, 1.265)).unwrap().temp, 86.05);
    }

    /// Another layout puts other fields there: a limit, a power, zeros.
    #[test]
    fn a_figure_out_of_its_range_is_no_figure() {
        assert_eq!(parse(&[0; LEN]), None, "nothing written yet");
        assert_eq!(parse(&bytes(395.0, 2432.0, 1.2)), None, "a current limit");
        assert_eq!(
            parse(&bytes(58.0, 1.2, 2432.0)),
            None,
            "clock and volts swapped"
        );
        assert_eq!(parse(&bytes(f64::NAN, 2432.0, 1.2)), None);
        assert_eq!(
            parse(&bytes(58.0, 2432.0, 1.2)[..LEN - 1]),
            None,
            "too short"
        );
    }

    #[test]
    fn bytes_that_stop_changing_are_a_server_that_ended() {
        let mut r = Ryzen::default();
        let (a, b) = (bytes(58.0, 2400.0, 1.2), bytes(59.0, 2500.0, 1.1));
        assert_eq!(r.figures(a, 100.0).unwrap().temp, 58.0);
        assert_eq!(r.figures(a, 119.0).unwrap().temp, 58.0, "still fresh");
        assert_eq!(r.figures(a, 120.0), None, "the same for 20 s");
        assert_eq!(r.figures(b, 122.0).unwrap().temp, 59.0, "it moves again");
        assert_eq!(
            r.figures(b, 100.0).unwrap().temp,
            59.0,
            "the clock went back"
        );
    }

    /// On a PC with AMD Software and a Ryzen it reads; anywhere else it is
    /// `None`. Either way, what it gives is in range.
    #[test]
    fn this_pc_answers_or_says_nothing() {
        if let Some(b) = read() {
            eprintln!("AMD Software publishes: {:?}", parse(&b));
        }
        let t = Ryzen::default().temp(1000.0);
        assert!(t.is_none_or(|t| (1.0..=125.0).contains(&t)));
    }
}
