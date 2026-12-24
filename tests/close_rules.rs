//! Who may be closed, which processes get the signal, and what closes with them.

use aegis::hw::apps::{App, Key, Rules, Totals, group_as};

/// These are Linux's rules, whatever system runs the tests.
fn group(procs: &[Proc], totals: &Totals) -> Vec<App> {
    group_as(Rules::Linux, procs, totals)
}
use aegis::hw::close::{Context, Id, Order, Reason, check, inside, targets};
use aegis::hw::proc::{GpuUse, Proc};

const ROOT: &str = "/user.slice/user-1000.slice/user@1000.service";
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
        unit: format!("{ROOT}/{unit}"),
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

/// Systemd, niri and aegis, the base every case has.
fn base() -> Vec<Proc> {
    vec![
        systemd(),
        proc(50, 5, "niri", "session.slice/niri.service"),
        proc(900, 5, "aegis", "app.slice/aegis-app.service"),
    ]
}

fn ctx(compositor: Option<i32>) -> Context {
    Context {
        me: 900,
        uid: 1000,
        compositor,
    }
}

/// The app with `pid`.
fn holding(apps: &[App], pid: i32) -> &App {
    apps.iter()
        .find(|a| a.procs.iter().any(|p| p.pid == pid))
        .unwrap_or_else(|| panic!("{pid} has no row"))
}

/// Whether the app with `pid` may be closed.
fn may_close(procs: &[Proc], pid: i32, ctx: &Context) -> Result<(), Reason> {
    let apps = rows(procs);
    check(holding(&apps, pid), &apps, ctx)
}

/// The pids `targets` asks to end, sorted.
fn target_pids(apps: &[App], pid: i32) -> Vec<i32> {
    let mut pids: Vec<i32> = targets(holding(apps, pid)).iter().map(|p| p.pid).collect();
    pids.sort_unstable();
    pids
}

/// The names of what closes inside the app with `pid`, sorted.
fn inside_names(apps: &[App], pid: i32) -> Vec<String> {
    let mut names: Vec<String> = inside(holding(apps, pid), apps)
        .into_iter()
        .map(|a| a.name.clone())
        .collect();
    names.sort();
    names
}

#[test]
fn a_normal_app_may_be_closed() {
    let mut procs = base();
    procs.push(proc(
        100,
        5,
        "firefox",
        "app.slice/app-niri-firefox-100.scope",
    ));
    assert_eq!(may_close(&procs, 100, &ctx(Some(50))), Ok(()));
}

#[test]
fn the_otros_row_cannot_be_closed() {
    let mut procs = base();
    procs.push(Proc {
        unit: String::new(),
        ..proc(700, 5, "stray", "")
    });
    assert_eq!(may_close(&procs, 700, &ctx(Some(50))), Err(Reason::Rest));
}

#[test]
fn aegis_cannot_close_itself() {
    assert_eq!(may_close(&base(), 900, &ctx(Some(50))), Err(Reason::Aegis));
}

#[test]
fn aegis_in_a_terminal_refuses_its_terminal_and_its_job() {
    let tty = 34816;
    let unit = "app.slice/app-niri-alacritty-10.scope";
    let procs = [
        systemd(),
        proc(50, 5, "niri", "session.slice/niri.service"),
        proc(10, 5, "alacritty", unit),
        in_terminal(proc(20, 10, "fish", unit), tty, 20, 20),
        in_terminal(
            proc(900, 20, "aegis", "app.slice/aegis-app.service"),
            tty,
            20,
            900,
        ),
        proc(30, 5, "kitty", "app.slice/app-niri-kitty-30.scope"),
    ];
    let apps = rows(&procs);
    let ctx = ctx(Some(50));
    assert_eq!(check(holding(&apps, 10), &apps, &ctx), Err(Reason::Aegis));
    assert_eq!(check(holding(&apps, 900), &apps, &ctx), Err(Reason::Aegis));
    assert_eq!(check(holding(&apps, 30), &apps, &ctx), Ok(()));
}

#[test]
fn niri_is_the_session() {
    assert_eq!(may_close(&base(), 50, &ctx(Some(50))), Err(Reason::Session));
}

#[test]
fn systemd_is_the_session() {
    assert_eq!(may_close(&base(), 5, &ctx(Some(50))), Err(Reason::Session));
}

#[test]
fn a_service_in_session_slice_is_the_session() {
    let mut procs = base();
    procs.push(proc(
        60,
        5,
        "gvfs-daemon",
        "session.slice/gvfs-daemon.service",
    ));
    assert_eq!(may_close(&procs, 60, &ctx(Some(50))), Err(Reason::Session));
}

#[test]
fn dbus_broker_is_the_session_wherever_it_runs() {
    let mut procs = base();
    procs.push(Proc {
        unit: "/system.slice/dbus-broker.service".into(),
        ..proc(61, 5, "dbus-broker", "")
    });
    assert_eq!(may_close(&procs, 61, &ctx(Some(50))), Err(Reason::Session));
}

