//! The Linux process reader, against a made-up `/proc` tree: the counters
//! between two readings, a pid that comes back, a child that ends, and the
//! GPU clients that two processes share.

#![cfg(target_os = "linux")]

use aegis::hw::proc::linux::{Ask, Reader};
use aegis::hw::proc::{GpuUse, Proc};
use std::fs;
use std::path::Path;
use tempfile::TempDir;

/// Four CPUs, no GPU chosen, no disk traffic unless asked.
const ASK: Ask<'static> = Ask {
    cpus: 4,
    gpu: None,
    io: false,
};

/// A made-up `/proc` with nothing in it yet.
fn tree() -> TempDir {
    tempfile::tempdir().unwrap()
}

fn proc(list: &[Proc], pid: i32) -> &Proc {
    list.iter()
        .find(|p| p.pid == pid)
        .unwrap_or_else(|| panic!("no process {pid}"))
}

/// Two floats are the same within a millionth.
fn same(got: Option<f64>, want: f64) {
    let got = got.expect("no value");
    assert!((got - want).abs() < 1e-6, "{got} is not {want}");
}

/// Each engine's share, to a millionth.
fn engines(g: &GpuUse, want: [f64; 4]) {
    let got = g.engines.expect("no engines");
    for (i, (got, want)) in got.iter().zip(want).enumerate() {
        assert!((got - want).abs() < 1e-6, "engine {i}: {got} is not {want}");
    }
}

/// One process as `/proc` would describe it.
#[derive(Default)]
struct Fake<'a> {
    pid: i32,
    comm: &'a str,
    ppid: i32,
    pgrp: i32,
    session: i32,
    tty: i32,
    flags: u64,
    utime: u64,
    stime: u64,
    cutime: u64,
    cstime: u64,
    /// Its start, in ticks since the PC did.
    start: u64,
    /// Resident and shared pages; the rest of `statm` is filler.
    resident: u64,
    shared: u64,
    cgroup: &'a str,
    cmdline: &'a [&'a str],
    exe: Option<&'a str>,
}

/// Writes `stat`, `statm`, `cgroup`, `cmdline`, the `exe` link and the empty
/// `fd` and `fdinfo`, over whatever was there: call it again to change one.
fn put(root: &Path, p: &Fake) {
    let dir = root.join(p.pid.to_string());
    fs::create_dir_all(dir.join("fd")).unwrap();
    fs::create_dir_all(dir.join("fdinfo")).unwrap();
    // pid (comm) state ppid pgrp session tty tpgid flags, then the four
    // fault counters, utime stime cutime cstime, and the rest of the 52.
    let mut stat = format!(
        "{} ({}) S {} {} {} {} -1 {} 0 0 0 0 {} {} {} {} 20 0 1 0 {}",
        p.pid,
        p.comm,
        p.ppid,
        p.pgrp,
        p.session,
        p.tty,
        p.flags,
        p.utime,
        p.stime,
        p.cutime,
        p.cstime,
        p.start
    );
    for _ in 0..30 {
        stat += " 0";
    }
    stat += "\n";
    fs::write(dir.join("stat"), stat).unwrap();
    let statm = format!("{} {} {} 1 0 1 0\n", p.resident + 1, p.resident, p.shared);
    fs::write(dir.join("statm"), statm).unwrap();
    fs::write(dir.join("cgroup"), format!("0::{}\n", p.cgroup)).unwrap();
    let mut cmdline = p.cmdline.join("\0");
    if !cmdline.is_empty() {
        cmdline.push('\0');
    }
    fs::write(dir.join("cmdline"), cmdline).unwrap();
    let link = dir.join("exe");
    let _ = fs::remove_file(&link);
    if let Some(exe) = p.exe {
        std::os::unix::fs::symlink(exe, &link).unwrap();
    }
}

