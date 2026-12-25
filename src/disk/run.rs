//! A scan as a process of its own (`--scan`), and the thread of the app that
//! starts it, listens to it and reads what it saved.
//!
//! The process says a line at a time on its standard output:
//!
//! | line | |
//! |---|---|
//! | `walking \t files \t bytes \t used` | every 250 ms; `used` is what the filesystems say |
//! | `busy` | another one is at it |
//! | `saved` | the last line |
//! | `unsaved \t why` | the scan could not be written: its text follows |
//!
//! When nobody reads them any more it ends, without saving anything.

use super::Scan;
use super::growth::{Growth, Period, growth};
use super::store::{self, Saved};
use crate::data::space;
use std::path::Path;
use std::sync::Arc;

/// What the app asks of the disk's thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// The saved scans and the free space's last days.
    Load,
    Scan,
    Cancel,
}

/// What it answers.
#[derive(Clone, Debug, PartialEq)]
pub enum Report {
    /// The newest scan; `None` when there is not one yet.
    Found(Option<Arc<Found>>),
    /// The free space of the last two days.
    Space(Vec<space::Row>),
    Walking(Walking),
    Ended(End),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Walking {
    pub files: u64,
    pub bytes: u64,
    /// What it should come near to.
    pub used: u64,
}

/// How a scan ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    Saved,
    /// Done, and on the screen only. Why it was not written.
    Unsaved(Unsaved),
    Cancelled,
    /// Another aegis is scanning.
    Busy,
    /// It ended before its time.
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unsaved {
    Full,
    Denied,
    Other(String),
}

/// A scan, and what grew until it.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub scan: Scan,
    /// In the order of `Period::ALL`; `None` without an older one.
    pub growth: [Option<Growth>; 3],
    /// How many scans are saved, and their bytes.
    pub kept: (usize, u64),
}

impl Found {
    /// `scan` against the saved ones that are older.
    fn new(scan: Scan, saved: &[Saved]) -> Found {
        let mut older: Vec<Saved> = saved.iter().filter(|s| s.at < scan.at).cloned().collect();
        let growth = Period::ALL.map(|period| {
            // a damaged one leaves its place to the next closest
            loop {
                let dates: Vec<i64> = older.iter().map(|s| s.at).collect();
                let at = period.closest(&dates, scan.at)?;
                let i = dates.iter().position(|&d| d == at)?;
                match store::load(&older[i].path) {
                    Some(old) => return Some(growth(&old, &scan)),
                    None => older.remove(i),
                };
            }
        });
        let kept = (saved.len(), saved.iter().map(|s| s.bytes).sum());
        Found { scan, growth, kept }
    }

    /// The newest saved scan that is whole and not from the future (a clock
    /// that was ahead).
    pub fn newest(saved: &[Saved], now: i64) -> Option<Found> {
        let past = saved.iter().rev().filter(|s| s.at <= now);
        let scan = past.filter_map(|s| store::load(&s.path)).next()?;
        Some(Found::new(scan, saved))
    }
}

/// Where the scans are, under aegis' data.
pub fn folder(data: &Path) -> std::path::PathBuf {
    data.join("scans")
}

#[cfg(any(target_os = "linux", windows))]
pub use process::{child, spawn, spawn_with};

/// Nobody scans here: the thread that would is not there.
#[cfg(not(any(target_os = "linux", windows)))]
pub fn spawn(
    _: std::sync::mpsc::Sender<crate::app::ModuleEvent>,
    _: std::path::PathBuf,
) -> std::sync::mpsc::Sender<Ask> {
    std::sync::mpsc::channel().0
}

#[cfg(any(target_os = "linux", windows))]
mod process {
    use super::{Ask, End, Found, Report, Unsaved, Walking, folder};
    use crate::app::ModuleEvent;
    use crate::data::clock::{Clock, SystemClock, local_tz};
    use crate::data::space;
    use crate::disk::Scan;
    use crate::disk::scan::{Progress, here, scan, used};
    use crate::disk::store::{self, Saved};
    use std::fs::{File, TryLockError};
    use std::io::{self, BufRead, BufReader, Read, Write};
    use std::path::{Path, PathBuf};
    use std::process::{Child, ChildStdout, Command, Stdio};
    use std::sync::atomic::Ordering::Relaxed;
    use std::sync::mpsc::{Sender, channel};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    const TELL: Duration = Duration::from_millis(250);

    /// One line for whoever started the scan; false when nobody listens.
    fn say(line: &str) -> bool {
        let mut out = io::stdout().lock();
        writeln!(out, "{line}").and_then(|()| out.flush()).is_ok()
    }

