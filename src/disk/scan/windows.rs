//! Windows' part of the walk: the system's volume and the home's, a folder at a
//! time by `NtQueryDirectoryFile`, without opening any file.
//!
//! A folder's listing says, of each file, what it takes on the disk (its
//! allocation: compressed, sparse, or nothing for a OneDrive file that is only
//! in the cloud, which is never opened and so never downloaded) and its id, by
//! which a file with several names counts once. Junctions, symbolic links and
//! a volume mounted on a folder are not followed. What cannot be listed
//! without administrator rights is "sin acceso".

use super::{Child, Found, Job, Link, Progress, Read, Roots, Small};
use crate::disk::MIN_FILE;
use crate::disk::kinds;
use std::cell::RefCell;
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr::{addr_of, null, null_mut};
use std::sync::atomic::Ordering::Relaxed;
use windows_sys::Wdk::Storage::FileSystem::{
    FILE_ID_BOTH_DIR_INFORMATION, FileIdBothDirectoryInformation, NtQueryDirectoryFile,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, GetLastError, HANDLE,
    INVALID_HANDLE_VALUE, STATUS_NO_MORE_FILES,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDiskFreeSpaceExW, GetVolumePathNameW,
    OPEN_EXISTING, SYNCHRONIZE,
};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

/// A reparse point that stands for another place: a junction, a symbolic
/// link, a mounted volume (`IsReparseTagNameSurrogate`).
const NAME_SURROGATE: u32 = 0x2000_0000;

/// What to walk on this PC: the system's volume and the one of the home, once
/// when they are the same.
pub fn here() -> Roots {
    let mut system = std::env::var_os("SystemDrive").unwrap_or_else(|| "C:".into());
    system.push("\\");
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let mut volumes = vec![volume(Path::new(&system))];
    volumes.extend(home.as_deref().map(volume));
    let mut seen = HashSet::new();
    let filesystems: Vec<PathBuf> = volumes
        .into_iter()
        .flatten()
        .filter(|v| seen.insert(v.to_string_lossy().to_uppercase()))
        .collect();
    let enter = filesystems.iter().map(|v| verbatim(v)).collect();
    Roots {
        enter,
        skip: HashSet::new(),
        filesystems,
    }
}

/// The root of the volume that `path` is on, as `C:\`.
fn volume(path: &Path) -> Option<PathBuf> {
    let wide = wide(path.as_os_str());
    let mut out = [0u16; 261];
    // SAFETY: `wide` ends in NUL, and `out` is as long as it is said to be.
    let ok = unsafe { GetVolumePathNameW(wide.as_ptr(), out.as_mut_ptr(), out.len() as u32) };
    let len = out.iter().position(|&c| c == 0)?;
    (ok != 0 && len > 0).then(|| OsString::from_wide(&out[..len]).into())
}

/// `\\?\C:\`: no limit of 260 characters on the paths below it.
fn verbatim(root: &Path) -> PathBuf {
    let mut p = OsString::from(r"\\?\");
    p.push(root.as_os_str());
    p.into()
}

/// What the volumes say is in use.
pub fn used(roots: &Roots) -> u64 {
    let used = |root: &PathBuf| {
        let wide = wide(root.as_os_str());
        let (mut available, mut total, mut free) = (0u64, 0u64, 0u64);
        // SAFETY: `wide` ends in NUL and the outputs outlive the call.
        let ok =
            unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut available, &mut total, &mut free) };
        if ok == 0 {
            0
        } else {
            total.saturating_sub(free)
        }
    };
    roots.filesystems.iter().map(used).sum()
}

