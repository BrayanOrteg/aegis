//! The processes on Linux, from `/proc`, without privileges.
//!
//! A reading opens `stat` and `statm` of each process, and `fdinfo` of the
//! ones that use the GPU. What does not change is read once: its program, its
//! command, its unit. Finding who uses the GPU means looking at every open
//! file of every process, so it is done every `FULL` seconds, and at once
//! only for a process not seen before.

use super::super::apps::interpreter;
use super::super::{DiskIo, MAX_GAP};
use super::{Engine, GpuUse, Proc};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Seconds between two looks at what rarely changes: who uses the GPU, the
/// kernel's threads, a process that changed its unit.
const FULL: f64 = 10.0;
/// `PF_KTHREAD` in a process' flags.
const KERNEL: u64 = 0x0020_0000;

/// What a reading needs to know besides the processes.
#[derive(Clone, Copy, Debug)]
pub struct Ask<'a> {
    /// Logical CPUs: a process' share is of all of them.
    pub cpus: usize,
    /// The PCI address of the GPU on screen; any GPU when unknown.
    pub gpu: Option<&'a str>,
    /// Read what each process does with the disk.
    pub io: bool,
}

/// A process as the previous reading left it.
#[derive(Debug)]
struct Known {
    start: u64,
    ppid: i32,
    /// Its name in `stat`, to notice that it became another program.
    comm: String,
    uid: u32,
    name: String,
    exe: Option<String>,
    script: Option<String>,
    game: bool,
    unit: String,
    /// Its own CPU time, and its ended children's, in ticks.
    ticks: (u64, u64),
    /// Bytes read and written.
    io: Option<(u64, u64)>,
    /// The open files that are the GPU; `None` when they cannot be looked at.
    cards: Option<Vec<i32>>,
}

/// A card, and a client's number in it.
type Client = (String, u64);

/// What `fdinfo` says of a GPU's client.
#[derive(Debug, Default)]
struct Usage {
    client: Client,
    /// Nanoseconds of work of each engine, in the order of `Engine::ALL`.
    busy: [u64; 4],
    vram: u64,
}

pub struct Reader {
    proc: PathBuf,
    /// Ticks in a second, and bytes in a page.
    units: (f64, u64),
    buf: Vec<u8>,
    at: f64,
    full: Option<f64>,
    known: HashMap<i32, Known>,
    kernel: HashSet<i32>,
    clients: HashMap<Client, [u64; 4]>,
}

impl Reader {
    /// `proc` is `/proc`, or a made-up one.
    pub fn new(proc: PathBuf) -> Reader {
        Reader {
            proc,
            units: (
                rustix::param::clock_ticks_per_second() as f64,
                rustix::param::page_size() as u64,
            ),
            buf: Vec::new(),
            at: 0.0,
            full: None,
            known: HashMap::new(),
            kernel: HashSet::new(),
            clients: HashMap::new(),
        }
    }

    /// Every process but the kernel's, in the order of their numbers. What
    /// is counted since the previous reading is missing from the first one.
    pub fn read(&mut self, now: f64, ask: Ask) -> Vec<Proc> {
        let dt = now - self.at;
        let near = dt > 0.0 && dt <= MAX_GAP;
        let full = self.full.is_none_or(|t| !(0.0..FULL).contains(&(now - t)));
        if full {
            self.full = Some(now);
            self.kernel.clear();
        }
        self.at = now;

        let mut pids: Vec<i32> = fs::read_dir(&self.proc)
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
            .filter(|pid| !self.kernel.contains(pid))
            .collect();
        pids.sort_unstable();

        let mut old = std::mem::take(&mut self.known);
        let old_clients = std::mem::take(&mut self.clients);
        // Where the time of the ones that ended went: to their parent's
        // count of ended children, which the previous readings had in part.
        let mut lines: HashMap<i32, (i32, u64)> = HashMap::new();
        for (&pid, k) in &old {
            lines.insert(pid, (k.ppid, k.ticks.0 + k.ticks.1));
        }
        let mut before: HashMap<i32, (u64, u64)> = HashMap::new();
        let mut list = Vec::with_capacity(pids.len());
        for pid in pids {
            let Some(stat) = self.file(pid, "stat").and_then(stat) else {
                continue; // it ended
            };
            if stat.flags & KERNEL != 0 {
                self.kernel.insert(pid);
                continue;
            }
            let seen = old.remove(&pid).filter(|k| k.start == stat.start);
            if let Some(k) = &seen {
                before.insert(pid, k.ticks);
            }
            let mut k = match seen {
                Some(k) if !full && k.comm == stat.comm => k,
                seen => self.identify(pid, &stat, seen, ask.gpu),
            };
            k.ppid = stat.ppid;
            k.ticks = stat.ticks;
            let mem = self.file(pid, "statm").and_then(own_pages);
            let io = match ask.io {
                true => self.file(pid, "io").and_then(traffic),
                false => None,
            };
            let rate = |b: u64, a: u64| Some(b.checked_sub(a)? as f64 / dt);
            let moved = k.io.zip(io).filter(|_| near);
            let moved = moved.and_then(|(a, b)| {
                Some(DiskIo {
                    read: rate(b.0, a.0)?,
                    written: rate(b.1, a.1)?,
                })
            });
            k.io = io;
            let gpu = self.gpu(pid, &mut k, &old_clients, near.then_some(dt));
            list.push(Proc {
                pid,
                start: stat.start,
                ppid: stat.ppid,
                pgrp: stat.pgrp,
                session: stat.session,
                tty: stat.tty,
                uid: k.uid,
                name: k.name.clone(),
                exe: k.exe.clone(),
                folder: None,
                system: false,
                script: k.script.clone(),
                game: k.game,
                unit: k.unit.clone(),
                cpu: None,
                time: stat.ticks.0 as f64 / self.units.0,
                mem: mem.map(|pages| pages * self.units.1),
                io: moved,
                gpu,
            });
            self.known.insert(pid, k);
        }
        if near {
            let ended = self.ended(&lines, &before);
            let all = dt * self.units.0 * ask.cpus.max(1) as f64;
            for p in &mut list {
                // one that just started has all its time since then
                let a = before.get(&p.pid).copied().unwrap_or_default();
                let b = self.known[&p.pid].ticks;
                let children = b.1.saturating_sub(a.1);
                let children = children.saturating_sub(*ended.get(&p.pid).unwrap_or(&0));
                let ticks = b.0.saturating_sub(a.0) + children;
                p.cpu = Some((100.0 * ticks as f64 / all).min(100.0));
            }
        }
        list
    }