/// Gives `pid` an open file `fd` on the render node, used by `client` of
/// `pdev`, with the given engine time and video memory.
#[allow(clippy::too_many_arguments)]
fn open_gpu(
    root: &Path,
    pid: i32,
    fd: i32,
    client: u64,
    pdev: &str,
    gfx_ns: u64,
    compute_ns: u64,
    resident_kib: u64,
    shared_kib: u64,
) {
    let dir = root.join(pid.to_string());
    fs::create_dir_all(dir.join("fd")).unwrap();
    fs::create_dir_all(dir.join("fdinfo")).unwrap();
    let card = dir.join("fd").join(fd.to_string());
    let _ = fs::remove_file(&card);
    std::os::unix::fs::symlink("/dev/dri/renderD128", &card).unwrap();
    let info = format!(
        "pos:\t0\nflags:\t02\ndrm-driver:\tamdgpu\ndrm-client-id:\t{client}\n\
         drm-pdev:\t{pdev}\ndrm-resident-vram:\t{resident_kib} KiB\n\
         drm-shared-vram:\t{shared_kib} KiB\ndrm-engine-gfx:\t{gfx_ns} ns\n\
         drm-engine-compute:\t{compute_ns} ns\n"
    );
    fs::write(dir.join("fdinfo").join(fd.to_string()), info).unwrap();
}

/// The first reading has no load to divide by, but every absolute value.
#[test]
fn the_first_reading_has_no_load_and_the_whole_of_each_process() {
    let dir = tree();
    let root = dir.path();
    put(
        root,
        &Fake {
            pid: 100,
            comm: "sleep",
            ppid: 1,
            pgrp: 100,
            session: 100,
            tty: 34816,
            utime: 250,
            stime: 50,
            start: 900,
            resident: 100,
            shared: 20,
            cgroup: "/user.slice/session-1.scope",
            cmdline: &["sleep", "60"],
            exe: Some("/usr/bin/sleep"),
            ..Fake::default()
        },
    );
    put(
        root,
        &Fake {
            pid: 101,
            comm: "one_page",
            ppid: 1,
            start: 901,
            resident: 1,
            ..Fake::default()
        },
    );

    let mut reader = Reader::new(root.to_path_buf());
    let list = reader.read(1000.0, ASK);
    let p = proc(&list, 100);

    assert_eq!(p.cpu, None, "nothing to divide by yet");
    same(Some(p.time), 3.0);
    // 80 pages of its own against a process of exactly one page.
    let page = proc(&list, 101).mem.unwrap();
    assert_eq!(p.mem, Some(80 * page), "resident minus shared");
    let g = p.gpu.unwrap();
    assert_eq!(g.engines, Some([0.0; 4]), "no GPU files, not busy");
    assert_eq!(g.vram, 0);
}

/// Two seconds later, 80 ticks of its own time among four CPUs is 10 %.
#[test]
fn the_second_reading_divides_the_ticks_by_the_time_and_the_cpus() {
    let dir = tree();
    let root = dir.path();
    let base = Fake {
        pid: 100,
        comm: "work",
        ppid: 1,
        utime: 100,
        start: 900,
        ..Fake::default()
    };
    put(root, &base);
    let mut reader = Reader::new(root.to_path_buf());
    reader.read(1000.0, ASK);

    put(root, &Fake { utime: 180, ..base });
    let list = reader.read(1002.0, ASK);

    same(proc(&list, 100).cpu, 10.0);
}

/// Eleven seconds between readings say nothing about the time between them.
#[test]
fn more_than_ten_seconds_between_readings_is_a_gap() {
    let dir = tree();
    let root = dir.path();
    let base = Fake {
        pid: 100,
        comm: "work",
        ppid: 1,
        utime: 100,
        start: 900,
        ..Fake::default()
    };
    put(root, &base);
    let mut reader = Reader::new(root.to_path_buf());
    reader.read(1000.0, ASK);

    put(root, &Fake { utime: 180, ..base });
    let list = reader.read(1011.0, ASK);

    assert_eq!(proc(&list, 100).cpu, None);
}

/// A kernel thread in `stat` is not one of the PC's processes.
#[test]
fn a_kernel_thread_is_not_in_the_list() {
    let dir = tree();
    let root = dir.path();
    put(
        root,
        &Fake {
            pid: 100,
            comm: "init",
            ppid: 1,
            start: 900,
            ..Fake::default()
        },
    );
    put(
        root,
        &Fake {
            pid: 101,
            comm: "kworker/0:1",
            flags: 0x0020_0000,
            start: 901,
            ..Fake::default()
        },
    );

    let mut reader = Reader::new(root.to_path_buf());
    let list = reader.read(1000.0, ASK);

    assert_eq!(list.len(), 1);
    assert_eq!(list[0].pid, 100);
}

