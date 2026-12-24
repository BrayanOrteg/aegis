//! Processes into apps, one row each: what a person would call a program.
//!
//! The first rule that applies wins:
//!
//! 1. A job in a terminal: a process group with a terminal that is not the
//!    shell's own.
//! 2. A Steam game: everything under Steam's `reaper`.
//! 3. A child of a job or a game goes with it, wherever it runs.
//! 4. The systemd unit: an app's scope or a service. What runs in a scope
//!    that names no app goes with the process that started it.
//! 5. The rest, with the kernel and what no row can tell: "otros".
//!
//! Nothing here reads anything: it is a function of the list.

use super::proc::{Engine, Proc};
use super::{DiskIo, Sample};
use std::collections::{BTreeMap, HashMap};

mod windows;

/// Whose ideas group the processes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rules {
    /// Terminals' jobs, Steam's games, systemd's units.
    Linux,
    /// Who started what, and where each program lives (`windows`).
    Windows,
}

impl Rules {
    pub const HERE: Rules = if cfg!(windows) {
        Rules::Windows
    } else {
        Rules::Linux
    };
}

/// What tells a row from the others, from one reading to the next.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Key {
    /// A process group.
    Job(i32),
    /// The pid of the game's `reaper`.
    Game(i32),
    /// The app's name: its windows are one row, whatever their units.
    Unit(String),
    /// Windows' own processes, in one row.
    System,
    Rest,
}

/// One row. A value is the sum of its processes' that could be read, and
/// `None` when none could.
#[derive(Clone, Debug, PartialEq)]
pub struct App {
    pub key: Key,
    pub name: String,
    pub cpu: Option<f64>,
    /// CPU time of its living processes, in seconds.
    pub time: Option<f64>,
    pub mem: Option<u64>,
    /// Its busiest engine, and how busy.
    pub gpu: Option<f64>,
    pub engine: Option<Engine>,
    pub vram: Option<u64>,
    pub io: Option<DiskIo>,
    pub procs: Vec<Proc>,
}

/// What the whole PC uses: the rest is this minus the rows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Totals {
    pub cpu: Option<f64>,
    pub mem: Option<u64>,
    pub gpu: Option<f64>,
    pub vram: Option<u64>,
    pub io: Option<DiskIo>,
}

impl From<&Sample> for Totals {
    fn from(s: &Sample) -> Totals {
        Totals {
            cpu: s.cpu.load,
            mem: s.ram.used,
            gpu: s.gpu.load,
            vram: s.gpu.vram_used,
            io: s.disk_io,
        }
    }
}

/// The apps, in no particular order, and "otros" at the end, always. With
/// it, the rows of a column add up to its total.
pub fn group(procs: &[Proc], totals: &Totals) -> Vec<App> {
    group_as(Rules::HERE, procs, totals)
}

/// `group`, by the rules of either system.
pub fn group_as(rules: Rules, procs: &[Proc], totals: &Totals) -> Vec<App> {
    let by_pid: HashMap<i32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
    let units = Units::new(procs, &by_pid);
    let mut rows: BTreeMap<Key, Vec<Proc>> = BTreeMap::new();
    for p in procs {
        let key = match rules {
            Rules::Linux => key(p, &by_pid, &units),
            Rules::Windows => windows::key(p, &by_pid),
        };
        rows.entry(key).or_default().push(p.clone());
    }
    let rest = rows.remove(&Key::Rest).unwrap_or_default();
    let mut apps: Vec<App> = rows.into_iter().map(|(k, p)| row(k, p)).collect();
    apps.push(others(rest, &apps, totals));
    apps
}

/// `p` and its ancestors, nearest first. A list read while processes come
/// and go may have a loop: it stops.
pub(super) fn line<'a>(
    p: &'a Proc,
    by_pid: &'a HashMap<i32, &'a Proc>,
) -> impl Iterator<Item = &'a Proc> + 'a {
    std::iter::successors(Some(p), |p| by_pid.get(&p.ppid).copied()).take(64)
}

fn key(p: &Proc, by_pid: &HashMap<i32, &Proc>, units: &Units) -> Key {
    let started = |p: &Proc| {
        if p.tty != 0 && p.pgrp != p.session {
            Some(Key::Job(p.pgrp))
        } else {
            p.game.then_some(Key::Game(p.pid))
        }
    };
    line(p, by_pid)
        .find_map(started)
        .or_else(|| units.name(&p.unit))
        .unwrap_or(Key::Rest)
}

/// The name of each unit that names something.
struct Units<'a>(HashMap<&'a str, String>);

