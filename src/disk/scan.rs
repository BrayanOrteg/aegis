//! The walk: every folder of the filesystems of `/` and of the home, by four
//! threads, and the tree that is kept of it.
//!
//! A file's size is the blocks it uses. btrfs tells them as they would be
//! without compression, and says nothing of what is shared with a snapshot.

use super::kinds::{self, Kind};
use super::{MIN_FILE, MIN_FOLDER, Node, Scan, What};
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Condvar, Mutex};

const THREADS: usize = 4;

/// Where the walk goes in and where it does not.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Roots {
    /// One mount point per subvolume or filesystem; `/` is the first.
    pub enter: Vec<PathBuf>,
    /// Every other mount point.
    pub skip: HashSet<PathBuf>,
    /// A mount point of each filesystem, to ask how full it is.
    pub filesystems: Vec<PathBuf>,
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

/// How far the walk is, and how to end it before its time.
#[derive(Debug, Default)]
pub struct Progress {
    pub files: AtomicU64,
    pub bytes: AtomicU64,
    pub stop: AtomicBool,
}

/// A folder to read.
struct Job {
    id: usize,
    path: PathBuf,
    dev: u64,
    kind: Option<Kind>,
}

#[derive(Default)]
struct Work {
    queue: Vec<Job>,
    /// Jobs that are being read, and may give more.
    busy: usize,
    /// The parent and the name of each folder, by its id.
    found: Vec<(usize, OsString)>,
}

/// What a thread read of a folder, without its subfolders.
struct Read {
    id: usize,
    bytes: u64,
    files: u64,
    denied: bool,
    big: Vec<(OsString, u64)>,
}

/// One of the names of a file that has several.
struct Link {
    inode: (u64, u64),
    dir: usize,
    name: OsString,
    bytes: u64,
    kind: Kind,
}

#[derive(Default)]
struct Found {
    read: Vec<Read>,
    links: Vec<Link>,
    kinds: [u64; kinds::N],
}

/// Reads everything under `roots`. The scan's `at` and `used` are left for
/// who knows them.
pub fn scan(roots: &Roots, progress: &Progress) -> Scan {
    let work = Mutex::new(Work::default());
    let more = Condvar::new();
    {
        // a mount that no walk from `/` would reach hangs from it
        let mut w = work.lock().unwrap();
        for (i, path) in roots.enter.iter().enumerate() {
            let above = |p: &Path| p.ancestors().skip(1).any(|a| roots.skip.contains(a));
            if i > 0 && !above(path) {
                continue;
            }
            let Ok(meta) = path.symlink_metadata() else {
                continue;
            };
            let name = path.strip_prefix("/").unwrap_or(path);
            w.found.push((0, name.as_os_str().to_owned()));
            let id = w.found.len() - 1;
            w.queue.push(Job {
                id,
                path: path.clone(),
                dev: meta.dev(),
                kind: kinds::folder(None, path),
            });
        }
    }
    let results: Vec<Found> = std::thread::scope(|s| {
        let threads: Vec<_> = (0..THREADS)
            .map(|_| s.spawn(|| walk(roots, progress, &work, &more)))
            .collect();
        threads.into_iter().map(|t| t.join().unwrap()).collect()
    });
    tree(work.into_inner().unwrap().found, results)
}

fn walk(roots: &Roots, progress: &Progress, work: &Mutex<Work>, more: &Condvar) -> Found {
    let mut out = Found::default();
    let mut children = Vec::new();
    loop {
        let job = {
            let mut w = work.lock().unwrap();
            loop {
                if progress.stop.load(Relaxed) {
                    w.queue.clear();
                }
                if let Some(job) = w.queue.pop() {
                    w.busy += 1;
                    break job;
                }
                if w.busy == 0 {
                    more.notify_all();
                    return out;
                }
                w = more.wait(w).unwrap();
            }
        };
        read(roots, progress, &job, &mut out, &mut children);
        let mut w = work.lock().unwrap();
        w.busy -= 1;
        for (name, path, dev, kind) in children.drain(..) {
            let id = w.found.len();
            w.found.push((job.id, name));
            w.queue.push(Job {
                id,
                path,
                dev,
                kind,
            });
        }
        drop(w);
        more.notify_all();
    }
}

