//! Linux's part of the walk: the mounts to go into, and a folder's files by
//! their blocks.
//!
//! A file's size is the blocks it uses. btrfs tells them as they would be
//! without compression, and says nothing of what is shared with a snapshot.

use super::{Child, Found, Job, Link, Progress, Read, Roots};
use crate::disk::MIN_FILE;
use crate::disk::kinds;
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;

/// What to walk on this PC: the filesystems of `/` and of the home.
pub fn here() -> Roots {
    let home = std::env::var_os("HOME").map_or_else(|| "/".into(), PathBuf::from);
    let mounts = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    roots(&mounts, &home)
}

/// What the filesystems say is in use.
pub fn used(roots: &Roots) -> u64 {
    let all = roots.filesystems.iter();
    all.filter_map(|p| rustix::fs::statvfs(p).ok())
        .map(|v| v.f_blocks.saturating_sub(v.f_bfree) * v.f_frsize)
        .sum()
}

/// The folders the walk starts from, with the name each has in the tree and
/// its device. A mount that no walk from `/` would reach hangs from it.
pub(super) fn seeds(roots: &Roots) -> Vec<(OsString, PathBuf, u64)> {
    let mut out = Vec::new();
    for (i, path) in roots.enter.iter().enumerate() {
        let above = |p: &Path| p.ancestors().skip(1).any(|a| roots.skip.contains(a));
        if i > 0 && !above(path) {
            continue;
        }
        let Ok(meta) = path.symlink_metadata() else {
            continue;
        };
        let name = path.strip_prefix("/").unwrap_or(path);
        out.push((name.as_os_str().to_owned(), path.clone(), meta.dev()));
    }
    out
}

/// A line of `/proc/self/mountinfo`.
struct Mount<'a> {
    /// The device: every subvolume of a btrfs has the same here.
    dev: &'a str,
    /// The folder of the filesystem that is mounted.
    root: PathBuf,
    /// Tells a btrfs's subvolumes apart; empty elsewhere.
    subvolume: &'a str,
    kind: &'a str,
}

/// Which mounts to walk, from the text of `/proc/self/mountinfo`: those of
/// the filesystem of `/` and of the one that has `home`, each subvolume once
/// (a folder can be mounted in several places), and no snapshots.
pub fn roots(mountinfo: &str, home: &Path) -> Roots {
    let mut mounts: HashMap<PathBuf, Mount> = HashMap::new();
    for line in mountinfo.lines() {
        if let Some((at, m)) = mount(line) {
            mounts.insert(at, m); // the last one over a place is what is seen
        }
    }
    let of_home = home.ancestors().find(|p| mounts.contains_key(*p));
    let main = [Some(Path::new("/")), of_home];
    let mains: Vec<&Path> = main.into_iter().flatten().collect();
    let mut devs: Vec<&str> = Vec::new();
    let mut filesystems = Vec::new();
    for at in &mains {
        match mounts.get(*at) {
            Some(m) if !remote(m.kind) && !devs.contains(&m.dev) => {
                devs.push(m.dev);
                filesystems.push(at.to_path_buf());
            }
            _ => {}
        }
    }

    // the whole subvolume before a folder of it, `/` and the home before a
    // second mount of the same, and then the shortest path
    let mut found: Vec<(&PathBuf, &Mount)> = mounts
        .iter()
        .filter(|(at, m)| {
            let snapshot = |p: &Path| p.iter().any(|c| c == ".snapshots");
            // a system may itself run from a snapshot
            let main = mains.contains(&at.as_path());
            devs.contains(&m.dev) && (main || !snapshot(at) && !snapshot(&m.root))
        })
        .collect();
    found.sort_by_key(|(at, m)| {
        let main = mains.contains(&at.as_path());
        (
            !main,
            m.root.components().count(),
            at.components().count(),
            *at,
        )
    });
    let mut seen = HashSet::new();
    let mut enter: Vec<PathBuf> = found
        .into_iter()
        .filter(|(_, m)| seen.insert((m.dev, m.subvolume)))
        .map(|(at, _)| at.clone())
        .collect();
    enter.sort();
    let skip = mounts
        .into_keys()
        .filter(|p| !enter.contains(p))
        .collect::<HashSet<_>>();
    Roots {
        enter,
        skip,
        filesystems,
    }
}