/// A pid that a later process got is counted from zero, and named afresh.
#[test]
fn a_reused_pid_does_not_inherit_the_old_one() {
    let dir = tree();
    let root = dir.path();
    put(
        root,
        &Fake {
            pid: 100,
            comm: "old",
            ppid: 1,
            utime: 500,
            start: 900,
            ..Fake::default()
        },
    );
    let mut reader = Reader::new(root.to_path_buf());
    reader.read(1000.0, ASK);

    put(
        root,
        &Fake {
            pid: 100,
            comm: "new",
            ppid: 1,
            utime: 8,
            start: 2000,
            ..Fake::default()
        },
    );
    let list = reader.read(1002.0, ASK);
    let p = proc(&list, 100);

    same(p.cpu, 1.0);
    assert_eq!(p.name, "new");
}

/// A child that ends hands its time to the parent once, not twice.
#[test]
fn a_child_that_ends_is_counted_once_in_its_parent() {
    let dir = tree();
    let root = dir.path();
    let parent = Fake {
        pid: 10,
        comm: "parent",
        ppid: 1,
        start: 100,
        ..Fake::default()
    };
    put(root, &parent);
    put(
        root,
        &Fake {
            pid: 11,
            comm: "child",
            ppid: 10,
            utime: 400,
            start: 101,
            ..Fake::default()
        },
    );
    let mut reader = Reader::new(root.to_path_buf());
    reader.read(1000.0, ASK);

    fs::remove_dir_all(root.join("11")).unwrap();
    put(
        root,
        &Fake {
            cutime: 480,
            ..parent
        },
    );
    let list = reader.read(1002.0, ASK);

    // 80 ticks that the parent had not counted: 400 came from the child.
    same(proc(&list, 10).cpu, 10.0);
}

/// The GPU's engine time is a rate, and its memory only the client's own.
#[test]
fn a_gpu_client_shows_its_rate_only_from_the_second_reading() {
    let dir = tree();
    let root = dir.path();
    put(
        root,
        &Fake {
            pid: 100,
            comm: "train",
            ppid: 1,
            start: 900,
            ..Fake::default()
        },
    );
    open_gpu(root, 100, 5, 32, "0000:09:00.0", 0, 0, 4096, 1024);
    let mut reader = Reader::new(root.to_path_buf());

    let first = reader.read(1000.0, ASK);
    let g = proc(&first, 100).gpu.unwrap();
    assert_eq!(g.engines, None, "no previous reading");
    assert_eq!(g.vram, (4096 - 1024) << 10);

    // One second of the compute engine in two seconds of wall time: half.
    open_gpu(
        root,
        100,
        5,
        32,
        "0000:09:00.0",
        0,
        1_000_000_000,
        4096,
        1024,
    );
    let second = reader.read(1002.0, ASK);
    let g = proc(&second, 100).gpu.unwrap();

    engines(&g, [0.0, 50.0, 0.0, 0.0]);
    assert_eq!(g.vram, (4096 - 1024) << 10);
}

/// The same client inherited by two processes is counted once.
#[test]
fn a_client_shared_by_two_processes_counts_in_the_first() {
    let dir = tree();
    let root = dir.path();
    for pid in [20, 21] {
        put(
            root,
            &Fake {
                pid,
                comm: "game",
                ppid: 1,
                start: 900,
                ..Fake::default()
            },
        );
        open_gpu(root, pid, 3, 32, "0000:09:00.0", 0, 0, 8192, 2048);
    }

    let mut reader = Reader::new(root.to_path_buf());
    let list = reader.read(1000.0, ASK);

    assert_eq!(proc(&list, 20).gpu.unwrap().vram, (8192 - 2048) << 10);
    assert_eq!(proc(&list, 21).gpu.unwrap().vram, 0);
}

