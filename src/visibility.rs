//! Is aegis on a screen right now, even without focus?
//!
//! Terminals report focus (DEC 1004), not visibility, so on its own aegis
//! stops animating whenever another window has the keyboard, even when it is
//! in plain sight on a second monitor. niri (the compositor here) answers the
//! real question over its IPC socket: which workspace each output shows, and
//! which workspace each window is on. The window that hosts aegis is the one
//! whose process is an ancestor of ours (the terminal emulator).
//!
//! One thread holds niri's event stream (blocked on a read; no polling, no
//! cost while nothing changes) and publishes `Visible`, `Hidden` or `Unknown`.
//! `Unknown` (no niri, no matching window, e.g. inside tmux or over ssh)
//! leaves the old rule: animate only with focus.

use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    Unknown,
    Visible,
    Hidden,
}

/// The latest answer, shared with the watcher thread.
#[derive(Clone, Debug, Default)]
pub struct Visibility(Arc<AtomicU8>);

impl Visibility {
    pub fn get(&self) -> Seen {
        match self.0.load(Ordering::Relaxed) {
            1 => Seen::Visible,
            2 => Seen::Hidden,
            _ => Seen::Unknown,
        }
    }

    fn set(&self, s: Seen) {
        let v = match s {
            Seen::Unknown => 0,
            Seen::Visible => 1,
            Seen::Hidden => 2,
        };
        self.0.store(v, Ordering::Relaxed);
    }
}

/// Start watching niri, if it is there. Without `$NIRI_SOCKET` the answer
/// stays `Unknown` and no thread is started.
pub fn watch() -> Visibility {
    let vis = Visibility::default();
    let Ok(path) = std::env::var("NIRI_SOCKET") else {
        return vis;
    };
    let ancestors = ancestors(std::process::id());
    let out = vis.clone();
    std::thread::spawn(move || {
        let _ = stream(&path, &ancestors, &out);
        out.set(Seen::Unknown); // the stream ended: back to the focus rule
    });
    vis
}

fn stream(path: &str, ancestors: &[u32], out: &Visibility) -> std::io::Result<()> {
    let mut sock = crate::niri::connect(path)?;
    sock.write_all(b"\"EventStream\"\n")?;
    let mut state = Niri::default();
    for line in BufReader::new(sock).lines() {
        let Ok(v) = serde_json::from_str::<Value>(&line?) else {
            continue;
        };
        if state.apply(&v) {
            out.set(state.seen(ancestors));
        }
    }
    Ok(())
}

/// Our pid and every parent up to init, from `/proc`.
fn ancestors(mut pid: u32) -> Vec<u32> {
    let mut out = vec![pid];
    while pid > 1 {
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            break;
        };
        // the command name may hold spaces and parens: fields start after the last ')'
        let Some(ppid) = stat
            .rsplit_once(')')
            .and_then(|(_, rest)| rest.split_whitespace().nth(1))
            .and_then(|p| p.parse::<u32>().ok())
        else {
            break;
        };
        pid = ppid;
        out.push(pid);
    }
    out
}

/// What niri's event stream has said so far: enough to place a window.
#[derive(Debug, Default)]
pub struct Niri {
    /// workspace id → (output, shown on that output)
    workspaces: HashMap<u64, (String, bool)>,
    /// window id → (pid, workspace id)
    windows: HashMap<u64, (u32, Option<u64>)>,
}

impl Niri {
    /// Fold one event in; true when it can change the answer.
    pub fn apply(&mut self, ev: &Value) -> bool {
        if let Some(list) = ev
            .pointer("/WorkspacesChanged/workspaces")
            .and_then(Value::as_array)
        {
            self.workspaces = list.iter().filter_map(workspace).collect();
            return true;
        }
        if let Some(id) = ev.pointer("/WorkspaceActivated/id").and_then(Value::as_u64) {
            if let Some(out) = self.workspaces.get(&id).map(|w| w.0.clone()) {
                for (wid, (o, active)) in self.workspaces.iter_mut() {
                    if *o == out {
                        *active = *wid == id;
                    }
                }
            }
            return true;
        }
        if let Some(list) = ev
            .pointer("/WindowsChanged/windows")
            .and_then(Value::as_array)
        {
            self.windows = list.iter().filter_map(window).collect();
            return true;
        }
        if let Some(w) = ev.pointer("/WindowOpenedOrChanged/window") {
            if let Some((id, v)) = window(w) {
                self.windows.insert(id, v);
            }
            return true;
        }
        if let Some(id) = ev.pointer("/WindowClosed/id").and_then(Value::as_u64) {
            self.windows.remove(&id);
            return true;
        }
        false
    }

