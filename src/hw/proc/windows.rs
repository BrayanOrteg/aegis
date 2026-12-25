//! The processes on Windows, without administrator rights.
//!
//! One question to the kernel, `SystemProcessInformation`, gives every
//! process with its parent, its CPU time, its memory and its I/O: the one
//! Task Manager asks. It opens no process, so the system's and other users'
//! are read too. Opening one is needed only for its program's path, once,
//! and Windows refuses it for the system's own: their `exe` is `None`.
//!
//! The GPU comes from the `GPU Engine` and `GPU Process Memory` counters, as
//! in Task Manager.
//!
//! Differences with Linux, decided by what Windows has:
//! - A process' CPU share does not have its ended children's: Windows keeps
//!   no such count.
//! - Its I/O is all its file and device I/O, not only the disk's: Windows
//!   counts no other per process without administrator rights.
//! - There are no process groups, terminals, users or units: `pgrp` is the
//!   pid, `tty` 0 and `unit` empty, and `uid` is the session: another
//!   session's are another person's, and the services' (session 0) are
//!   the system's.

use super::super::windows::{Handle, Values, add, engine, values};
use super::super::{DiskIo, MAX_GAP};
use super::{Engine, GpuUse, Proc};
use std::collections::HashMap;
use std::ptr::{null, null_mut};
use windows_sys::Wdk::System::SystemInformation::{
    NtQuerySystemInformation, SystemProcessInformation,
};
use windows_sys::Win32::System::Performance::{
    PDH_HCOUNTER, PDH_HQUERY, PdhCloseQuery, PdhCollectQueryData, PdhOpenQueryW,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};

/// Times in the kernel's answer are in units of 100 ns.
const TICKS: f64 = 1e7;
/// `STATUS_INFO_LENGTH_MISMATCH`: the buffer was too small.
const TOO_SMALL: i32 = 0xC000_0004_u32 as i32;

/// What a reading needs to know besides the processes.
#[derive(Clone, Copy, Debug)]
pub struct Ask {
    /// Logical CPUs: a process' share is of all of them.
    pub cpus: usize,
    /// Read what each process does with the disk.
    pub io: bool,
}

/// `SYSTEM_PROCESS_INFORMATION` with the fields that `windows-sys` leaves
/// reserved, as `phnt` names them. Its size is checked against theirs.
#[repr(C)]
struct Entry {
    next: u32,
    threads: u32,
    private_working_set: i64,
    hard_faults: u32,
    threads_peak: u32,
    cycles: u64,
    create_time: i64,
    user_time: i64,
    kernel_time: i64,
    name_len: u16,
    name_max: u16,
    name: *const u16,
    base_priority: i32,
    pid: usize,
    ppid: usize,
    handles: u32,
    session: u32,
    key: usize,
    virtual_peak: usize,
    virtual_size: usize,
    page_faults: u32,
    working_set_peak: usize,
    working_set: usize,
    paged_peak: usize,
    paged: usize,
    nonpaged_peak: usize,
    nonpaged: usize,
    pagefile: usize,
    pagefile_peak: usize,
    private_pages: usize,
    read_ops: i64,
    write_ops: i64,
    other_ops: i64,
    read_bytes: i64,
    write_bytes: i64,
    other_bytes: i64,
}

/// What one reading takes from an entry.
#[derive(Clone, Debug, PartialEq)]
struct Seen {
    pid: u32,
    ppid: u32,
    session: u32,
    /// When it started, in 100 ns since 1601: with the pid, it tells it from
    /// a later process that got the same pid.
    start: i64,
    /// User and kernel time, in 100 ns.
    ticks: u64,
    name: String,
    mem: u64,
    /// Bytes read and written.
    io: (u64, u64),
}

/// A process as the previous reading left it.
#[derive(Debug)]
struct Known {
    start: i64,
    ticks: u64,
    io: (u64, u64),
    exe: Option<String>,
}

pub struct Reader {
    /// `u64` so that the entries in it are aligned.
    buf: Vec<u64>,
    at: f64,
    known: HashMap<u32, Known>,
    gpu: Option<GpuQuery>,
    /// When the GPU's counters were last tried, when they could not open.
    gpu_tried: Option<f64>,
    /// The Windows folder, `C:\Windows`.
    windows: String,
}

impl Default for Reader {
    fn default() -> Self {
        Self::new()
    }
}

