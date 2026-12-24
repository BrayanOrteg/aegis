//! Closing on Windows. Asking is `WM_CLOSE` to the app's windows, as their
//! close button does: the app may save, ask, or refuse. Forcing is
//! `TerminateProcess`, only ever as its own order after a question.
//!
//! A process is held, with its start checked, before anything is sent: once
//! held, its pid cannot be given to another.

use super::{Context, Id, Order, Outcome};
use crate::app::ModuleEvent;
use std::collections::HashSet;
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, FILETIME, GetLastError, HANDLE, HWND, LPARAM, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetWindow, GetWindowThreadProcessId, IsWindowVisible, PostMessageW,
    WM_CLOSE,
};

/// How long an app has to close before it "does not answer".
const WAIT: Duration = Duration::from_secs(5);

impl Context {
    /// This process, and its session: what is not in it is not the
    /// person's to close.
    pub fn here() -> Context {
        let me = std::process::id();
        let mut session = 0;
        // SAFETY: `session` outlives the call.
        unsafe { ProcessIdToSessionId(me, &mut session) };
        Context {
            me: me as i32,
            uid: session,
            compositor: None,
        }
    }
}

/// Starts the thread that takes the orders. Each one runs in a thread of its
/// own and answers with `ModuleEvent::Close`.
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

/// Closes the handle when dropped.
struct Held(HANDLE);

impl Drop for Held {
    fn drop(&mut self) {
        // SAFETY: opened by `hold`, closed only here.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

/// Sends the order and waits up to `wait` for the app to end.
pub fn run(order: &Order, wait: Duration) -> Outcome {
    let mut denied = false;
    let mut open = |id: &Id| match hold(*id, order.force && order.to.contains(id)) {
        Ok(h) => h.map(|h| (*id, h)),
        Err(()) => {
            denied = true;
            None
        }
    };
    let rest = order.all.iter().filter(|id| !order.to.contains(id));
    let held: Vec<(Id, Held)> = order.to.iter().chain(rest).filter_map(&mut open).collect();
    if held.is_empty() {
        return if denied {
            Outcome::Denied
        } else {
            Outcome::Gone
        };
    }
    let targets = held.iter().filter(|(id, _)| order.to.contains(id));
    let sent = if order.force {
        let mut any = false;
        for (_, h) in targets {
            // SAFETY: held with the right to terminate it.
            any |= unsafe { TerminateProcess(h.0, 1) } != 0;
        }
        any
    } else {
        let pids: HashSet<u32> = targets.map(|(id, _)| id.pid as u32).collect();
        // Nothing to ask without a window: it "does not answer", and
        // forcing is asked for.
        if close_windows(&pids) == 0 {
            return Outcome::Alive;
        }
        true
    };
    if !sent {
        return Outcome::Denied;
    }
    if ended(&held, wait) {
        Outcome::Closed
    } else {
        Outcome::Alive
    }
}

/// A handle to `id`, or `None` when it ended. `Err` when Windows refuses it:
/// another user's, or the system's.
fn hold(id: Id, terminate: bool) -> Result<Option<Held>, ()> {
    let mut rights = PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION;
    if terminate {
        rights |= PROCESS_TERMINATE;
    }
    // SAFETY: a plain call; the handle is closed by `Held`.
    let h = unsafe { OpenProcess(rights, 0, id.pid as u32) };
    if h.is_null() {
        // SAFETY: right after the call that failed.
        let denied = unsafe { GetLastError() } == ERROR_ACCESS_DENIED;
        return if denied { Err(()) } else { Ok(None) };
    }
    let h = Held(h);
    // SAFETY: `h` is open with the right to wait on it. One that ended is
    // still there while someone holds it: it is gone all the same.
    let over = unsafe { WaitForSingleObject(h.0, 0) } == WAIT_OBJECT_0;
    Ok((!over && started(h.0) == Some(id.start)).then_some(h))
}

/// When the process started, in 100 ns since 1601, as the list has it.
fn started(h: HANDLE) -> Option<u64> {
    let mut t = [FILETIME::default(); 4];
    let [created, exited, kernel, user] = &mut t;
    // SAFETY: `h` is open; the times outlive the call.
    if unsafe { GetProcessTimes(h, created, exited, kernel, user) } == 0 {
        return None;
    }
    Some(u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime))
}

/// Posts `WM_CLOSE` to each visible window of `pids` that no other window
/// owns (a dialog closes with its window). How many it reached.
fn close_windows(pids: &HashSet<u32>) -> usize {
    struct Search<'a> {
        pids: &'a HashSet<u32>,
        found: Vec<HWND>,
    }
    unsafe extern "system" fn each(w: HWND, data: LPARAM) -> i32 {
        // SAFETY: `data` is the `Search` below, alive during `EnumWindows`.
        let s = unsafe { &mut *(data as *mut Search) };
        let mut pid = 0;
        // SAFETY: `w` is a window Windows just gave.
        unsafe {
            GetWindowThreadProcessId(w, &mut pid);
            if s.pids.contains(&pid) && IsWindowVisible(w) != 0 && GetWindow(w, GW_OWNER).is_null()
            {
                s.found.push(w);
            }
        }
        1
    }
    let mut s = Search {
        pids,
        found: Vec::new(),
    };
    // SAFETY: `s` outlives the call, which is synchronous.
    unsafe { EnumWindows(Some(each), &mut s as *mut Search as LPARAM) };
    s.found
        .iter()
        // SAFETY: a window may have closed since; posting to it then fails.
        .filter(|&&w| unsafe { PostMessageW(w, WM_CLOSE, 0, 0) } != 0)
        .count()
}