    /// For each living process, the ticks already counted of the ones under
    /// it that ended. A parent gets all of them at once when they end, and
    /// what it had counted of them must not count again.
    fn ended(
        &self,
        lines: &HashMap<i32, (i32, u64)>,
        before: &HashMap<i32, (u64, u64)>,
    ) -> HashMap<i32, u64> {
        let mut ended = HashMap::new();
        for (pid, &(ppid, ticks)) in lines {
            if before.contains_key(pid) {
                continue; // it lives
            }
            let mut up = ppid;
            for _ in 0..64 {
                if before.contains_key(&up) {
                    *ended.entry(up).or_insert(0) += ticks;
                    break;
                }
                match lines.get(&up) {
                    Some(&(parent, _)) => up = parent,
                    None => break,
                }
            }
        }
        ended
    }

    /// The whole of a process' file, `None` when it cannot be read.
    fn file(&mut self, pid: i32, name: &str) -> Option<&[u8]> {
        let path = self.proc.join(format!("{pid}/{name}"));
        self.buf.clear();
        File::open(path).ok()?.read_to_end(&mut self.buf).ok()?;
        Some(&self.buf)
    }

    /// What is read once, kept from `seen` where it still counts.
    fn identify(&mut self, pid: i32, stat: &Stat, seen: Option<Known>, gpu: Option<&str>) -> Known {
        let dir = self.proc.join(pid.to_string());
        let uid = fs::metadata(&dir).map_or(u32::MAX, |m| m.uid());
        let exe = fs::read_link(dir.join("exe")).ok().and_then(|p| {
            let name = p.file_name()?.to_string_lossy().into_owned();
            // the file was replaced by an update
            Some(name.trim_end_matches(" (deleted)").to_string())
        });
        let command = self.file(pid, "cmdline").unwrap_or_default();
        let args: Vec<String> = command
            .split(|&b| b == 0)
            .map(|a| String::from_utf8_lossy(a).into_owned())
            .collect();
        let program = base(&args[0]);
        let runs = exe.as_deref().unwrap_or(&stat.comm);
        // `stat` cuts the name to 15 bytes
        let cut = stat.comm.len() >= 15 && program.starts_with(&stat.comm);
        let name = if cut { program } else { &stat.comm }.to_string();
        let script = interpreter(runs).then(|| script(&args)).flatten();
        let game = program == "reaper" && args.get(1).is_some_and(|a| a == "SteamLaunch");
        let unit = self.file(pid, "cgroup").map(unit).unwrap_or_default();
        let cards = self.cards(pid, gpu);
        Known {
            start: stat.start,
            ppid: stat.ppid,
            comm: stat.comm.clone(),
            uid,
            name,
            exe,
            script,
            game,
            unit,
            ticks: stat.ticks,
            io: seen.and_then(|k| k.io),
            cards,
        }
    }