    /// Visible when the hosting window's workspace is the one its output
    /// shows. A window scrolled out of view on a shown workspace still counts
    /// as visible: niri does not say, and drawing it costs little.
    pub fn seen(&self, ancestors: &[u32]) -> Seen {
        let host = self
            .windows
            .values()
            .find(|(pid, _)| ancestors.contains(pid));
        match host {
            Some((_, Some(ws))) => match self.workspaces.get(ws) {
                Some((_, true)) => Seen::Visible,
                Some((_, false)) => Seen::Hidden,
                None => Seen::Unknown,
            },
            _ => Seen::Unknown,
        }
    }
}

fn workspace(w: &Value) -> Option<(u64, (String, bool))> {
    Some((
        w.get("id")?.as_u64()?,
        (
            w.get("output")?.as_str().unwrap_or_default().to_string(),
            w.get("is_active")?.as_bool()?,
        ),
    ))
}

fn window(w: &Value) -> Option<(u64, (u32, Option<u64>))> {
    Some((
        w.get("id")?.as_u64()?,
        (
            u32::try_from(w.get("pid")?.as_u64()?).ok()?,
            w.get("workspace_id").and_then(Value::as_u64),
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn niri() -> Niri {
        let mut n = Niri::default();
        n.apply(&json!({"WorkspacesChanged": {"workspaces": [
            {"id": 1, "output": "DP-1", "is_active": true},
            {"id": 3, "output": "DP-1", "is_active": false},
            {"id": 16, "output": "HDMI-A-1", "is_active": true},
        ]}}));
        n.apply(&json!({"WindowsChanged": {"windows": [
            {"id": 3, "pid": 6491, "workspace_id": 1},
            {"id": 18, "pid": 131903, "workspace_id": 16},
        ]}}));
        n
    }

    #[test]
    fn the_host_is_the_window_of_an_ancestor_and_its_workspace_decides() {
        let n = niri();
        assert_eq!(n.seen(&[131924, 131903, 1]), Seen::Visible);
        assert_eq!(n.seen(&[999, 1]), Seen::Unknown, "not in a niri window");
    }

    #[test]
    fn switching_workspace_hides_and_shows_it() {
        let mut n = niri();
        let me = [131924, 131903, 1];
        n.apply(&json!({"WorkspaceActivated": {"id": 3, "focused": true}}));
        assert_eq!(n.seen(&me), Seen::Visible, "another output: still shown");
        n.apply(&json!({"WindowOpenedOrChanged": {"window":
            {"id": 18, "pid": 131903, "workspace_id": 3}}}));
        assert_eq!(n.seen(&me), Seen::Visible, "moved to the shown workspace");
        n.apply(&json!({"WorkspaceActivated": {"id": 1, "focused": true}}));
        assert_eq!(n.seen(&me), Seen::Hidden);
        n.apply(&json!({"WindowClosed": {"id": 18}}));
        assert_eq!(n.seen(&me), Seen::Unknown);
    }

    #[test]
    fn other_events_change_nothing() {
        let mut n = niri();
        assert!(!n.apply(&json!({"WindowFocusChanged": {"id": 3}})));
        assert!(!n.apply(&json!({"Ok": "Handled"})));
    }

    #[test]
    #[cfg(target_os = "linux")] // reads /proc
    fn ancestors_end_at_init() {
        let a = ancestors(std::process::id());
        assert_eq!(a[0], std::process::id());
        assert!(a.len() >= 2);
    }
}
