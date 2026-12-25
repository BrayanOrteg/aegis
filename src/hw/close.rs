//! Closing an app: who may be closed, who gets the signal, and sending it.
//!
//! The first part is pure: it decides from the list of apps. The second one
//! sends the order (signals on Linux, `close::windows` on Windows) in a
//! thread of its own, so it works even while a GPU that does not answer
//! holds the hardware's thread.

use super::apps::{App, Key, line};
use super::proc::Proc;
use std::collections::{HashMap, HashSet};

/// A process for good: its pid may be another's later, with another start.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Id {
    pub pid: i32,
    pub start: u64,
}

impl From<&Proc> for Id {
    fn from(p: &Proc) -> Id {
        Id {
            pid: p.pid,
            start: p.start,
        }
    }
}

/// Who is asking, and where.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Context {
    /// aegis' own pid.
    pub me: i32,
    pub uid: u32,
    /// The compositor's pid, when there is one.
    pub compositor: Option<i32>,
}

/// Why an app cannot be closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// "otros" is not an app.
    Rest,
    /// It is aegis, or aegis runs inside it.
    Aegis,
    /// The desktop's session: without it everything else closes too.
    Session,
    /// Every X11 app draws through it.
    XServer,
    OtherUser,
    /// Windows' own processes.
    System,
}

/// Whether `app`, one of `apps`, may be closed.
pub fn check(app: &App, apps: &[App], ctx: &Context) -> Result<(), Reason> {
    match app.key {
        Key::Rest => return Err(Reason::Rest),
        Key::System => return Err(Reason::System),
        _ => {}
    }
    let by_pid = by_pid(apps);
    let mine: HashSet<i32> = by_pid
        .get(&ctx.me)
        .map(|&p| line(p, &by_pid).map(|p| p.pid).collect())
        .unwrap_or_default();
    let any = |f: &dyn Fn(&Proc) -> bool| app.procs.iter().any(f);
    // before aegis' ancestors: the session is one of them
    if any(&|p| of_session(p, ctx)) {
        Err(Reason::Session)
    } else if any(&|p| p.pid == ctx.me || mine.contains(&p.pid)) {
        Err(Reason::Aegis)
    } else if any(&x_server) {
        Err(Reason::XServer)
    } else if targets(app).iter().all(|p| p.uid != ctx.uid) {
        Err(Reason::OtherUser)
    } else {
        Ok(())
    }
}

fn by_pid(apps: &[App]) -> HashMap<i32, &Proc> {
    let procs = apps.iter().flat_map(|a| &a.procs);
    procs.map(|p| (p.pid, p)).collect()
}

fn of_session(p: &Proc, ctx: &Context) -> bool {
    let file = p.unit.rsplit('/').next().unwrap_or_default();
    // What started the desktop from a text console, and waits for its end.
    let console = p.tty >> 8 == 4 && file.starts_with("session-");
    ctx.compositor == Some(p.pid)
        || ctx.compositor.is_some() && console
        || p.unit.contains("/session.slice/")
        || matches!(file, "init.scope" | "dbus.service" | "dbus-broker.service")
}

fn x_server(p: &Proc) -> bool {
    let exe = p.exe.as_deref().unwrap_or(&p.name);
    matches!(exe, "Xwayland" | "xwayland-satellite" | "Xorg")
}

/// The processes asked to end, so that the app closes in order:
///
/// - of an app, its roots: the rest are theirs to close. A shell is not: it
///   dies and leaves what it was running, so that is asked too (`steam.sh`,
///   `xdg-open`).
/// - of a terminal's job, its whole group, for the same reason.
/// - of a Steam game, all: its `reaper` leaves the game running too.
pub fn targets(app: &App) -> Vec<&Proc> {
    let procs = app.procs.iter();
    match app.key {
        Key::Job(group) => procs.filter(|p| p.pgrp == group).collect(),
        Key::Game(_) => procs.collect(),
        Key::Unit(_) => {
            let by_pid: HashMap<i32, &Proc> = procs.clone().map(|p| (p.pid, p)).collect();
            procs
                .filter(|p| line(p, &by_pid).skip(1).all(shell))
                .collect()
        }
        // Windows' own and what no row can tell are never closed
        Key::System | Key::Rest => Vec::new(),
    }
}

fn shell(p: &Proc) -> bool {
    const SHELLS: [&str; 6] = ["bash", "sh", "dash", "zsh", "fish", "ksh"];
    p.exe.as_deref().is_some_and(|e| SHELLS.contains(&e))
}

/// The jobs and games started from `app`, in rows of their own: a terminal
/// that closes takes them with it.
pub fn inside<'a>(app: &App, apps: &'a [App]) -> Vec<&'a App> {
    let by_pid = by_pid(apps);
    let here: HashSet<i32> = app.procs.iter().map(|p| p.pid).collect();
    apps.iter()
        .filter(|a| a.key != app.key && matches!(a.key, Key::Job(_) | Key::Game(_)))
        .filter(|a| {
            let mut procs = a.procs.iter();
            procs.any(|p| line(p, &by_pid).any(|q| here.contains(&q.pid)))
        })
        .collect()
}

/// What the app asks of the closing thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Order {
    pub key: Key,
    /// End them now, without asking.
    pub force: bool,
    /// Who gets the signal.
    pub to: Vec<Id>,
    /// Every process of the app: it is closed when none is left.
    pub all: Vec<Id>,
}

impl Order {
    /// Asks the app to close.
    pub fn ask(app: &App) -> Order {
        Order {
            key: app.key.clone(),
            force: false,
            to: targets(app).into_iter().map(Id::from).collect(),
            all: app.procs.iter().map(Id::from).collect(),
        }
    }