    /// The open files of `pid` that are the GPU, one for each client.
    fn cards(&mut self, pid: i32, gpu: Option<&str>) -> Option<Vec<i32>> {
        let mut clients = Vec::new();
        let mut cards = Vec::new();
        for f in fs::read_dir(self.proc.join(format!("{pid}/fd"))).ok()? {
            let Ok(f) = f else { break };
            let card = fs::read_link(f.path()).is_ok_and(|to| to.starts_with("/dev/dri"));
            let name = f.file_name();
            let Some(fd) = name.to_str().and_then(|n| n.parse().ok()) else {
                continue;
            };
            if !card {
                continue;
            }
            let Some(u) = self.usage(pid, fd) else {
                continue;
            };
            if gpu.is_none_or(|g| g == u.client.0) && !clients.contains(&u.client) {
                clients.push(u.client);
                cards.push(fd);
            }
        }
        Some(cards)
    }

    fn usage(&mut self, pid: i32, fd: i32) -> Option<Usage> {
        let text = self.file(pid, &format!("fdinfo/{fd}"))?;
        usage(std::str::from_utf8(text).ok()?)
    }

    /// What `pid` does with the GPU. A client that two processes share, as a
    /// child that inherited the file, counts once, in the first of them.
    fn gpu(
        &mut self,
        pid: i32,
        k: &mut Known,
        old: &HashMap<Client, [u64; 4]>,
        dt: Option<f64>,
    ) -> Option<GpuUse> {
        let cards = k.cards.as_mut()?;
        let mut engines = cards.is_empty().then_some([0.0; 4]);
        let mut vram = 0;
        cards.retain(|&fd| {
            let Some(u) = self.usage(pid, fd) else {
                return false; // closed: the next full look finds the rest
            };
            if self.clients.contains_key(&u.client) {
                engines.get_or_insert_default();
                return true;
            }
            vram += u.vram;
            if let (Some(dt), Some(before)) = (dt, old.get(&u.client)) {
                let engines = engines.get_or_insert_default();
                for (i, load) in engines.iter_mut().enumerate() {
                    let ns = u.busy[i].saturating_sub(before[i]);
                    *load += (ns as f64 / (dt * 1e7)).min(100.0);
                }
            }
            self.clients.insert(u.client, u.busy);
            true
        });
        Some(GpuUse { engines, vram })
    }
}

#[derive(Debug)]
struct Stat {
    comm: String,
    ppid: i32,
    pgrp: i32,
    session: i32,
    tty: i32,
    flags: u64,
    ticks: (u64, u64),
    start: u64,
}

/// `pid (name) state ppid pgrp session tty …`; the name may hold anything,
/// parentheses too.
fn stat(text: &[u8]) -> Option<Stat> {
    let text = String::from_utf8_lossy(text);
    let (open, close) = (text.find('(')?, text.rfind(')')?);
    let f: Vec<&str> = text.get(close + 1..)?.split_ascii_whitespace().collect();
    let id = |i: usize| f.get(i)?.parse::<i32>().ok();
    let n = |i: usize| f.get(i)?.parse::<u64>().ok();
    Some(Stat {
        comm: text.get(open + 1..close)?.to_string(),
        ppid: id(1)?,
        pgrp: id(2)?,
        session: id(3)?,
        tty: id(4)?,
        flags: n(6)?,
        ticks: (n(11)? + n(12)?, n(13)? + n(14)?),
        start: n(19)?,
    })
}

/// When `pid` started, as `Proc::start`; `None` when there is no such process.
pub fn start(proc: &Path, pid: i32) -> Option<u64> {
    let text = fs::read(proc.join(format!("{pid}/stat"))).ok()?;
    Some(stat(&text)?.start)
}

/// `size resident shared …` of `statm`, in pages: the resident ones that are
/// not shared.
fn own_pages(text: &[u8]) -> Option<u64> {
    let text = std::str::from_utf8(text).ok()?;
    let mut f = text.split_ascii_whitespace().skip(1);
    let mut n = || f.next()?.parse::<u64>().ok();
    let (resident, shared) = (n()?, n()?);
    Some(resident.saturating_sub(shared))
}

/// What reached the disk, read and written; what the cache served does not.
fn traffic(text: &[u8]) -> Option<(u64, u64)> {
    let text = std::str::from_utf8(text).ok()?;
    let field = |name: &str| {
        let line = text.lines().find_map(|l| l.strip_prefix(name))?;
        line.trim().parse().ok()
    };
    Some((field("read_bytes:")?, field("write_bytes:")?))
}

/// The only line of cgroup v2, `0::/path`.
fn unit(text: &[u8]) -> String {
    let text = String::from_utf8_lossy(text);
    let path = text.lines().find_map(|l| l.strip_prefix("0::"));
    path.unwrap_or_default().to_string()
}

