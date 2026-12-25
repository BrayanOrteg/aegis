//! Which row each process goes to, and that the rows add up.

use aegis::hw::DiskIo;
use aegis::hw::apps::{App, Key, Rules, Totals, group_as};

/// These are Linux's rules, whatever system runs the tests.
fn group(procs: &[Proc], totals: &Totals) -> Vec<App> {
    group_as(Rules::Linux, procs, totals)
}
use aegis::hw::proc::{Engine, GpuUse, Proc};

const ME: &str = "/user.slice/user-1000.slice/user@1000.service/app.slice";
const MIB: u64 = 1 << 20;

/// A process of 100 MiB that uses 1 % of the CPU and no GPU.
fn proc(pid: i32, ppid: i32, name: &str, unit: &str) -> Proc {
    Proc {
        pid,
        ppid,
        pgrp: pid,
        session: pid,
        start: pid as u64,
        uid: 1000,
        name: name.into(),
        exe: Some(name.into()),
        unit: format!("{ME}/{unit}"),
        cpu: Some(1.0),
        time: 10.0,
        mem: Some(100 * MIB),
        gpu: Some(GpuUse {
            engines: Some([0.0; 4]),
            vram: 0,
        }),
        ..Proc::default()
    }
}

/// In terminal `tty`, as part of the group `pgrp` of the session `session`.
fn in_terminal(p: Proc, tty: i32, session: i32, pgrp: i32) -> Proc {
    Proc {
        tty,
        session,
        pgrp,
        ..p
    }
}

fn systemd() -> Proc {
    Proc {
        unit: "/user.slice/user-1000.slice/user@1000.service/init.scope".into(),
        ..proc(5, 1, "systemd", "")
    }
}

fn rows(procs: &[Proc]) -> Vec<App> {
    group(procs, &Totals::default())
}

/// The row of `pid`: its name, and the pids in it.
fn row(rows: &[App], pid: i32) -> (String, Vec<i32>) {
    let mut of = rows.iter().filter(|a| a.procs.iter().any(|p| p.pid == pid));
    let a = of.next().unwrap_or_else(|| panic!("{pid} has no row"));
    assert!(of.next().is_none(), "{pid} is in two rows");
    (a.name.clone(), a.procs.iter().map(|p| p.pid).collect())
}

/// The shell is the terminal's; what it runs is a row of its own, with the
/// children that let go of the terminal.
#[test]
fn a_job_in_a_terminal() {
    let unit = "app-niri-alacritty-10.scope";
    let python = Proc {
        exe: Some("python3.14".into()),
        script: Some("train.py".into()),
        ..proc(30, 20, "python3", unit)
    };
    let r = rows(&[
        systemd(),
        proc(10, 5, "alacritty", unit),
        in_terminal(proc(20, 10, "fish", unit), 34816, 20, 20),
        in_terminal(python, 34816, 20, 30),
        in_terminal(proc(31, 30, "python3", unit), 34816, 20, 30),
        proc(32, 31, "worker", unit), // a session of its own, no terminal
    ]);
    assert_eq!(row(&r, 10), ("alacritty".into(), vec![10, 20]));
    assert_eq!(row(&r, 30), ("train.py".into(), vec![30, 31, 32]));
}

/// tmux leaves the terminal that started it: its shells and their jobs are
/// the same as anywhere else.
#[test]
fn a_job_in_tmux() {
    let unit = "app-niri-alacritty-10.scope";
    let r = rows(&[
        systemd(),
        proc(40, 5, "tmux: server", unit),
        in_terminal(proc(41, 40, "bash", unit), 34820, 41, 41),
        in_terminal(proc(42, 41, "cargo", unit), 34820, 41, 42),
        in_terminal(proc(43, 42, "rustc", unit), 34820, 41, 42),
    ]);
    assert_eq!(row(&r, 42), ("cargo".into(), vec![42, 43]));
    assert_eq!(row(&r, 41), ("alacritty".into(), vec![40, 41]));
}

