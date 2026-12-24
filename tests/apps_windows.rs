//! Which row each process goes to by Windows' rules. Made-up processes, with
//! the shapes a real PC showed: they run on any system.

use aegis::hw::apps::{App, Key, Rules, Totals, group_as};
use aegis::hw::proc::Proc;

const SYSTEM32: &str = r"C:\Windows\System32";

/// A process started at `pid` (so a parent is older than its children).
fn proc(pid: i32, ppid: i32, name: &str, folder: Option<&str>) -> Proc {
    Proc {
        pid,
        ppid,
        start: pid as u64,
        name: name.into(),
        exe: folder.map(|_| name.into()),
        folder: folder.map(str::to_string),
        system: folder.is_some_and(|f| f.starts_with(r"C:\Windows")),
        cpu: Some(1.0),
        mem: Some(1 << 20),
        ..Proc::default()
    }
}

/// Windows' own, whose program cannot be asked for.
fn kernel(pid: i32, ppid: i32, name: &str) -> Proc {
    Proc {
        system: true,
        ..proc(pid, ppid, name, None)
    }
}

/// The session as Windows starts it: `explorer` at pid 20.
fn session() -> Vec<Proc> {
    vec![
        kernel(4, 0, "System"),
        kernel(8, 4, "smss"),
        kernel(10, 8, "wininit"),
        kernel(12, 10, "services"),
        kernel(14, 12, "svchost"),
        proc(20, 999, "explorer", Some(r"C:\Windows")),
    ]
}

fn rows(procs: &[Proc]) -> Vec<App> {
    group_as(Rules::Windows, procs, &Totals::default())
}

/// The name of `pid`'s row.
fn row(rows: &[App], pid: i32) -> String {
    let mut of = rows.iter().filter(|a| a.procs.iter().any(|p| p.pid == pid));
    let a = of.next().unwrap_or_else(|| panic!("{pid} has no row"));
    assert!(of.next().is_none(), "{pid} is in two rows");
    a.name.clone()
}

const COMET: &str = r"C:\Users\u\AppData\Local\Perplexity\Comet\Application";

#[test]
fn a_program_and_what_it_starts_are_one_row() {
    let mut p = session();
    p.push(proc(100, 20, "comet", Some(COMET)));
    for pid in 101..110 {
        p.push(proc(pid, 100, "comet", Some(COMET)));
    }
    p.push(proc(110, 20, "comet", Some(COMET))); // a second window
    p.push(proc(111, 105, "conhost", Some(SYSTEM32)));
    let r = rows(&p);
    for pid in [100, 104, 110, 111] {
        assert_eq!(row(&r, pid), "comet");
    }
    let comet = r.iter().find(|a| a.name == "comet").unwrap();
    assert_eq!(comet.procs.len(), 12);
    assert_eq!(comet.key, Key::Unit("comet".into()));
}

#[test]
fn a_subfolder_is_still_the_app() {
    let gg = r"C:\Program Files\SteelSeries\GG";
    let mut p = session();
    p.push(proc(100, 20, "SteelSeriesGGEZ", None)); // it cannot be asked
    p.push(proc(101, 100, "SteelSeriesGG", Some(gg)));
    p.push(proc(
        102,
        101,
        "SteelSeriesSonar",
        Some(&format!(r"{gg}\apps\sonar")),
    ));
    let r = rows(&p);
    assert_eq!(row(&r, 102), "SteelSeriesGGEZ");
}

const STEAM: &str = r"C:\Program Files (x86)\Steam";

#[test]
fn a_game_is_apart_from_its_launcher() {
    let game = format!(r"{STEAM}\steamapps\common\Game");
    let epic = r"C:\Program Files\Epic Games\Other";
    let mut p = session();
    p.push(proc(100, 20, "steam", Some(STEAM)));
    p.push(proc(
        101,
        100,
        "steamwebhelper",
        Some(&format!(r"{STEAM}\bin\cef")),
    ));
    p.push(proc(102, 100, "Game", Some(&game)));
    p.push(proc(
        103,
        102,
        "Game-Win64",
        Some(&format!(r"{game}\Binaries")),
    ));
    p.push(proc(
        104,
        102,
        "CrashReporter",
        Some(r"C:\Program Files\Crash"),
    ));
    p.push(proc(
        105,
        20,
        "EpicGamesLauncher",
        Some(r"C:\Program Files (x86)\Epic Games"),
    ));
    p.push(proc(106, 105, "Other", Some(epic)));
    let r = rows(&p);
    assert_eq!(row(&r, 101), "steam");
    assert_eq!(row(&r, 103), "Game");
    assert_eq!(row(&r, 104), "Game", "one cut a line: what the game starts");
    assert_eq!(row(&r, 106), "Other");
}