/// The system's volume is `/`, and the home's, when it is another, hangs from
/// it by its letter (`D:`). A volume's "device" is its place in `enter`,
/// which keeps the ids of two volumes apart.
pub(super) fn seeds(roots: &Roots) -> Vec<(OsString, PathBuf, u64)> {
    let mut out = Vec::new();
    for (i, path) in roots.enter.iter().enumerate() {
        let name = path.to_string_lossy();
        let name = name.trim_start_matches(r"\\?\").trim_end_matches('\\');
        out.push((name.into(), path.clone(), i as u64));
    }
    out
}

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

struct Dir(HANDLE);

impl Drop for Dir {
    fn drop(&mut self) {
        // SAFETY: it was opened by `open` and is closed once.
        unsafe { CloseHandle(self.0) };
    }
}

/// The folder, to list it. `Err(true)` when it is gone, `Err(false)` when it
/// may not be opened.
fn open(path: &Path) -> Result<Dir, bool> {
    let wide = wide(path.as_os_str());
    // SAFETY: `wide` ends in NUL; no security attributes nor template.
    let h = unsafe {
        CreateFileW(
            wide.as_ptr(),
            FILE_LIST_DIRECTORY | SYNCHRONIZE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        // SAFETY: right after the call that failed.
        let e = unsafe { GetLastError() };
        return Err(matches!(e, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND));
    }
    Ok(Dir(h))
}

/// One file or folder of a listing.
struct Entry<'a> {
    name: &'a [u16],
    attributes: u32,
    /// The reparse tag, when it is a reparse point.
    tag: u32,
    allocated: u64,
    id: u64,
}

thread_local! {
    /// 64 KiB, aligned for the entries: a listing comes in pieces of this.
    static BUF: RefCell<Vec<u64>> = RefCell::new(vec![0; 8192]);
}

/// Every entry of the folder; false when it could not be listed.
fn list(dir: &Dir, mut each: impl FnMut(Entry)) -> bool {
    BUF.with_borrow_mut(|buf| {
        let mut first = true;
        loop {
            // SAFETY: zeros are a valid status block.
            let mut io: IO_STATUS_BLOCK = unsafe { std::mem::zeroed() };
            // SAFETY: the handle is open for listing, synchronously; `buf` is
            // as long as it is said to be.
            let status = unsafe {
                NtQueryDirectoryFile(
                    dir.0,
                    null_mut(),
                    None,
                    null(),
                    &mut io,
                    buf.as_mut_ptr().cast(),
                    (buf.len() * 8) as u32,
                    FileIdBothDirectoryInformation,
                    false,
                    null(),
                    first,
                )
            };
            if status == STATUS_NO_MORE_FILES {
                return true;
            }
            if status < 0 {
                return !first;
            }
            first = false;
            let base = buf.as_ptr().cast::<u8>();
            let mut at = 0usize;
            loop {
                // SAFETY: the system wrote whole entries, each 8-aligned, the
                // next `NextEntryOffset` bytes on, inside `buf`.
                let e = unsafe { &*base.add(at).cast::<FILE_ID_BOTH_DIR_INFORMATION>() };
                let len = e.FileNameLength as usize / 2;
                // SAFETY: the name's `len` characters follow the entry.
                let name = unsafe { std::slice::from_raw_parts(addr_of!(e.FileName).cast(), len) };
                let reparse = e.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0;
                each(Entry {
                    name,
                    attributes: e.FileAttributes,
                    tag: if reparse { e.EaSize } else { 0 },
                    allocated: e.AllocationSize.max(0) as u64,
                    id: e.FileId as u64,
                });
                if e.NextEntryOffset == 0 {
                    break;
                }
                at += e.NextEntryOffset as usize;
            }
        }
    })
}

pub(super) fn read(
    _: &Roots,
    progress: &Progress,
    job: &Job,
    out: &mut Found,
    children: &mut Vec<Child>,
) {
    let mut dir = Read {
        id: job.id,
        bytes: 0,
        files: 0,
        denied: false,
        big: Vec::new(),
    };
    match open(&job.path) {
        Err(gone) => dir.denied = !gone,
        Ok(handle) => {
            let listed = list(&handle, |e| {
                entry(progress, job, &e, &mut dir, out, children)
            });
            dir.denied = !listed;
        }
    }
    out.read.push(dir);
}

fn entry(
    progress: &Progress,
    job: &Job,
    e: &Entry,
    dir: &mut Read,
    out: &mut Found,
    children: &mut Vec<Child>,
) {
    if e.name == [b'.' as u16] || e.name == [b'.' as u16, b'.' as u16] {
        return;
    }
    if e.tag & NAME_SURROGATE != 0 {
        return; // another place's name, or a volume of its own
    }
    let name = OsString::from_wide(e.name);
    if e.attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
        let path = job.path.join(&name);
        let kind = kinds::folder(job.kind, &path);
        children.push((name, path, job.dev, kind));
        return;
    }
    let bytes = e.allocated;
    let kind = job.kind.unwrap_or_else(|| kinds::extension(&name));
    progress.files.fetch_add(1, Relaxed);
    progress.bytes.fetch_add(bytes, Relaxed);
    // A listing does not say how many names a file has, so every one goes by
    // its id; FAT has no ids, nor several names.
    if e.id != 0 && bytes >= MIN_FILE {
        out.links.push(Link {
            inode: (job.dev, e.id),
            dir: job.id,
            name,
            bytes,
            kind,
        });
        return;
    }
    if e.id != 0 {
        out.smalls.push(Small {
            id: e.id,
            bytes: bytes as u32,
            dir: job.id as u32,
            volume: job.dev as u8,
            kind,
        });
        return;
    }
    dir.files += 1;
    dir.bytes += bytes;
    out.kinds[kind as usize] += bytes;
    if bytes >= MIN_FILE {
        dir.big.push((name, bytes));
    }
}

/// A name that fits in one field of one line and on the screen: what is not
/// text goes as `\x09` (a half of a UTF-16 pair as `\u{d800}`), so no two
/// names become the same. Windows' names never have a `\`.
pub fn clean(name: &OsStr) -> String {
    let mut out = String::with_capacity(name.len());
    for c in char::decode_utf16(name.encode_wide()) {
        match c {
            Ok(c) if c.is_control() => {
                let mut b = [0; 4];
                for b in c.encode_utf8(&mut b).bytes() {
                    let _ = write!(out, "\\x{b:02x}");
                }
            }
            Ok(c) => out.push(c),
            Err(e) => {
                let _ = write!(out, "\\u{{{:x}}}", e.unpaired_surrogate());
            }
        }
    }
    out
}