/// `43 1 0:37 /@ / rw,noatime shared:1 - btrfs /dev/nvme0n1p6 rw,subvolid=256`
fn mount(line: &str) -> Option<(PathBuf, Mount<'_>)> {
    let (left, right) = line.split_once(" - ")?;
    let mut left = left.split(' ').skip(2);
    let (dev, root, at) = (left.next()?, left.next()?, left.next()?);
    let mut right = right.split(' ');
    let kind = right.next()?;
    let options = right.nth(1).unwrap_or("");
    let subvolume = options.split(',').find_map(|o| o.strip_prefix("subvolid="));
    let mount = Mount {
        dev,
        root: unescape(root),
        subvolume: subvolume.unwrap_or(""),
        kind,
    };
    Some((unescape(at), mount))
}

/// The kernel writes a space as `\040`.
fn unescape(s: &str) -> PathBuf {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let code = b.get(i + 1..i + 4).filter(|_| b[i] == b'\\');
        let code = code.and_then(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 8).ok());
        out.push(code.unwrap_or(b[i]));
        i += if code.is_some() { 4 } else { 1 };
    }
    OsString::from_vec(out).into()
}

/// A home over the network, or one that a program makes up.
fn remote(kind: &str) -> bool {
    kind.starts_with("nfs")
        || kind.starts_with("fuse.")
        || matches!(kind, "cifs" | "smb3" | "9p" | "afs" | "ceph")
}

pub(super) fn read(
    roots: &Roots,
    progress: &Progress,
    job: &Job,
    out: &mut Found,
    children: &mut Vec<Child>,
) {
    let mut dir = Read {
        id: job.id,
        // of the open folder, so a mount point is what is mounted on it
        bytes: job.path.symlink_metadata().map_or(0, |m| m.blocks() * 512),
        files: 0,
        denied: false,
        big: Vec::new(),
    };
    let entries = match std::fs::read_dir(&job.path) {
        Ok(e) => Some(e),
        Err(e) => {
            // one that is gone was not denied to anybody
            dir.denied = e.kind() != io::ErrorKind::NotFound;
            None
        }
    };
    for e in entries.into_iter().flatten().flatten() {
        let Ok(meta) = e.metadata() else {
            continue; // gone since
        };
        let name = e.file_name();
        if meta.is_dir() {
            let path = job.path.join(&name);
            let other = meta.dev() != job.dev; // a subvolume, or a mount
            if roots.skip.contains(&path) || other && !roots.enter.contains(&path) {
                continue;
            }
            let kind = kinds::folder(job.kind, &path);
            children.push((name, path, meta.dev(), kind));
            continue;
        }
        let bytes = meta.blocks() * 512;
        let kind = job.kind.unwrap_or_else(|| kinds::extension(&name));
        progress.files.fetch_add(1, Relaxed);
        progress
            .bytes
            .fetch_add(bytes / meta.nlink().max(1), Relaxed);
        if meta.nlink() > 1 {
            out.links.push(Link {
                inode: (meta.dev(), meta.ino()),
                dir: job.id,
                name,
                bytes,
                kind,
            });
            continue;
        }
        dir.files += 1;
        dir.bytes += bytes;
        out.kinds[kind as usize] += bytes;
        if bytes >= MIN_FILE {
            dir.big.push((name, bytes));
        }
    }
    out.read.push(dir);
}

/// A name that fits in one field of one line and on the screen: what is not
/// text goes as `\x09`, and a `\` as `\\`, so no two names become the same.
pub fn clean(name: &OsStr) -> String {
    let mut out = String::with_capacity(name.len());
    for part in name.as_bytes().utf8_chunks() {
        for c in part.valid().chars() {
            match c {
                '\\' => out.push_str("\\\\"),
                c if c.is_control() => {
                    let mut b = [0; 4];
                    for b in c.encode_utf8(&mut b).bytes() {
                        let _ = write!(out, "\\x{b:02x}");
                    }
                }
                c => out.push(c),
            }
        }
        for b in part.invalid() {
            let _ = write!(out, "\\x{b:02x}");
        }
    }
    out
}