impl Reader {
    pub fn new() -> Reader {
        Reader {
            buf: vec![0; 1 << 15],
            at: 0.0,
            known: HashMap::new(),
            gpu: None,
            gpu_tried: None,
            windows: std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()),
        }
    }

    /// Every process but the idle one, in the order of their numbers. What
    /// is counted since the previous reading is missing from the first one.
    /// `None` when the kernel does not answer.
    pub fn read(&mut self, now: f64, ask: Ask) -> Option<Vec<Proc>> {
        let dt = now - self.at;
        let near = dt > 0.0 && dt <= MAX_GAP;
        self.at = now;
        let mut seen = self.snapshot()?;
        seen.sort_unstable_by_key(|s| s.pid);
        let gpu = self.gpu(now);

        let mut old = std::mem::take(&mut self.known);
        let mut list = Vec::with_capacity(seen.len());
        for s in seen {
            let before = old.remove(&s.pid).filter(|k| k.start == s.start);
            let rates = before.as_ref().filter(|_| near);
            let cpu = rates.map(|k| cpu_share(k.ticks, s.ticks, dt, ask.cpus));
            let io = rates.filter(|_| ask.io).map(|k| io_rate(k.io, s.io, dt));
            let exe = match before {
                Some(k) => k.exe,
                None => path(s.pid),
            };
            let folder = exe
                .as_deref()
                .and_then(|e| e.rsplit_once('\\'))
                .map(|f| f.0);
            let system = match folder {
                Some(f) => inside(f, &self.windows),
                None => KERNEL.contains(&s.name.as_str()),
            };
            list.push(Proc {
                pid: s.pid as i32,
                start: s.start as u64,
                ppid: s.ppid as i32,
                pgrp: s.pid as i32,
                session: s.session as i32,
                tty: 0,
                // the session: whose processes are the person's own
                uid: s.session,
                name: s.name,
                exe: exe.as_deref().map(file_name),
                folder: folder.map(str::to_string),
                system,
                script: None,
                game: false,
                unit: String::new(),
                cpu,
                time: s.ticks as f64 / TICKS,
                mem: Some(s.mem),
                io,
                gpu: gpu.as_ref().map(|g| g.of(s.pid)),
            });
            self.known.insert(
                s.pid,
                Known {
                    start: s.start,
                    ticks: s.ticks,
                    io: s.io,
                    exe,
                },
            );
        }
        Some(list)
    }

    /// Every process the kernel lists now.
    fn snapshot(&mut self) -> Option<Vec<Seen>> {
        loop {
            let bytes = (self.buf.len() * 8) as u32;
            let mut needed = 0;
            // SAFETY: the buffer is as long as said, and outlives the call.
            let status = unsafe {
                NtQuerySystemInformation(
                    SystemProcessInformation,
                    self.buf.as_mut_ptr().cast(),
                    bytes,
                    &mut needed,
                )
            };
            match status {
                0 => break,
                TOO_SMALL if needed < 64 << 20 => {
                    // processes may start before the next try
                    let more = (needed as usize).max(bytes as usize) * 5 / 4;
                    self.buf = vec![0; more.div_ceil(8)];
                }
                _ => return None,
            }
        }
        let mut out = Vec::new();
        let (start, len) = (self.buf.as_ptr().cast::<u8>(), self.buf.len() * 8);
        let mut at = 0;
        // SAFETY: the kernel wrote a chain of entries, each 8-aligned, and the
        // name of each points inside the same buffer.
        unsafe {
            while at + size_of::<Entry>() <= len {
                let e = &*start.add(at).cast::<Entry>();
                if e.pid != 0 {
                    let name = std::slice::from_raw_parts(e.name, usize::from(e.name_len) / 2);
                    out.push(Seen {
                        pid: e.pid as u32,
                        ppid: e.ppid as u32,
                        session: e.session,
                        start: e.create_time,
                        ticks: (e.user_time + e.kernel_time) as u64,
                        name: program(&String::from_utf16_lossy(name)),
                        mem: e.private_working_set as u64,
                        io: (e.read_bytes as u64, e.write_bytes as u64),
                    });
                }
                if e.next == 0 {
                    break;
                }
                at += e.next as usize;
            }
        }
        Some(out)
    }

    /// The GPU's counters, opened again a minute after they failed.
    fn gpu(&mut self, now: f64) -> Option<GpuUses> {
        if self.gpu.is_none()
            && self
                .gpu_tried
                .is_none_or(|t| !(0.0..60.0).contains(&(now - t)))
        {
            self.gpu_tried = Some(now);
            self.gpu = GpuQuery::open();
            // the first collect has no rates yet
            return self.gpu.as_ref().and_then(|g| g.read(false));
        }
        let uses = self.gpu.as_ref()?.read(true);
        if uses.is_none() {
            self.gpu = None;
        }
        uses
    }
}

/// Windows' own processes whose program cannot be asked for: the kernel's,
/// and the session's.
const KERNEL: [&str; 14] = [
    "System",
    "Registry",
    "Memory Compression",
    "Secure System",
    "smss",
    "csrss",
    "wininit",
    "winlogon",
    "services",
    "svchost",
    "lsass",
    "LsaIso",
    "fontdrvhost",
    "dwm",
];

