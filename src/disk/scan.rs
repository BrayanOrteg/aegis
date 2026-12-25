//! The walk: every folder of the system's and the home's filesystems, by four
//! threads, and the tree that is kept of it. What to walk and how a folder is
//! read is each system's (`linux`, `windows`).

use super::kinds::{self, Kind};
use super::{MIN_FILE, MIN_FOLDER, Node, Scan, What};
use std::collections::HashSet;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Condvar, Mutex};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as os;
#[cfg(target_os = "linux")]
pub use linux::{clean, here, roots, used};
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;
#[cfg(windows)]
pub use windows::{clean, here, used};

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
    /// Of every thread, in one list: there may be millions.
    smalls: Vec<Small>,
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

/// A file that may have other names, too small to be a node: what Windows
/// gives of each file, as it cannot tell which have several.
#[cfg_attr(not(windows), allow(dead_code))]
struct Small {
    /// Its id in its volume.
    id: u64,
    /// Under `MIN_FILE`.
    bytes: u32,
    dir: u32,
    /// Which root's volume.
    volume: u8,
    kind: Kind,
}

#[derive(Default)]
struct Found {
    read: Vec<Read>,
    links: Vec<Link>,
    smalls: Vec<Small>,
    kinds: [u64; kinds::N],
}

/// Reads everything under `roots`. The scan's `at` and `used` are left for
/// who knows them.
pub fn scan(roots: &Roots, progress: &Progress) -> Scan {
    let work = Mutex::new(Work::default());
    let more = Condvar::new();
    {
        let mut w = work.lock().unwrap();
        for (name, path, dev) in os::seeds(roots) {
            w.found.push((0, name));
            let id = w.found.len() - 1;
            let kind = kinds::folder(None, &path);
            w.queue.push(Job {
                id,
                path,
                dev,
                kind,
            });
        }
    }
    let results: Vec<Found> = std::thread::scope(|s| {
        let threads: Vec<_> = (0..THREADS)
            .map(|_| s.spawn(|| walk(roots, progress, &work, &more)))
            .collect();
        threads.into_iter().map(|t| t.join().unwrap()).collect()
    });
    let work = work.into_inner().unwrap();
    tree(work.found, work.smalls, results)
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
        os::read(roots, progress, &job, &mut out, &mut children);
        let mut w = work.lock().unwrap();
        w.busy -= 1;
        w.smalls.append(&mut out.smalls);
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

/// The tree that is kept, from every folder found.
fn tree(found: Vec<(usize, OsString)>, mut smalls: Vec<Small>, results: Vec<Found>) -> Scan {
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

    smalls.sort_unstable_by_key(|l| (l.volume, l.id, rank[l.dir as usize]));
    smalls.dedup_by_key(|l| (l.volume, l.id));
    for l in smalls {
        kinds[l.kind as usize] += u64::from(l.bytes);
        if let Some(d) = &mut dirs[l.dir as usize] {
            d.files += 1;
            d.bytes += u64::from(l.bytes);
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