    /// `--scan`. Returns the exit code.
    pub fn child(data: &Path) -> i32 {
        lowest();
        let dir = folder(data);
        let _ = std::fs::create_dir_all(data);
        private(&dir);
        // held until the process ends, however it does; without a folder to
        // hold it in there is nothing to write either
        let lock = File::create(dir.join("lock"));
        if let Ok(f) = &lock
            && let Err(TryLockError::WouldBlock) = f.try_lock()
        {
            say("busy");
            return 1;
        }

        let roots = here();
        if roots.enter.is_empty() {
            eprintln!("no mount to scan");
            return 1;
        }
        let used = || used(&roots);
        let before = used();
        let progress = Progress::default();
        let tell = || {
            let (files, bytes) = (progress.files.load(Relaxed), progress.bytes.load(Relaxed));
            say(&format!("walking\t{files}\t{bytes}\t{before}"))
        };
        let mut heard = tell();
        let mut found = std::thread::scope(|s| {
            let walk = s.spawn(|| scan(&roots, &progress));
            let mut last = Instant::now();
            while heard && !walk.is_finished() {
                std::thread::sleep(Duration::from_millis(20));
                if last.elapsed() >= TELL {
                    last = Instant::now();
                    heard = tell();
                }
            }
            progress.stop.store(!heard, Relaxed);
            walk.join().unwrap()
        });
        // the last look at whether anybody waits for it
        if !heard || !tell() {
            return 1;
        }
        let now = SystemClock.now();
        found.at = now.timestamp();
        found.used = used();
        match store::save(&dir, &found) {
            Ok(_) => {
                store::prune(&dir, &now.with_timezone(&local_tz()));
                say("saved");
                0
            }
            Err(e) => {
                let why = match e.kind() {
                    io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => "full".into(),
                    io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
                        "denied".into()
                    }
                    _ => e.to_string(),
                };
                say(&format!("unsaved\t{why}"));
                let _ = io::stdout().write_all(store::text(&found).as_bytes());
                1
            }
        }
    }

    /// The scan that is running.
    #[derive(Default)]
    struct Running {
        child: Option<Child>,
        cancelled: bool,
    }

    /// Starts the disk's thread. `data` is aegis' data folder.
    pub fn spawn(tx: Sender<ModuleEvent>, data: PathBuf) -> Sender<Ask> {
        spawn_with(tx, data, itself())
    }

    /// The same, with the program that scans.
    pub fn spawn_with(tx: Sender<ModuleEvent>, data: PathBuf, program: PathBuf) -> Sender<Ask> {
        let (ask, asked) = channel();
        let again = ask.clone();
        std::thread::spawn(move || {
            let running = Arc::new(Mutex::new(Running::default()));
            let mut shown: Option<Vec<Saved>> = None;
            for order in asked {
                let ok = match order {
                    Ask::Load => load(&tx, &data, &mut shown),
                    Ask::Scan => start(&tx, &data, &program, &running, &again),
                    Ask::Cancel => {
                        let mut r = running.lock().unwrap();
                        r.cancelled = true;
                        if let Some(c) = &mut r.child {
                            let _ = c.kill();
                        }
                        true
                    }
                };
                if !ok {
                    return; // the app is gone
                }
            }
        });
        ask
    }

    fn send(tx: &Sender<ModuleEvent>, report: Report) -> bool {
        tx.send(ModuleEvent::Scan(report)).is_ok()
    }

    /// Reads what is saved. `shown` is the list that was last read: the scans
    /// are read again only when it changed.
    fn load(tx: &Sender<ModuleEvent>, data: &Path, shown: &mut Option<Vec<Saved>>) -> bool {
        const KEPT: i64 = 8 * 24 * 3600; // Disk tells the last week
        let now = SystemClock.now().timestamp();
        let mut rows = space::load(data, now);
        rows.retain(|r| now - r.t <= KEPT);
        rows.shrink_to_fit();
        let saved = store::list(&folder(data));
        let mut ok = send(tx, Report::Space(rows));
        if shown.as_ref() != Some(&saved) {
            let found = Found::newest(&saved, now).map(Arc::new);
            ok &= send(tx, Report::Found(found));
            *shown = Some(saved);
        }
        ok
    }

    fn start(
        tx: &Sender<ModuleEvent>,
        data: &Path,
        program: &Path,
        running: &Arc<Mutex<Running>>,
        ask: &Sender<Ask>,
    ) -> bool {
        let mut r = running.lock().unwrap();
        if r.child.is_some() {
            return true;
        }
        let mut command = Command::new(program);
        command
            .arg("--scan")
            .env("AEGIS_DATA", data)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        quiet(&mut command);
        let child = command.spawn();
        let Ok(mut child) = child else {
            return send(tx, Report::Ended(End::Failed));
        };
        let out = child.stdout.take().expect("it was asked for");
        *r = Running {
            child: Some(child),
            cancelled: false,
        };
        drop(r);
        let (tx, data, ask) = (tx.clone(), data.to_path_buf(), ask.clone());
        let running = running.clone();
        std::thread::spawn(move || {
            let (mut end, unsaved) = listen(&tx, out);
            let mut r = running.lock().unwrap();
            if let Some(mut c) = r.child.take() {
                let _ = c.wait();
            }
            if r.cancelled && end == End::Failed {
                end = End::Cancelled;
            }
            drop(r);
            if let Some(scan) = unsaved {
                let found = Found::new(scan, &store::list(&folder(&data)));
                send(&tx, Report::Found(Some(Arc::new(found))));
            }
            if end == End::Saved {
                let _ = ask.send(Ask::Load);
            }
            send(&tx, Report::Ended(end));
        });
        true
    }

    /// Passes on what the scan says until it ends: how, and the scan itself
    /// when it was not saved.
    fn listen(tx: &Sender<ModuleEvent>, out: ChildStdout) -> (End, Option<Scan>) {
        let mut out = BufReader::new(out);
        let mut line = String::new();
        loop {
            line.clear();
            if !matches!(out.read_line(&mut line), Ok(1..)) {
                return (End::Failed, None);
            }
            // a batch file's `echo` ends it in `\r\n`
            let mut f = line.trim_end_matches(['\n', '\r']).split('\t');
            match f.next() {
                Some("walking") => {
                    let mut n = || f.next().and_then(|v| v.parse().ok()).unwrap_or(0);
                    let walking = Walking {
                        files: n(),
                        bytes: n(),
                        used: n(),
                    };
                    if !send(tx, Report::Walking(walking)) {
                        return (End::Failed, None);
                    }
                }
                Some("busy") => return (End::Busy, None),
                Some("saved") => return (End::Saved, None),
                Some("unsaved") => {
                    let why = match f.next().unwrap_or("") {
                        "full" => Unsaved::Full,
                        "denied" => Unsaved::Denied,
                        other => Unsaved::Other(other.into()),
                    };
                    let mut text = String::new();
                    let _ = out.read_to_string(&mut text);
                    return match store::parse(&text) {
                        Some(scan) => (End::Unsaved(why), Some(scan)),
                        None => (End::Failed, None),
                    };
                }
                _ => {}
            }
        }
    }

    /// Of this thread, and of those it starts: the walk waits for everything
    /// else, its disk reads too.
    #[cfg(target_os = "linux")]
    fn lowest() {
        let _ = rustix::process::nice(19);
    }

    /// The whole process, its disk reads too. But not slowed down by
    /// Windows 11's efficiency mode (EcoQoS), which it may be given while
    /// aegis is hidden or mini: it already yields to everything else, and
    /// slower it would only take longer on a CPU nobody uses.
    #[cfg(windows)]
    fn lowest() {
        use windows_sys::Win32::System::Threading::{
            GetCurrentProcess, PROCESS_MODE_BACKGROUND_BEGIN,
            PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling, SetPriorityClass,
            SetProcessInformation,
        };
        let full_speed = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: 0,
        };
        // SAFETY: the pseudo handle of this process needs no closing, and
        // the state is as long as it is said to be.
        unsafe {
            SetPriorityClass(GetCurrentProcess(), PROCESS_MODE_BACKGROUND_BEGIN);
            SetProcessInformation(
                GetCurrentProcess(),
                ProcessPowerThrottling,
                (&raw const full_speed).cast(),
                size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            );
        }
    }

    /// The scans' folder, for the user's eyes only: they have the names of
    /// their folders.
    #[cfg(target_os = "linux")]
    fn private(dir: &Path) {
        use std::os::unix::fs::DirBuilderExt;
        let _ = std::fs::DirBuilder::new().mode(0o700).create(dir);
    }

    /// Under the user's `AppData\Local`, which only they and the system may
    /// read, and what is made in it inherits that.
    #[cfg(windows)]
    fn private(dir: &Path) {
        let _ = std::fs::create_dir(dir);
    }

    /// Itself, even if the file was replaced by an update since it started.
    #[cfg(target_os = "linux")]
    fn itself() -> PathBuf {
        "/proc/self/exe".into()
    }

    #[cfg(windows)]
    fn itself() -> PathBuf {
        std::env::current_exe().unwrap_or_else(|_| "aegis-app.exe".into())
    }

    #[cfg(target_os = "linux")]
    fn quiet(_: &mut Command) {}

    /// Without a console window, when the program is `aegis.exe`.
    #[cfg(windows)]
    fn quiet(command: &mut Command) {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
}