impl<'a> Units<'a> {
    fn new(procs: &'a [Proc], by_pid: &'a HashMap<i32, &'a Proc>) -> Units<'a> {
        let mut names: HashMap<&str, String> = HashMap::new();
        for p in procs {
            // The first process of a unit, the oldest, names it.
            if !names.contains_key(p.unit.as_str())
                && let Some(id) = unit_id(&p.unit)
            {
                let first = procs
                    .iter()
                    .filter(|q| q.unit == p.unit)
                    .min_by_key(|q| (q.start, q.pid));
                names.insert(&p.unit, unit_name(&id, first));
            }
        }
        // A scope that says nothing (a terminal's, inside another program) is
        // of whoever started its processes, even the ones left without a
        // parent. systemd adopts those, it did not start them.
        let started = |p: &'a Proc| {
            line(p, by_pid)
                .filter(|q| !q.unit.ends_with("/init.scope"))
                .find_map(|q| names.get(q.unit.as_str()).cloned())
        };
        let nameless: HashMap<&str, String> = procs
            .iter()
            .filter(|p| !names.contains_key(p.unit.as_str()))
            .filter_map(|p| Some((p.unit.as_str(), started(p)?)))
            .collect();
        names.extend(nameless);
        // One program in two units: a launcher made one, and the program
        // moved some of its processes to another. The parent's name stays.
        let mut same: Vec<(&str, &str)> = Vec::new();
        for p in procs {
            if let Some(parent) = by_pid.get(&p.ppid)
                && parent.unit != p.unit
                && p.exe.is_some()
                && p.exe == parent.exe
                && is_app(&p.unit)
                && is_app(&parent.unit)
            {
                same.push((&p.unit, &parent.unit));
            }
        }
        for (child, parent) in same {
            if let Some(name) = names.get(parent).cloned() {
                names.insert(child, name);
            }
        }
        Units(names)
    }

    fn name(&self, unit: &str) -> Option<Key> {
        self.0.get(unit).cloned().map(Key::Unit)
    }
}

/// The last part of a cgroup's path that is a unit. A service may have more
/// cgroups inside; `user@1000.service` has the whole session, so it says
/// nothing.
fn unit_file(path: &str) -> Option<&str> {
    path.rsplit('/')
        .find(|u| u.ends_with(".scope") || u.ends_with(".service"))
        .filter(|u| !u.starts_with("user@"))
}

fn is_app(path: &str) -> bool {
    unit_file(path).is_some_and(|u| u.starts_with("app-"))
}

/// What the unit's file name says it is: `app-niri-firefox-11754.scope` is
/// `firefox`. A scope is named by whoever made it, so only an app's says
/// something; systemd's own is `init.scope`.
fn unit_id(path: &str) -> Option<String> {
    let file = unit_file(path)?;
    if file == "init.scope" {
        return Some("systemd".into());
    }
    let (name, scope) = match file.strip_suffix(".scope") {
        Some(name) => (name, true),
        None => (file.strip_suffix(".service")?, false),
    };
    // `name@instance`
    let name = name.split('@').next()?;
    let id = match name.strip_prefix("app-") {
        // `app[-launcher]-name-random.scope`, `app[-launcher]-name.service`:
        // a dash inside a name is written `\x2d`
        Some(app) => {
            let app = if scope { app.rsplit_once('-')?.0 } else { app };
            app.rsplit_once('-').map_or(app, |(_, name)| name)
        }
        None if scope => return None,
        // started on D-Bus: `dbus-:1.32-org.a11y.atspi.Registry`
        None => match name.strip_prefix("dbus-:") {
            Some(bus) => bus.split_once('-').map_or(bus, |(_, name)| name),
            None => name,
        },
    };
    let id = unescape(id);
    (!id.is_empty()).then_some(id)
}

