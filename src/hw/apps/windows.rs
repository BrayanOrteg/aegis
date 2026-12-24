//! Processes into apps by Windows' ideas, as agreed with the author on a real
//! PC. Windows has no terminals' jobs, no units and no Steam `reaper`: what
//! it has is who started each process, and where each program lives.
//!
//! 1. A process goes with the one that started it, up to a process started
//!    by a launcher of Windows (`explorer`, `services`, `svchost`…) or by one
//!    that already ended. That one names the row; rows of the same program
//!    are one: a browser's twenty processes, its two windows.
//! 2. Unless its program lives in another folder than its parent's: then it
//!    is an app of its own. A game Steam or Epic started, a command started
//!    from a terminal's shell. A subfolder of the parent's is still the
//!    parent's, but for a Steam library's games. A program of Windows itself
//!    (`cmd`, `conhost`) never starts a row: it is a helper of whoever
//!    started it. Neither does the same program from another folder. Only
//!    one cut is made in a line of parents, the nearest its top: what a
//!    command or a game starts stays with it, as in a job on Linux. Helpers
//!    with a folder of their own (a web view, a terminal's console) do not
//!    cut either.
//! 3. A service is a process `services` started: it is a row of its own
//!    by rule 1, `MsMpEng` for Defender.
//! 4. Windows' own processes, the ones at the top of rule 1 that are part
//!    of Windows, are one row, "Windows": with them, what `svchost` started
//!    whose program cannot be asked for, its brokers. A shell started from
//!    the desktop is not: someone opened it.

use super::super::proc::Proc;
use super::Key;
use std::collections::HashMap;

/// Windows' processes that start others for the whole session.
const LAUNCHERS: [&str; 9] = [
    "explorer", "services", "svchost", "wininit", "winlogon", "userinit", "sihost", "smss",
    "System",
];

/// Programs that serve whoever started them, from a folder of their own: a
/// web view's engine, a terminal's console.
const HELPERS: [&str; 3] = ["msedgewebview2", "OpenConsole", "WerFault"];

/// Programs of Windows that a person opens as an app.
const SHELLS: [&str; 4] = ["cmd", "powershell", "pwsh", "wsl"];

pub(super) fn key(p: &Proc, by_pid: &HashMap<i32, &Proc>) -> Key {
    // `p` and those that started it, up to the one a launcher started
    let mut chain = vec![p];
    let mut by = None;
    for _ in 0..64 {
        let top = chain[chain.len() - 1];
        // A pid can be given again: a "parent" newer than its child is
        // another process, and the real one ended.
        let parent = by_pid
            .get(&top.ppid)
            .copied()
            .filter(|q| q.pid != top.pid && q.start <= top.start);
        match parent {
            Some(q) if !launcher(q) => chain.push(q),
            q => {
                by = q;
                break;
            }
        }
    }
    // One cut a line, the nearest the top: what a command started stays
    // with it, wherever its programs live.
    let cut = (0..chain.len() - 1)
        .rev()
        .find(|&i| apart(chain[i], chain[i + 1]));
    let top = chain[cut.unwrap_or(chain.len() - 1)];
    let shell = SHELLS.iter().any(|s| s.eq_ignore_ascii_case(&top.name));
    // `svchost` starts Windows' brokers, which do not let their program be
    // asked for; a task it starts does, and is the task's.
    let broker = cut.is_none()
        && top.folder.is_none()
        && by.is_some_and(|b| b.name.eq_ignore_ascii_case("svchost"));
    if (top.system || broker) && !shell {
        Key::System
    } else {
        Key::Unit(top.name.clone())
    }
}

fn launcher(p: &Proc) -> bool {
    p.system && LAUNCHERS.iter().any(|l| l.eq_ignore_ascii_case(&p.name))
}

/// Whether `child` is an app of its own, not a part of `parent`.
fn apart(child: &Proc, parent: &Proc) -> bool {
    let helper = HELPERS.iter().any(|h| h.eq_ignore_ascii_case(&child.name));
    if child.system || helper || child.name.eq_ignore_ascii_case(&parent.name) {
        return false;
    }
    let (Some(c), Some(p)) = (&child.folder, &parent.folder) else {
        return false;
    };
    let (c, p) = (c.to_lowercase(), p.to_lowercase());
    let inside = c == p || c.starts_with(&format!("{}\\", p.trim_end_matches('\\')));
    !inside || (library(&c) && !library(&p))
}

/// A folder of a Steam library, where its games are.
fn library(folder: &str) -> bool {
    folder.contains("\\steamapps\\")
}