#[test]
fn a_compositor_under_an_app_unit_is_the_session() {
    let procs = [
        systemd(),
        proc(50, 5, "sway", "app.slice/app-sway-1.scope"),
        proc(900, 5, "aegis", "app.slice/aegis-app.service"),
    ];
    assert_eq!(may_close(&procs, 50, &ctx(Some(50))), Err(Reason::Session));
}

#[test]
fn a_console_session_job_is_the_session_with_a_compositor() {
    let mut procs = base();
    procs.push(in_terminal(
        Proc {
            unit: "/user.slice/user-1000.slice/session-4.scope".into(),
            ..proc(62, 5, "niri-session", "")
        },
        1025,
        59,
        62,
    ));
    assert_eq!(may_close(&procs, 62, &ctx(Some(50))), Err(Reason::Session));
}

#[test]
fn a_console_session_job_is_an_app_without_a_compositor() {
    let mut procs = base();
    procs.push(in_terminal(
        Proc {
            unit: "/user.slice/user-1000.slice/session-4.scope".into(),
            ..proc(62, 5, "niri-session", "")
        },
        1025,
        59,
        62,
    ));
    assert_eq!(may_close(&procs, 62, &ctx(None)), Ok(()));
}

#[test]
fn xwayland_satellite_is_the_x_server() {
    let mut procs = base();
    procs.push(proc(
        70,
        5,
        "xwayland-satellite",
        "app.slice/xwayland-satellite.service",
    ));
    assert_eq!(may_close(&procs, 70, &ctx(Some(50))), Err(Reason::XServer));
}

#[test]
fn another_users_service_is_refused() {
    let mut procs = base();
    procs.push(Proc {
        uid: 959,
        exe: None,
        unit: "/system.slice/ollama.service".into(),
        ..proc(120, 5, "ollama", "")
    });
    assert_eq!(
        may_close(&procs, 120, &ctx(Some(50))),
        Err(Reason::OtherUser)
    );
}

#[test]
fn a_job_of_sudo_is_another_users() {
    let unit = "app.slice/app-niri-alacritty-10.scope";
    let sudo = Proc {
        uid: 0,
        ..in_terminal(proc(150, 5, "sudo", unit), 34816, 20, 150)
    };
    let apt = Proc {
        uid: 0,
        ..in_terminal(proc(151, 150, "apt", unit), 34816, 20, 150)
    };
    let mut procs = base();
    procs.extend([sudo, apt]);
    assert_eq!(
        may_close(&procs, 150, &ctx(Some(50))),
        Err(Reason::OtherUser)
    );
}

#[test]
fn a_job_with_a_process_of_mine_may_be_closed() {
    let unit = "app.slice/app-niri-alacritty-10.scope";
    let root = Proc {
        uid: 0,
        ..in_terminal(proc(160, 5, "sudo", unit), 34816, 20, 160)
    };
    let own = in_terminal(proc(161, 160, "vim", unit), 34816, 20, 160);
    let mut procs = base();
    procs.extend([root, own]);
    assert_eq!(may_close(&procs, 160, &ctx(Some(50))), Ok(()));
}

#[test]
fn an_app_targets_only_its_roots() {
    let unit = "app.slice/app-niri-firefox-200.scope";
    let mut procs = base();
    procs.extend([
        proc(200, 5, "firefox", unit),
        proc(201, 200, "Isolated Web Co", unit),
        proc(202, 201, "RDD Process", unit),
    ]);
    let apps = rows(&procs);
    assert_eq!(target_pids(&apps, 200), [200]);
}

#[test]
fn two_windows_in_two_units_target_both_roots() {
    let mut procs = base();
    procs.extend([
        proc(10, 5, "alacritty", "app.slice/app-niri-alacritty-10.scope"),
        proc(11, 10, "alacritty", "app.slice/app-niri-alacritty-10.scope"),
        proc(12, 5, "alacritty", "app.slice/app-niri-alacritty-11.scope"),
        proc(13, 12, "alacritty", "app.slice/app-niri-alacritty-11.scope"),
    ]);
    let apps = rows(&procs);
    assert_eq!(target_pids(&apps, 10), [10, 12]);
}

#[test]
fn a_shell_launcher_targets_itself_and_the_program() {
    let unit = "app.slice/app-niri-steam-210.scope";
    let script = Proc {
        exe: Some("bash".into()),
        ..proc(210, 5, "steam.sh", unit)
    };
    let mut procs = base();
    procs.extend([
        script,
        proc(211, 210, "steam", unit),
        proc(212, 211, "steamwebhelper", unit),
    ]);
    let apps = rows(&procs);
    assert_eq!(target_pids(&apps, 210), [210, 211]);
}