/// A client of another card is not the one on screen.
#[test]
fn a_client_of_another_gpu_is_not_counted() {
    let dir = tree();
    let root = dir.path();
    put(
        root,
        &Fake {
            pid: 100,
            comm: "work",
            ppid: 1,
            start: 900,
            ..Fake::default()
        },
    );
    open_gpu(root, 100, 5, 32, "0000:0a:00.0", 0, 0, 4096, 0);

    let mut reader = Reader::new(root.to_path_buf());
    let ask = Ask {
        cpus: 4,
        gpu: Some("0000:09:00.0"),
        io: false,
    };
    let list = reader.read(1000.0, ask);

    assert_eq!(proc(&list, 100).gpu.unwrap().vram, 0);
}

/// Disk traffic is what reached the disk, per second, only when asked for.
#[test]
fn disk_traffic_is_a_rate_only_when_asked_for() {
    let dir = tree();
    let root = dir.path();
    for pid in [100, 101] {
        put(
            root,
            &Fake {
                pid,
                comm: "work",
                ppid: 1,
                start: 900,
                ..Fake::default()
            },
        );
    }
    let io = |read: u64, written: u64| {
        format!("rchar: 1\nwchar: 1\nread_bytes: {read}\nwrite_bytes: {written}\n")
    };
    fs::write(root.join("100/io"), io(1000, 2000)).unwrap();
    let ask = Ask {
        cpus: 4,
        gpu: None,
        io: true,
    };
    let mut reader = Reader::new(root.to_path_buf());
    let first = reader.read(1000.0, ask);
    assert_eq!(proc(&first, 100).io, None, "nothing to divide by yet");
    assert_eq!(proc(&first, 101).io, None, "no io file");

    fs::write(root.join("100/io"), io(5000, 2000)).unwrap();
    let list = reader.read(1002.0, ask);
    let moved = proc(&list, 100).io.unwrap();
    same(Some(moved.read), 2000.0);
    same(Some(moved.written), 0.0);
    assert_eq!(proc(&list, 101).io, None, "no io file");

    let mut reader = Reader::new(root.to_path_buf());
    reader.read(1000.0, ASK);
    let list = reader.read(1002.0, ASK);
    assert_eq!(proc(&list, 100).io, None, "not asked for");
}

/// A process whose open files cannot be listed is not known to use the GPU.
#[test]
fn an_unreadable_fd_directory_leaves_the_gpu_unknown() {
    let dir = tree();
    let root = dir.path();
    put(
        root,
        &Fake {
            pid: 100,
            comm: "work",
            ppid: 1,
            start: 900,
            ..Fake::default()
        },
    );
    fs::remove_dir_all(root.join("100/fd")).unwrap();

    let mut reader = Reader::new(root.to_path_buf());
    let list = reader.read(1000.0, ASK);

    assert_eq!(proc(&list, 100).gpu, None);
}

/// What an interpreter runs, a name the kernel cut, and the game's launcher.
#[test]
fn a_process_is_named_by_its_script_or_its_program() {
    let dir = tree();
    let root = dir.path();
    put(
        root,
        &Fake {
            pid: 100,
            comm: "python3",
            ppid: 1,
            start: 900,
            cmdline: &["python3", "/home/u/train.py"],
            exe: Some("/usr/bin/python3.14"),
            ..Fake::default()
        },
    );
    put(
        root,
        &Fake {
            pid: 101,
            comm: "codebase-memory",
            ppid: 1,
            start: 901,
            cmdline: &["/opt/codebase-memory-mcp"],
            exe: Some("/opt/codebase-memory-mcp"),
            ..Fake::default()
        },
    );
    put(
        root,
        &Fake {
            pid: 102,
            comm: "reaper",
            ppid: 1,
            start: 902,
            cmdline: &["/x/reaper", "SteamLaunch", "AppId=1"],
            exe: Some("/x/reaper"),
            ..Fake::default()
        },
    );

    let mut reader = Reader::new(root.to_path_buf());
    let list = reader.read(1000.0, ASK);

    let py = proc(&list, 100);
    assert_eq!(py.script.as_deref(), Some("train.py"));
    assert_eq!(py.exe.as_deref(), Some("python3.14"));
    assert_eq!(
        proc(&list, 101).name,
        "codebase-memory-mcp",
        "the 15-byte comm to the whole program"
    );
    assert!(proc(&list, 102).game, "Steam's launcher over the game");
}