type Child = (OsString, PathBuf, u64, Option<Kind>);

fn read(roots: &Roots, progress: &Progress, job: &Job, out: &mut Found, children: &mut Vec<Child>) {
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

/// The tree that is kept, from every folder found.
fn tree(found: Vec<(usize, OsString)>, results: Vec<Found>) -> Scan {
    if found.is_empty() {
        return Scan::default();
    }
    let mut kinds = [0; kinds::N];
    let mut links = Vec::new();
    let mut dirs: Vec<Option<Read>> = Vec::new();
    dirs.resize_with(found.len(), || None);
    for r in results {
        (kinds.iter_mut().zip(r.kinds)).for_each(|(k, more)| *k += more);
        links.extend(r.links);
        for d in r.read {
            let id = d.id;
            dirs[id] = Some(d);
        }
    }

    // walking order, by name: `order[rank[id]] == id`
    let mut below: Vec<Vec<usize>> = vec![Vec::new(); found.len()];
    for (id, (parent, _)) in found.iter().enumerate().skip(1) {
        below[*parent].push(id);
    }
    let mut order = Vec::with_capacity(found.len());
    let mut depth = vec![0u16; found.len()];
    let mut stack = vec![0];
    while let Some(id) = stack.pop() {
        order.push(id);
        let ids = &mut below[id];
        ids.sort_by(|a, b| found[*b].1.cmp(&found[*a].1));
        for &child in ids.iter() {
            depth[child] = depth[id].saturating_add(1);
            stack.push(child);
        }
    }
    let mut rank = vec![0; found.len()];
    (order.iter().enumerate()).for_each(|(r, &id)| rank[id] = r);

    // A file with several names counts once, in the first of its folders:
    // the threads' order is another each time, and two scans of the same
    // files have to be the same.
    links.sort_by(|a, b| {
        let key = |l: &Link| (l.inode, rank[l.dir]);
        key(a).cmp(&key(b)).then_with(|| a.name.cmp(&b.name))
    });
    links.dedup_by_key(|l| l.inode);
    for l in links {
        kinds[l.kind as usize] += l.bytes;
        if let Some(d) = &mut dirs[l.dir] {
            d.files += 1;
            d.bytes += l.bytes;
            if l.bytes >= MIN_FILE {
                d.big.push((l.name, l.bytes));
            }
        }
    }

    // from the deepest up
    let mut sums = vec![(0u64, 0u64); found.len()];
    let mut denied = 0;
    for &id in order.iter().rev() {
        if let Some(d) = &dirs[id] {
            sums[id].0 += d.bytes;
            sums[id].1 += d.files;
            denied += u64::from(d.denied);
        }
        if id != 0 {
            let (bytes, files) = sums[id];
            let parent = &mut sums[found[id].0];
            parent.0 += bytes;
            parent.1 += files;
        }
    }

    let mut kept = vec![false; found.len()];
    let mut nodes = Vec::new();
    for id in order {
        let dir = dirs[id].as_ref();
        let shut = dir.is_some_and(|d| d.denied);
        let (bytes, files) = sums[id];
        let big = bytes >= MIN_FOLDER || shut;
        if id != 0 && !(big && kept[found[id].0]) {
            continue;
        }
        kept[id] = true;
        nodes.push(Node {
            depth: depth[id],
            bytes,
            what: if shut {
                What::Denied
            } else {
                What::Folder { files }
            },
            name: if id == 0 {
                "/".into()
            } else {
                clean(&found[id].1)
            },
        });
        let mut files: Vec<_> = dir.map(|d| d.big.clone()).unwrap_or_default();
        files.sort();
        nodes.extend(files.into_iter().map(|(name, bytes)| Node {
            depth: depth[id] + 1,
            bytes,
            what: What::File,
            name: clean(&name),
        }));
    }
    Scan {
        at: 0,
        used: 0,
        files: sums[0].1,
        denied,
        kinds,
        nodes,
    }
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