/// The last part of a path, Windows' too: that is how Wine's programs look.
fn base(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// What an interpreter runs: `python -m http.server` is `http.server`, and
/// `bash -c …` has no name.
fn script(args: &[String]) -> Option<String> {
    /// Options that take the next argument.
    const TAKES: [&str; 9] = [
        "-W",
        "-X",
        "-C",
        "-cp",
        "-classpath",
        "-r",
        "--require",
        "--import",
        "--loader",
    ];
    let mut args = args.iter().skip(1).map(String::as_str);
    while let Some(a) = args.next() {
        if a == "-m" {
            return args.next().map(str::to_string);
        }
        if TAKES.contains(&a) {
            args.next();
        } else if a == "-e" || (a.starts_with('-') && !a.starts_with("--") && a.ends_with('c')) {
            return None; // `-c`, `-lc`: the code itself
        } else if !a.starts_with('-') && !a.is_empty() {
            return Some(base(a).to_string());
        }
    }
    None
}

/// A client of the GPU, from the `drm-…` lines of its file; `None` when the
/// file is something else.
fn usage(text: &str) -> Option<Usage> {
    let mut u = Usage::default();
    let mut id = None;
    let (mut resident, mut shared) = (0, 0);
    for line in text.lines() {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match name {
            "drm-client-id" => id = value.parse().ok(),
            "drm-pdev" => u.client.0 = value.to_string(),
            "drm-resident-vram" => resident = bytes(value),
            "drm-shared-vram" => shared = bytes(value),
            // its name before Linux 6.13
            "drm-memory-vram" if resident == 0 => resident = bytes(value),
            _ => {
                let engine = name.strip_prefix("drm-engine-");
                let Some(engine) = engine.filter(|e| !e.starts_with("capacity-")) else {
                    continue;
                };
                let ns = value.strip_suffix("ns").unwrap_or(value).trim();
                let engine = match engine {
                    "gfx" | "render" => Engine::Graphics,
                    "compute" => Engine::Compute,
                    "dma" | "copy" => Engine::Copy,
                    _ => Engine::Video, // dec, enc, enc_1, jpeg, vpe
                };
                u.busy[engine as usize] += ns.parse().unwrap_or(0);
            }
        }
    }
    u.client.1 = id?;
    u.vram = resident.saturating_sub(shared);
    Some(u)
}

/// `13510516 KiB`, `4 MiB`, `0`.
fn bytes(value: &str) -> u64 {
    let mut f = value.split_ascii_whitespace();
    let n: u64 = f.next().and_then(|n| n.parse().ok()).unwrap_or(0);
    match f.next() {
        Some("KiB") => n << 10,
        Some("MiB") => n << 20,
        Some("GiB") => n << 30,
        _ => n,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Vec<String> {
        line.split(' ').map(str::to_string).collect()
    }

    #[test]
    fn an_interpreter_is_named_by_its_script() {
        let named = |line| script(&args(line));
        assert_eq!(named("python3 -u /x/train.py --lr 1").unwrap(), "train.py");
        assert_eq!(named("python -m http.server 80").unwrap(), "http.server");
        assert_eq!(
            named("node --require a.js /x/server.js").unwrap(),
            "server.js"
        );
        assert_eq!(named("java -cp lib -jar app.jar").unwrap(), "app.jar");
        assert_eq!(named("bash -lc ls"), None);
        assert_eq!(named("python3"), None);
    }

    #[test]
    fn a_name_may_hold_parentheses() {
        let line = "7 (a) R (b) S 1 7 7 34816 7 4194304 0 0 0 0 5 6 7 8 20 0 1 0 99 0 0";
        let s = stat(line.as_bytes()).unwrap();
        assert_eq!((s.comm.as_str(), s.ppid, s.tty), ("a) R (b", 1, 34816));
        assert_eq!((s.ticks, s.start), ((11, 15), 99));
        assert!(stat(b"7 (x) S 1").is_none(), "cut short");
    }

    #[test]
    fn a_gpu_client() {
        let u = usage(
            "pos:\t0\ndrm-driver:\tamdgpu\ndrm-client-id:\t32\ndrm-pdev:\t0000:09:00.0\n\
             drm-resident-vram:\t659684 KiB\ndrm-shared-vram:\t593744 KiB\n\
             drm-memory-vram:\t1 KiB\ndrm-engine-gfx:\t26769399186 ns\n\
             drm-engine-enc:\t5 ns\ndrm-engine-enc_1:\t6 ns\n",
        )
        .unwrap();
        assert_eq!(u.client, ("0000:09:00.0".to_string(), 32));
        assert_eq!(u.vram, (659_684 - 593_744) << 10);
        assert_eq!(u.busy, [26_769_399_186, 0, 11, 0]);
        assert!(usage("pos:\t0\nflags:\t02\n").is_none(), "another device");
    }
}