/// The first process of a job may end before the rest: `yes | head` without
/// `yes` is still one row, named by the oldest left.
#[test]
fn a_job_without_its_first_process() {
    let unit = "app-niri-alacritty-10.scope";
    let r = rows(&[
        in_terminal(proc(52, 20, "sort", unit), 34816, 20, 51),
        in_terminal(proc(53, 20, "head", unit), 34816, 20, 51),
    ]);
    assert_eq!(row(&r, 53), ("sort".into(), vec![52, 53]));
}

/// Everything under `reaper` is the game, named by its biggest process;
/// Steam itself is another row, even when a terminal started it.
#[test]
fn a_steam_game() {
    let steam = "app-niri-steam-60.scope";
    let game = "app-steam-app1174180-71.scope";
    let reaper = Proc {
        game: true,
        ..proc(71, 60, "reaper", game)
    };
    let rdr = Proc {
        mem: Some(3578 * MIB),
        ..proc(74, 72, "RDR2.exe", game)
    };
    let list = [
        systemd(),
        proc(60, 5, "steam", steam),
        proc(61, 60, "steamwebhelper", steam),
        reaper,
        proc(72, 71, "pv-adverb", game),
        proc(73, 72, "wineserver", game),
        rdr,
    ];
    let r = rows(&list);
    assert_eq!(row(&r, 74), ("RDR2.exe".into(), vec![71, 72, 73, 74]));
    assert_eq!(row(&r, 60), ("steam".into(), vec![60, 61]));

    let mut from_terminal = list.to_vec();
    from_terminal[1] = in_terminal(from_terminal[1].clone(), 34816, 20, 60);
    let r = rows(&from_terminal);
    assert_eq!(row(&r, 74).1, [71, 72, 73, 74]);
}

#[test]
fn two_windows_of_firefox_are_one_row() {
    let (one, two) = ("app-niri-firefox-80.scope", "app-niri-firefox-90.scope");
    let r = rows(&[
        systemd(),
        proc(80, 5, "firefox", one),
        proc(81, 80, "Isolated Web Co", one),
        proc(90, 5, "firefox", two),
    ]);
    assert_eq!(row(&r, 90), ("firefox".into(), vec![80, 81, 90]));
}

/// A launcher makes one unit and the program another, with its own
/// processes in both. An app that only started another is not it.
#[test]
fn one_program_in_two_units_is_one_row() {
    let (own, launcher) = ("app-orca-100.scope", r"app-dms-orca\x2dide-x9.scope");
    let r = rows(&[
        systemd(),
        proc(100, 5, "orca-ide", own),
        proc(101, 100, "orca-ide", launcher),
        proc(102, 100, "gimp", "app-orca-gimp-102.scope"),
    ]);
    assert_eq!(row(&r, 101), ("orca".into(), vec![100, 101]));
    assert_eq!(row(&r, 102).0, "gimp");
}

/// A terminal inside another program has a scope that names nothing: its
/// shell is that program's, and so is what was left there without a parent.
#[test]
fn a_nameless_scope_is_of_who_started_it() {
    let pty = "orca_pty_1.scope";
    let r = rows(&[
        systemd(),
        proc(100, 5, "orca-ide", "app-orca-100.scope"),
        in_terminal(proc(110, 100, "fish", pty), 34816, 110, 110),
        proc(111, 5, "wl-copy", pty),
        proc(112, 5, "stray", "run-u7.scope"),
    ]);
    assert_eq!(row(&r, 110), ("orca".into(), vec![100, 110, 111]));
    assert_eq!(row(&r, 5), ("systemd".into(), vec![5]), "it adopts, only");
    assert_eq!(row(&r, 112).0, "otros / sin acceso");
}

/// Brave's unit is called as Chromium's. A sandbox or Python say less than
/// the unit does.
#[test]
fn a_long_unit_name_gives_way_to_the_programs() {
    let r = rows(&[
        proc(1, 0, "brave", "app-org.chromium.Chromium-1.scope"),
        proc(2, 0, "bwrap", "app-flatpak-org.gimp.GIMP-2.scope"),
        Proc {
            exe: Some("python3.14".into()),
            ..proc(3, 0, "solaar", "app-io.github.Solaar@autostart.service")
        },
    ]);
    assert_eq!(row(&r, 1).0, "brave");
    assert_eq!(row(&r, 2).0, "GIMP");
    assert_eq!(row(&r, 3).0, "Solaar");
}