/// Whether `folder` is `root` or inside it, as Windows compares: without
/// case.
fn inside(folder: &str, root: &str) -> bool {
    let (f, r) = (folder.to_lowercase(), root.to_lowercase());
    let r = r.trim_end_matches('\\');
    f == r || f.starts_with(&format!("{r}\\"))
}

/// A share of the whole CPU, in %, from two readings of a process' time.
fn cpu_share(before: u64, after: u64, dt: f64, cpus: usize) -> f64 {
    let ticks = after.saturating_sub(before) as f64;
    (100.0 * ticks / (dt * TICKS * cpus.max(1) as f64)).min(100.0)
}

/// Bytes per second, from two readings of the bytes read and written.
fn io_rate(before: (u64, u64), after: (u64, u64), dt: f64) -> DiskIo {
    DiskIo {
        read: after.0.saturating_sub(before.0) as f64 / dt,
        written: after.1.saturating_sub(before.1) as f64 / dt,
    }
}

/// `Code.exe` → `Code`. The system's own (`System`, `Registry`) have no
/// extension.
fn program(image: &str) -> String {
    let lower = image.to_ascii_lowercase();
    match lower.strip_suffix(".exe") {
        Some(_) => image[..image.len() - 4].to_string(),
        None => image.to_string(),
    }
}

/// `C:\Program Files\App\App.exe` → `App`
fn file_name(path: &str) -> String {
    program(path.rsplit('\\').next().unwrap_or(path))
}

/// The program's whole path, if Windows lets it be asked.
fn path(pid: u32) -> Option<String> {
    // SAFETY: the handle is closed when `Handle` drops; the buffer is as
    // long as said.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let h = Handle(h);
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        if QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// `GPU Engine` and `GPU Process Memory`, one instance per process and
/// engine.
struct GpuQuery {
    query: PDH_HQUERY,
    engines: PDH_HCOUNTER,
    memory: PDH_HCOUNTER,
}

/// What each process does with the GPU, by pid.
struct GpuUses {
    /// `None` on the first reading.
    engines: Option<HashMap<u32, [f64; 4]>>,
    vram: HashMap<u32, u64>,
}

impl GpuUses {
    fn of(&self, pid: u32) -> GpuUse {
        GpuUse {
            engines: self
                .engines
                .as_ref()
                .map(|e| e.get(&pid).copied().unwrap_or_default()),
            vram: self.vram.get(&pid).copied().unwrap_or(0),
        }
    }
}

impl GpuQuery {
    fn open() -> Option<GpuQuery> {
        let mut q = GpuQuery {
            query: null_mut(),
            engines: null_mut(),
            memory: null_mut(),
        };
        // SAFETY: `q.query` outlives the call, which fills it; from then on
        // `Drop` closes it, also when a counter cannot be added.
        unsafe {
            if PdhOpenQueryW(null(), 0, &mut q.query) != 0 {
                return None;
            }
            q.engines = add(q.query, r"\GPU Engine(*)\Utilization Percentage").ok()?;
            q.memory = add(q.query, r"\GPU Process Memory(*)\Dedicated Usage").ok()?;
        }
        Some(q)
    }

    /// `rates`: whether a collect came before this one.
    fn read(&self, rates: bool) -> Option<GpuUses> {
        // SAFETY: the query and its counters are open while `self` lives.
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return None;
            }
            let memory = values(self.memory).ok()?;
            let engines = match rates {
                true => Some(by_engine(&values(self.engines).ok()?)),
                false => None,
            };
            Some(GpuUses {
                engines,
                vram: by_pid(&memory),
            })
        }
    }
}

impl Drop for GpuQuery {
    fn drop(&mut self) {
        if !self.query.is_null() {
            // SAFETY: opened in `open`, closed only here.
            unsafe { PdhCloseQuery(self.query) };
        }
    }
}

/// The engine's kind, as in `Engine::ALL`. Others (`Security`, `Timer`) are
/// not counted, as Task Manager does not show them.
fn kind(engtype: &str) -> Option<usize> {
    let engine = match engtype {
        "3D" => Engine::Graphics,
        e if e.starts_with("Compute") => Engine::Compute,
        e if e.starts_with("Video") => Engine::Video,
        e if e.starts_with("Copy") => Engine::Copy,
        _ => return None,
    };
    Engine::ALL.iter().position(|&e| e == engine)
}

/// Each process' busiest engine of each kind, in %.
fn by_engine(v: &Values) -> HashMap<u32, [f64; 4]> {
    let mut out: HashMap<u32, [f64; 4]> = HashMap::new();
    for (instance, load) in v {
        let Some((pid, engtype)) = engine(instance) else {
            continue;
        };
        if let Some(k) = kind(engtype) {
            let e = &mut out.entry(pid).or_default()[k];
            *e = e.max(load.clamp(0.0, 100.0));
        }
    }
    out
}