#[test]
fn a_launcher_of_a_launcher_targets_all_but_the_child() {
    let unit = "app.slice/app-niri-wine-220.scope";
    let first = Proc {
        exe: Some("bash".into()),
        ..proc(220, 5, "run.sh", unit)
    };
    let second = Proc {
        exe: Some("sh".into()),
        ..proc(221, 220, "inner.sh", unit)
    };
    let mut procs = base();
    procs.extend([
        first,
        second,
        proc(222, 221, "app", unit),
        proc(223, 222, "child", unit),
    ]);
    let apps = rows(&procs);
    assert_eq!(target_pids(&apps, 220), [220, 221, 222]);
}

#[test]
fn a_terminal_does_not_target_its_shell() {
    let unit = "app.slice/app-niri-alacritty-230.scope";
    let mut procs = base();
    procs.extend([
        proc(230, 5, "alacritty", unit),
        in_terminal(proc(231, 230, "fish", unit), 34816, 231, 231),
    ]);
    let apps = rows(&procs);
    assert_eq!(target_pids(&apps, 230), [230]);
}

#[test]
fn a_job_targets_its_whole_group() {
    let unit = "app.slice/app-niri-alacritty-240.scope";
    let mut procs = base();
    procs.extend([
        proc(240, 5, "alacritty", unit),
        in_terminal(proc(241, 240, "fish", unit), 34816, 241, 241),
        in_terminal(proc(242, 241, "python", unit), 34816, 241, 242),
        in_terminal(proc(243, 242, "python", unit), 34816, 241, 242),
        proc(244, 243, "worker", unit),
    ]);
    let apps = rows(&procs);
    assert_eq!(holding(&apps, 244).key, Key::Job(242));
    assert_eq!(target_pids(&apps, 242), [242, 243]);
}

#[test]
fn a_steam_game_targets_every_process() {
    let steam = "app.slice/app-niri-steam-60.scope";
    let game = "app.slice/app-steam-app1174180-71.scope";
    let reaper = Proc {
        game: true,
        ..proc(71, 60, "reaper", game)
    };
    let mut procs = base();
    procs.extend([
        proc(60, 5, "steam", steam),
        proc(61, 60, "steamwebhelper", steam),
        reaper,
        proc(72, 71, "pv-adverb", game),
        proc(73, 72, "wineserver", game),
        proc(74, 73, "RDR2.exe", game),
    ]);
    let apps = rows(&procs);
    assert_eq!(target_pids(&apps, 71), [71, 72, 73, 74]);
}

#[test]
fn forcing_an_app_signals_every_process_with_its_start() {
    let unit = "app.slice/app-niri-firefox-80.scope";
    let mut procs = base();
    procs.extend([
        Proc {
            start: 800,
            ..proc(80, 5, "firefox", unit)
        },
        Proc {
            start: 801,
            ..proc(81, 80, "Isolated Web Co", unit)
        },
    ]);
    let apps = rows(&procs);
    let app = holding(&apps, 80);
    let order = Order::force(app);
    assert!(order.force);
    assert_eq!(order.to, order.all);
    assert_eq!(
        order.all,
        [
            Id {
                pid: 80,
                start: 800
            },
            Id {
                pid: 81,
                start: 801
            }
        ]
    );
}

#[test]
fn inside_a_terminal_are_its_two_jobs() {
    let unit = "app.slice/app-niri-alacritty-250.scope";
    let mut procs = base();
    procs.extend([
        proc(250, 5, "alacritty", unit),
        in_terminal(proc(251, 250, "fish", unit), 34816, 251, 251),
        in_terminal(proc(252, 251, "cargo", unit), 34816, 251, 252),
        in_terminal(proc(253, 251, "htop", unit), 34816, 251, 253),
    ]);
    let apps = rows(&procs);
    assert_eq!(inside_names(&apps, 250), ["cargo", "htop"]);
}

#[test]
fn inside_another_window_program_is_empty() {
    let unit = "app.slice/app-niri-firefox-260.scope";
    let mut procs = base();
    procs.extend([
        proc(260, 5, "firefox", unit),
        proc(261, 260, "Isolated Web Co", unit),
    ]);
    let apps = rows(&procs);
    assert!(inside_names(&apps, 260).is_empty());
}

#[test]
fn inside_steam_is_its_game() {
    let steam = "app.slice/app-niri-steam-280.scope";
    let game = "app.slice/app-steam-app1174180-281.scope";
    let reaper = Proc {
        game: true,
        ..proc(281, 280, "reaper", game)
    };
    let rdr = Proc {
        mem: Some(3578 * MIB),
        ..proc(282, 281, "RDR2.exe", game)
    };
    let mut procs = base();
    procs.extend([
        proc(280, 5, "steam", steam),
        proc(283, 280, "steamwebhelper", steam),
        reaper,
        rdr,
    ]);
    let apps = rows(&procs);
    assert_eq!(inside_names(&apps, 280), ["RDR2.exe"]);
}