#[test]
fn a_command_in_a_terminal_is_apart_with_what_it_runs() {
    let orca = r"C:\Users\u\AppData\Local\Programs\orca";
    let mut p = session();
    p.push(proc(100, 20, "Orca", Some(orca)));
    p.push(proc(
        101,
        100,
        "orca-terminal-host",
        Some(&format!(r"{orca}\bin")),
    ));
    p.push(proc(102, 101, "powershell", Some(SYSTEM32)));
    p.push(proc(103, 102, "claude", Some(r"C:\Users\u\.local\bin")));
    p.push(proc(104, 103, "bash", Some(r"C:\Program Files\Git\bin")));
    p.push(proc(
        105,
        104,
        "grep",
        Some(r"C:\Program Files\Git\usr\bin"),
    ));
    p.push(proc(
        106,
        101,
        "OpenConsole",
        Some(r"C:\Users\u\AppData\Local\Orca\conpty"),
    ));
    let r = rows(&p);
    assert_eq!(row(&r, 102), "Orca", "the shell is the terminal's");
    assert_eq!(row(&r, 106), "Orca", "its console helps it");
    assert_eq!(row(&r, 103), "claude");
    assert_eq!(row(&r, 105), "claude");
}

#[test]
fn the_same_program_elsewhere_does_not_cut() {
    let mut p = session();
    p.push(proc(
        100,
        20,
        "Orca",
        Some(r"C:\Users\u\AppData\Local\Programs\orca"),
    ));
    p.push(proc(
        101,
        100,
        "Orca",
        Some(r"C:\Users\u\AppData\Local\Orca\daemon"),
    ));
    p.push(proc(
        102,
        101,
        "node",
        Some(r"C:\Users\u\AppData\Local\Orca\daemon"),
    ));
    let r = rows(&p);
    assert_eq!(row(&r, 102), "Orca");
    assert_eq!(r.iter().filter(|a| a.name == "Orca").count(), 1);
}

#[test]
fn a_web_view_is_its_app() {
    let mut p = session();
    p.push(proc(
        100,
        20,
        "WhatsApp.Root",
        Some(r"C:\Program Files\WindowsApps\WhatsApp"),
    ));
    p.push(proc(
        101,
        100,
        "msedgewebview2",
        Some(r"C:\Program Files (x86)\Microsoft\EdgeWebView"),
    ));
    p.push(proc(
        102,
        101,
        "msedgewebview2",
        Some(r"C:\Program Files (x86)\Microsoft\EdgeWebView"),
    ));
    let r = rows(&p);
    assert_eq!(row(&r, 102), "WhatsApp.Root");
}

#[test]
fn a_service_is_a_row() {
    let defender = r"C:\ProgramData\Microsoft\Windows Defender\Platform\4.18";
    let mut p = session();
    p.push(proc(100, 12, "MsMpEng", Some(defender)));
    p.push(proc(101, 100, "DefenderSessionHelper", None));
    p.push(proc(102, 12, "nvcontainer", None));
    let r = rows(&p);
    assert_eq!(row(&r, 101), "MsMpEng");
    assert_eq!(row(&r, 102), "nvcontainer");
}

#[test]
fn windows_own_are_one_row() {
    let mut p = session();
    p.push(kernel(30, 10, "csrss"));
    p.push(kernel(31, 10, "dwm"));
    p.push(proc(32, 14, "RuntimeBroker", Some(SYSTEM32)));
    p.push(proc(33, 14, "WmiPrvSE", None)); // a broker that cannot be asked
    p.push(proc(
        34,
        14,
        "AdobeARM",
        Some(r"C:\Program Files (x86)\Adobe\ARM"),
    )); // a task
    p.push(proc(35, 20, "SecurityHealthSystray", Some(SYSTEM32)));
    let r = rows(&p);
    for pid in [4, 14, 20, 30, 31, 32, 33, 35] {
        assert_eq!(row(&r, pid), "Windows", "{pid}");
    }
    assert_eq!(row(&r, 34), "AdobeARM");
    let windows = r.iter().find(|a| a.name == "Windows").unwrap();
    assert_eq!(windows.key, Key::System);
}

#[test]
fn a_shell_opened_from_the_desktop_is_an_app() {
    let mut p = session();
    p.push(proc(100, 20, "powershell", Some(SYSTEM32)));
    p.push(proc(101, 100, "conhost", Some(SYSTEM32)));
    p.push(proc(102, 100, "cargo", Some(r"C:\Users\u\.cargo\bin")));
    let r = rows(&p);
    assert_eq!(row(&r, 101), "powershell");
    assert_eq!(row(&r, 102), "cargo");
}

#[test]
fn a_parent_newer_than_its_child_is_another_process() {
    let mut p = session();
    // 50's parent was 60, which ended; 60 was given to a newer program
    p.push(proc(60, 20, "Newer", Some(r"C:\Program Files\Newer")));
    let mut orphan = proc(50, 60, "Orphan", Some(r"C:\Program Files\Orphan"));
    orphan.start = 10;
    p[6].start = 70;
    p.push(orphan);
    let r = rows(&p);
    assert_eq!(row(&r, 50), "Orphan");
}

#[test]
fn a_loop_of_parents_ends() {
    let mut p = session();
    let mut a = proc(100, 101, "A", Some(r"C:\A"));
    let mut b = proc(101, 100, "B", Some(r"C:\A"));
    (a.start, b.start) = (5, 5);
    p.extend([a, b]);
    let r = rows(&p);
    row(&r, 100);
    row(&r, 101);
}