/// `pid_1234_luid_0x0_0x179CE_phys_0` → its bytes, added up for every GPU.
fn by_pid(v: &Values) -> HashMap<u32, u64> {
    let mut out = HashMap::new();
    for (instance, bytes) in v {
        let pid = instance
            .strip_prefix("pid_")
            .and_then(|r| r.split('_').next());
        if let Some(pid) = pid.and_then(|p| p.parse().ok()) {
            *out.entry(pid).or_default() += *bytes as u64;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_entry_is_as_long_as_windows_says() {
        use windows_sys::Win32::System::WindowsProgramming::SYSTEM_PROCESS_INFORMATION;
        assert_eq!(size_of::<Entry>(), size_of::<SYSTEM_PROCESS_INFORMATION>());
        assert_eq!(std::mem::offset_of!(Entry, name_len), 56);
        assert_eq!(
            std::mem::offset_of!(Entry, read_bytes),
            size_of::<Entry>() - 24
        );
    }

    #[test]
    fn a_share_is_of_every_cpu() {
        // a whole core of 16 for 2 s
        assert_eq!(cpu_share(0, 20_000_000, 2.0, 16), 6.25);
        assert_eq!(cpu_share(100, 50, 2.0, 16), 0.0, "time never goes back");
        assert_eq!(cpu_share(0, u64::MAX / 2, 2.0, 16), 100.0);
        let io = io_rate((100, 200), (1100, 200), 2.0);
        assert_eq!((io.read, io.written), (500.0, 0.0));
    }

    #[test]
    fn names_lose_their_extension() {
        assert_eq!(program("Code.exe"), "Code");
        assert_eq!(program("SYSTEMSETTINGS.EXE"), "SYSTEMSETTINGS");
        assert_eq!(program("Registry"), "Registry");
        assert_eq!(file_name(r"C:\Program Files\Steam\steam.exe"), "steam");
        assert!(inside(r"C:\WINDOWS\system32", r"C:\Windows"));
        assert!(inside(r"C:\Windows", r"C:\Windows\"));
        assert!(!inside(r"C:\WindowsApps\x", r"C:\Windows"));
    }

    #[test]
    fn engines_are_told_by_kind_and_memory_by_process() {
        let v: Values = [
            ("pid_10_luid_0x0_0x1_phys_0_eng_0_engtype_3D", 40.0),
            ("pid_10_luid_0x0_0x1_phys_0_eng_1_engtype_Copy", 3.0),
            ("pid_10_luid_0x0_0x1_phys_0_eng_2_engtype_Copy", 7.0),
            ("pid_10_luid_0x0_0x1_phys_0_eng_3_engtype_VideoDecode", 2.0),
            ("pid_10_luid_0x0_0x1_phys_0_eng_4_engtype_Security", 90.0),
            ("pid_20_luid_0x0_0x1_phys_0_eng_5_engtype_Compute 0", 120.0),
        ]
        .map(|(n, v)| (n.to_string(), v))
        .into();
        let e = by_engine(&v);
        assert_eq!(e[&10], [40.0, 0.0, 2.0, 7.0], "the busiest of each kind");
        assert_eq!(e[&20], [0.0, 100.0, 0.0, 0.0]);
        let m: Values = [
            ("pid_10_luid_0x0_0x1_phys_0", 1000.0),
            ("pid_10_luid_0x0_0x2_phys_0", 24.0),
            ("_Total", 5.0),
        ]
        .map(|(n, v)| (n.to_string(), v))
        .into();
        assert_eq!(by_pid(&m), HashMap::from([(10, 1024)]));
    }

    /// Runs against the real system: what any Windows has.
    #[test]
    fn it_reads_this_pc() {
        let mut r = Reader::new();
        let ask = Ask { cpus: 16, io: true };
        let first = r.read(1000.0, ask).unwrap();
        assert!(first.len() > 20);
        assert!(first.iter().all(|p| p.pid != 0 && p.cpu.is_none()));
        let me = first
            .iter()
            .find(|p| p.pid == std::process::id() as i32)
            .unwrap();
        assert!(me.exe.is_some() && me.mem.is_some_and(|m| m > 0));
        assert!(
            first
                .iter()
                .any(|p| p.name == "System" && p.exe.is_none() && p.system)
        );
        assert!(!me.system && me.folder.is_some());
        std::thread::sleep(std::time::Duration::from_millis(300));
        let second = r.read(1000.5, ask).unwrap();
        let me = second
            .iter()
            .find(|p| p.pid == std::process::id() as i32)
            .unwrap();
        assert!(me.cpu.is_some_and(|c| (0.0..=100.0).contains(&c)));
        assert!(me.io.is_some());
        assert!(
            second
                .iter()
                .all(|p| p.cpu.is_some() || !first.iter().any(|f| f.pid == p.pid))
        );
    }
}