/// `gpu\x2dscreen\x2drecorder` → `gpu-screen-recorder`
fn unescape(s: &str) -> String {
    let mut out = Vec::new();
    let mut b = s.as_bytes();
    while let Some((&c, rest)) = b.split_first() {
        let hex = rest
            .strip_prefix(b"x")
            .and_then(|r| std::str::from_utf8(r.get(..2)?).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(v) if c == b'\\' => {
                out.push(v);
                b = &rest[3..];
            }
            _ => {
                out.push(c);
                b = rest;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `firefox` is already a name. `org.chromium.Chromium` is not: Brave's unit
/// says that too. Then it is the program's own name, or the last part when
/// the program says nothing (Python, a sandbox).
fn unit_name(id: &str, first: Option<&Proc>) -> String {
    if id.split('.').count() < 3 {
        return id.to_string();
    }
    let exe = first
        .filter(|p| p.script.is_none())
        .and_then(|p| p.exe.clone())
        .filter(|e| e != "bwrap" && !interpreter(e));
    exe.unwrap_or_else(|| id.rsplit('.').next().unwrap_or(id).to_string())
}

/// Whether the program says nothing of what it runs.
pub fn interpreter(exe: &str) -> bool {
    const NAMES: [&str; 12] = [
        "python", "node", "bash", "sh", "dash", "zsh", "fish", "perl", "ruby", "java", "deno",
        "bun",
    ];
    // `python3.14`
    let name = exe.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    NAMES.contains(&name)
}

fn row(key: Key, procs: Vec<Proc>) -> App {
    let name = match &key {
        Key::Unit(name) => name.clone(),
        Key::Game(_) => {
            let biggest = procs.iter().max_by_key(|p| p.mem.unwrap_or(0));
            biggest.map_or_else(String::new, |p| p.name.clone())
        }
        Key::Job(group) => {
            // its leader, or the oldest of those left
            let in_group = procs.iter().filter(|p| p.pgrp == *group);
            let first = in_group.min_by_key(|p| (p.pid != *group, p.start, p.pid));
            first.map_or_else(String::new, |p| {
                p.script.clone().unwrap_or_else(|| p.name.clone())
            })
        }
        Key::System => "Windows".into(),
        Key::Rest => "otros / sin acceso".into(),
    };
    let (gpu, engine) = busiest(&procs);
    App {
        key,
        name,
        cpu: sum(procs.iter().map(|p| p.cpu)),
        time: sum(procs.iter().map(|p| Some(p.time))),
        mem: sum(procs.iter().map(|p| p.mem)),
        gpu,
        engine,
        vram: sum(procs.iter().map(|p| p.gpu.map(|g| g.vram))),
        io: io(procs.iter().map(|p| p.io)),
        procs,
    }
}

/// The sum of what could be read.
fn sum<T: std::iter::Sum<T>>(values: impl Iterator<Item = Option<T>>) -> Option<T> {
    let mut any = false;
    let total = values.flatten().inspect(|_| any = true).sum();
    any.then_some(total)
}

fn io(values: impl Iterator<Item = Option<DiskIo>> + Clone) -> Option<DiskIo> {
    Some(DiskIo {
        read: sum(values.clone().map(|v| Some(v?.read)))?,
        written: sum(values.map(|v| Some(v?.written)))?,
    })
}

/// The engine these processes keep busiest, between all of them, and how
/// busy in %. No engine when they do not use the GPU.
fn busiest(procs: &[Proc]) -> (Option<f64>, Option<Engine>) {
    let engine = |i: usize| sum(procs.iter().map(|p| Some(p.gpu?.engines?[i])));
    let (load, engine) = Engine::ALL
        .into_iter()
        .enumerate()
        .filter_map(|(i, e)| Some((engine(i)?, e)))
        // the first of two equal ones
        .fold((None, None), |best: (Option<f64>, _), (load, e)| {
            if best.0.is_none_or(|b| load > b) {
                (Some(load), Some(e))
            } else {
                best
            }
        });
    (
        load.map(|l| l.min(100.0)),
        engine.filter(|_| load > Some(0.0)),
    )
}

/// What no row can tell: each total minus the rows, never under zero. A
/// column without a total has no rest either.
fn others(procs: Vec<Proc>, rows: &[App], totals: &Totals) -> App {
    let left = |total: Option<f64>, of: fn(&App) -> Option<f64>| {
        let used: f64 = rows.iter().filter_map(of).sum();
        total.map(|t| (t - used).max(0.0))
    };
    let bytes = |total: Option<u64>, of: fn(&App) -> Option<u64>| {
        let used: u64 = rows.iter().filter_map(of).sum();
        total.map(|t| t.saturating_sub(used))
    };
    App {
        cpu: left(totals.cpu, |a| a.cpu),
        time: None,
        mem: bytes(totals.mem, |a| a.mem),
        gpu: left(totals.gpu, |a| a.gpu),
        engine: None,
        vram: bytes(totals.vram, |a| a.vram),
        io: totals.io.map(|t| DiskIo {
            read: left(Some(t.read), |a| Some(a.io?.read)).unwrap_or(0.0),
            written: left(Some(t.written), |a| Some(a.io?.written)).unwrap_or(0.0),
        }),
        ..row(Key::Rest, procs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_unit_says_what_it_is() {
        let id = |u: &str| unit_id(&format!("/user.slice/app.slice/{u}"));
        for (unit, name) in [
            ("app-niri-firefox-11754.scope", Some("firefox")),
            ("app-discord-3518.scope", Some("discord")),
            ("app-dms-discord-mxmhnselznug.scope", Some("discord")),
            (r"app-dms-orca\x2dide-mxmhnqbzaog8.scope", Some("orca-ide")),
            (
                r"app-gpu\x2dscreen\x2drecorder\x2dui@autostart.service",
                Some("gpu-screen-recorder-ui"),
            ),
            (
                "dbus-:1.32-org.a11y.atspi.Registry@0.service",
                Some("org.a11y.atspi.Registry"),
            ),
            ("pipewire-pulse.service", Some("pipewire-pulse")),
            ("systemd-udevd.service/udev", Some("systemd-udevd")),
            ("init.scope", Some("systemd")),
            ("session-4.scope", None),
            ("docker-0f3a.scope", None),
            ("app.slice", None),
            ("app-x.scope", None),
        ] {
            assert_eq!(id(unit).as_deref(), name, "{unit}");
        }
        assert_eq!(unit_id(""), None);
    }

    #[test]
    fn a_broken_escape_is_left_alone() {
        assert_eq!(unescape(r"a\x2"), r"a\x2");
        assert_eq!(unescape(r"a\xzz\"), r"a\xzz\");
        assert_eq!(unescape(r"\x2d"), "-");
    }

    #[test]
    fn interpreters_with_their_version() {
        assert!(interpreter("python3.14") && interpreter("node") && interpreter("bash"));
        assert!(!interpreter("claude") && !interpreter("pythonista"));
    }
}
