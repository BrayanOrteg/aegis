//! Free space over time: one row in `space.tsv` per fold (every 10 min).
//!
//! `epoch, volume, total, free, available`, in bytes. `free` counts the blocks
//! reserved for root and `available` does not: used is `total - free`. Rows
//! are only appended, so after a clock correction they may be out of order,
//! and a power cut can leave a short one.

use std::fs::{self, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

struct Space {
    total: u64,
    free: u64,
    available: u64,
}

pub fn record(dir: &Path, now: i64) -> io::Result<()> {
    let (volume, s) = os::system_volume()?;
    fs::create_dir_all(dir)?;
    let mut f = OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .open(dir.join("space.tsv"))?;
    let mut last = *b"\n";
    if f.metadata()?.len() > 0 {
        f.seek(SeekFrom::End(-1))?;
        f.read_exact(&mut last)?;
    }
    let newline = if last == *b"\n" { "" } else { "\n" };
    let row = format!(
        "{newline}{now}\t{volume}\t{}\t{}\t{}\n",
        s.total, s.free, s.available
    );
    f.write_all(row.as_bytes())
}

#[cfg(not(windows))]
mod os {
    use super::Space;

    pub fn system_volume() -> std::io::Result<(String, Space)> {
        let v = rustix::fs::statvfs("/")?;
        let space = Space {
            total: v.f_blocks * v.f_frsize,
            free: v.f_bfree * v.f_frsize,
            available: v.f_bavail * v.f_frsize,
        };
        Ok(("/".into(), space))
    }
}

#[cfg(windows)]
mod os {
    use super::Space;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    pub fn system_volume() -> std::io::Result<(String, Space)> {
        let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()) + "\\";
        let wide: Vec<u16> = drive.encode_utf16().chain([0]).collect();
        let (mut available, mut total, mut free) = (0u64, 0u64, 0u64);
        // SAFETY: `wide` ends in NUL and the three outputs outlive the call.
        let ok =
            unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut available, &mut total, &mut free) };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        let space = Space {
            total,
            free,
            available,
        };
        Ok((drive, space))
    }
}