    /// Ends every process of the app.
    pub fn force(app: &App) -> Order {
        let all: Vec<Id> = app.procs.iter().map(Id::from).collect();
        Order {
            key: app.key.clone(),
            force: true,
            to: all.clone(),
            all,
        }
    }
}

/// What came of an order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Closed,
    /// Some of it is still there after `WAIT`.
    Alive,
    /// It had ended before the order.
    Gone,
    /// The system let none of the signals through.
    Denied,
}

#[cfg(target_os = "linux")]
pub use linux::{run, spawn};
#[cfg(windows)]
pub use windows::{run, spawn};

/// Nothing closes here yet: the orders are dropped.
#[cfg(not(any(target_os = "linux", windows)))]
pub fn spawn(
    _: std::sync::mpsc::Sender<crate::app::ModuleEvent>,
) -> std::sync::mpsc::Sender<Order> {
    std::sync::mpsc::channel().0
}

#[cfg(not(any(target_os = "linux", windows)))]
impl Context {
    pub fn here() -> Context {
        Context::default()
    }
}

#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
mod linux {
    use super::{Context, Id, Order, Outcome};
    use crate::app::ModuleEvent;
    use crate::hw::proc::linux::start;
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use rustix::fd::OwnedFd;
    use rustix::io::Errno;
    use rustix::process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal};
    use std::os::unix::net::UnixStream;
    use std::path::{Path, PathBuf};
    use std::sync::mpsc::{Sender, channel};
    use std::time::{Duration, Instant};

    /// How long an app has to close before it "does not answer".
    const WAIT: Duration = Duration::from_secs(5);

    impl Context {
        /// This process, its user and the compositor it draws on.
        pub fn here() -> Context {
            Context {
                me: std::process::id() as i32,
                uid: rustix::process::geteuid().as_raw(),
                compositor: compositor(),
            }
        }
    }

    /// Who listens on Wayland's socket, whatever its name.
    fn compositor() -> Option<i32> {
        let display = std::env::var_os("WAYLAND_DISPLAY")?;
        let dir = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default());
        // an absolute display replaces the directory
        let socket = UnixStream::connect(dir.join(display)).ok()?;
        let peer = rustix::net::sockopt::socket_peercred(&socket).ok()?;
        Some(peer.pid.as_raw_nonzero().get())
    }

    /// Starts the thread that takes the orders. Each one runs in a thread of
    /// its own and answers with `ModuleEvent::Close`.
    pub fn spawn(tx: Sender<ModuleEvent>) -> Sender<Order> {
        let (ask, asked) = channel::<Order>();
        std::thread::spawn(move || {
            for order in asked {
                let tx = tx.clone();
                std::thread::spawn(move || {
                    let outcome = run(&order, WAIT);
                    let _ = tx.send(ModuleEvent::Close(order.key, outcome));
                });
            }
        });
        ask
    }

    /// Sends the order's signals and waits up to `wait` for the app to end.
    pub fn run(order: &Order, wait: Duration) -> Outcome {
        let mut denied = false;
        let mut open = |id: &Id| match hold(*id) {
            Ok(fd) => fd.map(|fd| (*id, fd)),
            Err(_) => {
                denied = true;
                None
            }
        };
        // The ones to signal first, in case there are too many to hold.
        let rest = order.all.iter().filter(|id| !order.to.contains(id));
        let held: Vec<(Id, OwnedFd)> = order.to.iter().chain(rest).filter_map(&mut open).collect();
        if held.is_empty() {
            return if denied {
                Outcome::Denied
            } else {
                Outcome::Gone
            };
        }
        let signal = if order.force {
            Signal::KILL
        } else {
            Signal::TERM
        };
        let mut sent = false;
        for (_, fd) in held.iter().filter(|(id, _)| order.to.contains(id)) {
            match pidfd_send_signal(fd, signal) {
                Ok(()) => sent = true,
                Err(Errno::SRCH) => {} // it just ended
                Err(_) => denied = true,
            }
        }
        if denied && !sent {
            return Outcome::Denied;
        }
        if ended(held.into_iter().map(|h| h.1).collect(), wait) {
            Outcome::Closed
        } else {
            Outcome::Alive
        }
    }

    /// A handle to `id`, or `None` when it ended. The handle comes first and
    /// the check after it: once it is held, nobody else can take its place.
    fn hold(id: Id) -> Result<Option<OwnedFd>, Errno> {
        let Some(pid) = Pid::from_raw(id.pid).filter(|_| id.pid > 1) else {
            return Ok(None);
        };
        match pidfd_open(pid, PidfdFlags::empty()) {
            Ok(fd) => Ok((start(Path::new("/proc"), id.pid) == Some(id.start)).then_some(fd)),
            Err(Errno::SRCH) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Whether all of them end before `wait` is over.
    fn ended(mut held: Vec<OwnedFd>, wait: Duration) -> bool {
        let deadline = Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let left = Timespec::try_from(left).unwrap_or_default();
            // a handle can be read once its process ended
            let mut fds: Vec<PollFd> = held
                .iter()
                .map(|fd| PollFd::new(fd, PollFlags::IN))
                .collect();
            match poll(&mut fds, Some(&left)) {
                Ok(0) => return false,
                Ok(_) => {}
                Err(Errno::INTR) => continue,
                Err(_) => return false,
            }
            let alive: Vec<bool> = fds.iter().map(|f| f.revents().is_empty()).collect();
            let mut alive = alive.into_iter();
            held.retain(|_| alive.next().unwrap_or(false));
            if held.is_empty() {
                return true;
            }
        }
    }
}