/// Whether all of them end before `wait` is over.
fn ended(held: &[(Id, Held)], wait: Duration) -> bool {
    let deadline = Instant::now() + wait;
    held.iter().all(|(_, h)| {
        let left = deadline.saturating_duration_since(Instant::now());
        // SAFETY: `h` is open with the right to wait on it.
        unsafe { WaitForSingleObject(h.0, left.as_millis() as u32) == WAIT_OBJECT_0 }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hw::apps::Key;
    use std::process::Command;

    fn order(pid: u32, force: bool) -> Order {
        // SAFETY: the child is alive; its handle is closed by `Held`.
        let start = unsafe {
            let h = Held(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid));
            started(h.0).unwrap()
        };
        let id = Id {
            pid: pid as i32,
            start,
        };
        Order {
            key: Key::Unit("test".into()),
            force,
            to: vec![id],
            all: vec![id],
        }
    }

    /// A program without a window cannot be asked, only forced.
    #[test]
    fn without_a_window_it_is_forced() {
        let mut child = Command::new("ping")
            .args(["-n", "30", "127.0.0.1"])
            .spawn()
            .unwrap();
        let wait = Duration::from_secs(5);
        assert_eq!(run(&order(child.id(), false), wait), Outcome::Alive);
        assert_eq!(run(&order(child.id(), true), wait), Outcome::Closed);
        child.wait().unwrap();
        assert_eq!(run(&order(child.id(), true), wait), Outcome::Gone);
    }

    #[test]
    fn a_pid_given_again_is_not_the_same_process() {
        let mut child = Command::new("ping")
            .args(["-n", "30", "127.0.0.1"])
            .spawn()
            .unwrap();
        let mut o = order(child.id(), true);
        o.to[0].start -= 1;
        o.all = o.to.clone();
        assert_eq!(run(&o, Duration::from_secs(1)), Outcome::Gone);
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn the_system_is_refused() {
        let id = Id { pid: 4, start: 0 };
        let o = Order {
            key: Key::System,
            force: true,
            to: vec![id],
            all: vec![id],
        };
        assert_eq!(run(&o, Duration::from_secs(1)), Outcome::Denied);
    }

    #[test]
    fn here_is_this_session() {
        let ctx = Context::here();
        assert_eq!(ctx.me as u32, std::process::id());
        assert!(ctx.uid > 0, "a person's session is never the services'");
    }
}