/// Another user's service has its row, and what cannot be read of it is
/// missing, not zero; the rest takes it.
#[test]
fn another_users_service() {
    let ollama = Proc {
        uid: 970,
        exe: None,
        gpu: None,
        unit: "/system.slice/ollama.service".into(),
        ..proc(120, 1, "ollama", "")
    };
    let totals = Totals {
        gpu: Some(90.0),
        vram: Some(8000 * MIB),
        ..Totals::default()
    };
    let r = group(&[ollama], &totals);
    let a = &r[0];
    assert_eq!((a.name.as_str(), a.cpu), ("ollama", Some(1.0)));
    assert_eq!((a.gpu, a.vram, a.io), (None, None, None));
    let rest = r.last().unwrap();
    assert_eq!((rest.gpu, rest.vram), (Some(90.0), Some(8000 * MIB)));
}

/// The busiest engine is the app's, between all its processes.
#[test]
fn an_app_shows_its_busiest_engine() {
    let with = |p: Proc, engines, vram| Proc {
        gpu: Some(GpuUse {
            engines: Some(engines),
            vram,
        }),
        ..p
    };
    let unit = "app-llama-1.scope";
    let r = rows(&[
        with(
            proc(1, 0, "llama", unit),
            [30.0, 25.0, 0.0, 0.0],
            2000 * MIB,
        ),
        with(proc(2, 1, "llama", unit), [0.0, 20.0, 0.0, 0.0], MIB),
        proc(3, 0, "idle", "app-idle-3.scope"),
    ]);
    let app = |name| r.iter().find(|a| a.name == name).unwrap();
    let llama = app("llama");
    assert_eq!(
        (llama.gpu, llama.engine),
        (Some(45.0), Some(Engine::Compute))
    );
    assert_eq!(llama.vram, Some(2001 * MIB));
    assert_eq!((app("idle").gpu, app("idle").engine), (Some(0.0), None));
}

/// The rows and the rest are the PC's total. The rest is never under zero:
/// the GPU's engines work at once, so their sum may pass its load.
#[test]
fn the_rows_and_the_rest_add_up() {
    let moving = |p: Proc, read, written| Proc {
        io: Some(DiskIo { read, written }),
        ..p
    };
    let procs = [
        moving(proc(1, 0, "a", "app-a-1.scope"), 10.0, 0.0),
        moving(proc(2, 0, "b", "app-b-2.scope"), 5.0, 50.0),
        Proc {
            unit: String::new(),
            ..proc(3, 0, "stray", "")
        },
    ];
    let totals = Totals {
        cpu: Some(12.5),
        mem: Some(1000 * MIB),
        gpu: None,
        vram: Some(0),
        io: Some(DiskIo {
            read: 20.0,
            written: 40.0,
        }),
    };
    let r = group(&procs, &totals);
    let rest = r.last().unwrap();
    assert_eq!(rest.key, Key::Rest);
    assert_eq!(rest.procs.len(), 1, "the one with no row");
    assert_eq!(
        r.iter().filter_map(|a| a.cpu).sum::<f64>(),
        12.5,
        "with the stray inside the rest, not twice"
    );
    assert_eq!(r.iter().filter_map(|a| a.mem).sum::<u64>(), 1000 * MIB);
    assert_eq!((rest.gpu, rest.vram), (None, Some(0)));
    let io = rest.io.unwrap();
    assert_eq!((io.read, io.written), (5.0, 0.0));
    assert_eq!(rest.time, None);
}

/// Without a process list there is still the rest: everything.
#[test]
fn an_empty_list() {
    let totals = Totals {
        cpu: Some(7.0),
        ..Totals::default()
    };
    let r = group(&[], &totals);
    assert_eq!((r.len(), r[0].cpu), (1, Some(7.0)));
}

/// A list read while processes come and go may name parents in a circle.
#[test]
fn a_loop_of_parents_ends() {
    let a = proc(1, 2, "a", "x.slice");
    let b = proc(2, 1, "b", "x.slice");
    assert_eq!(row(&rows(&[a, b]), 1).0, "otros / sin acceso");
}
