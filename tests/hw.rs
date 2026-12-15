//! The Linux hardware reader, against made-up `/proc` and `/sys` trees: a
//! Ryzen desktop with a Radeon, an Intel PC without one, and the edge cases
//! of the counters between two readings.

#![cfg(target_os = "linux")]

use aegis::hw::linux::Reader;
use aegis::hw::{Core, Cpu, DiskIo, Gpu, Ram, Want};
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/hw")
        .join(name)
}

/// The tree, readable and writable: tests that change a file work on a copy.
fn copy_fixture(name: &str) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    copy_tree(&fixture(name), dir.path());
    dir
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let dest = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &dest);
        } else {
            fs::copy(entry.path(), dest).unwrap();
        }
    }
}

/// `proc/stat`: the aggregate line first, one line per core, then `ctxt`.
fn write_stat(root: &Path, cpu: &str, cores: &[&str]) {
    let mut body = format!("cpu  {cpu}\n");
    for (i, core) in cores.iter().enumerate() {
        body += &format!("cpu{i} {core}\n");
    }
    body += "ctxt 1\n";
    fs::write(root.join("proc/stat"), body).unwrap();
}

/// `proc/diskstats` with nvme0n1 at the given sectors; the partitions and
/// zram0 never change and must never be counted.
fn write_diskstats(root: &Path, read: u64, written: u64) {
    let mut body =
        format!(" 259 0 nvme0n1 1000 0 {read} 100 500 0 {written} 50 0 100 200 0 0 0 0 0 0\n");
    for line in [
        " 259 1 nvme0n1p1 41 0 3344 5 0 0 0 0 0 3 5 0 0 0 0 0 0",
        " 259 2 nvme0n1p2 33 0 2416 1 0 0 0 0 0 1 1 0 0 0 0 0 0",
        " 259 3 nvme0n1p3 39 0 3312 3 0 0 0 0 0 3 3 0 0 0 0 0 0",
        " 259 4 nvme0n1p4 39 0 3312 6 0 0 0 0 0 7 6 0 0 0 0 0 0",
        " 259 5 nvme0n1p5 335 813 10014 78 2 0 2 20 0 31 98 0 0 0 0 0 0",
        " 259 6 nvme0n1p6 182761 7404 18504264 129777 341839 6553 32537816 754345 0 61301 893857 9283 0 18916400 9734 0 0",
        " 253 0 zram0 500 0 8920 4 591 0 8816 15 0 19 19 0 0 0 0 0 0",
    ] {
        body += line;
        body += "\n";
    }
    fs::write(root.join("proc/diskstats"), body).unwrap();
}

/// What the Sensors screen asks for.
const DETAIL: Want = Want {
    detail: true,
    processes: false,
    io: false,
};

const BASE_CORES: [&str; 16] = ["100 5 50 800 4 3 2 0 0 0"; 16];

#[test]
fn desktop_first_reading_has_no_rates_but_every_sensor() {
    let mut reader = Reader::new(&fixture("desktop"));
    let s = reader.read(1000.0, DETAIL);

    assert_eq!(s.t, 1000);
    assert_eq!(s.cpu.name.as_deref(), Some("Ryzen 7 5700X"));
    assert_eq!(s.cpu.load, None, "nothing to divide by yet");
    assert_eq!(s.cpu.temp, Some(41.375), "k10temp's Tctl");
    assert_eq!(s.cores.len(), 16);
    assert_eq!(s.cores[1].load, None);
    assert_eq!(s.cpu_mhz(), Some(3000.0), "the fastest thread");

    assert_eq!(s.ram.total, Some(33_515_794_432));
    assert_eq!(s.ram.used, Some(7_560_957_952), "MemTotal - MemAvailable");
    assert_eq!(s.ram.swap, Some(3_039_232));

    assert_eq!(s.gpu.name.as_deref(), Some("Radeon RX 9060 XT"));
    assert_eq!(s.gpu.load, Some(3.0));
    assert_eq!(s.gpu.core_mhz, Some(104.0));
    assert_eq!(s.gpu.mem_mhz, Some(772.0));
    assert_eq!(s.gpu.mem_load, Some(46.0));
    assert_eq!(s.gpu.bandwidth(), None, "no driver to ask for the bus");
    assert_eq!(s.gpu.vram_used, Some(1_409_814_528));
    assert_eq!(s.gpu.vram_total, Some(17_095_983_104));
    assert_eq!(s.gpu.edge, Some(48.0));
    assert_eq!(s.gpu.junction, Some(51.0));
    assert_eq!(s.gpu.mem_temp, Some(58.0));
    assert_eq!(s.gpu.fan, Some(0.0));
    assert_eq!(s.gpu.mv, Some(739.0));
    assert_eq!(s.gpu.cap_w, Some(170.0));

    assert_eq!(s.disk_io, None);
}

/// Hidden, or on another screen: only what the history keeps.
#[test]
fn what_nobody_sees_is_not_read() {
    let s = Reader::new(&fixture("desktop")).read(1000.0, Want::default());
    assert!(s.cores.is_empty());
    assert_eq!(
        (s.gpu.junction, s.gpu.mem_temp, s.gpu.fan),
        (None, None, None)
    );
    assert_eq!((s.gpu.mem_mhz, s.gpu.mv, s.gpu.cap_w), (None, None, None));
    assert_eq!((s.gpu.edge, s.gpu.load), (Some(48.0), Some(3.0)));
    assert_eq!(s.gpu.core_mhz, Some(104.0));
}

#[test]
fn desktop_second_reading_has_load_cores_and_disk_traffic() {
    let dir = copy_fixture("desktop");
    let root = dir.path();
    let mut reader = Reader::new(root);
    reader.read(1000.0, Want::default());

    // +75 busy and +25 idle on the whole CPU: 75 %.
    // cpu0 is half busy; the other cores only idled.
    let mut cores = BASE_CORES;
    cores[0] = "150 5 50 850 4 3 2 0 0 0";
    for core in cores.iter_mut().skip(1) {
        *core = "100 5 50 900 4 3 2 0 0 0";
    }
    write_stat(root, "1075 50 500 8025 40 30 20 0 0 0", &cores);
    // +1000 read and +2000 written sectors on nvme0n1 only.
    write_diskstats(root, 21_000, 12_000);

    let s = reader.read(1002.0, DETAIL);

    assert_eq!(s.cpu.load, Some(75.0));
    assert_eq!(s.cores.len(), 16);
    assert_eq!(
        s.cores[0],
        Core {
            load: Some(50.0),
            mhz: Some(3000.0)
        }
    );
    for core in &s.cores[1..] {
        assert_eq!(
            *core,
            Core {
                load: Some(0.0),
                mhz: Some(2000.0)
            }
        );
    }

    let io = s.disk_io.unwrap();
    assert_eq!(io.read, 1000.0 * 512.0 / 2.0);
    assert_eq!(io.written, 2000.0 * 512.0 / 2.0);
}

#[test]
fn a_counter_that_goes_backwards_is_not_a_spike() {
    let dir = copy_fixture("desktop");
    let root = dir.path();
    let mut reader = Reader::new(root);
    reader.read(1000.0, Want::default());

    write_stat(root, "900 50 500 7000 40 30 20 0 0 0", &BASE_CORES);
    write_diskstats(root, 15_000, 8_000);
    let back = reader.read(1002.0, Want::default());
    assert_eq!(back.cpu.load, None);
    assert_eq!(back.disk_io, None);

    // The next normal reading starts from the lower counters.
    write_stat(root, "1000 50 500 7100 40 30 20 0 0 0", &BASE_CORES);
    write_diskstats(root, 16_024, 10_048);
    let next = reader.read(1004.0, Want::default());
    assert_eq!(next.cpu.load, Some(50.0));
    assert_eq!(
        next.disk_io,
        Some(DiskIo {
            read: 1024.0 * 512.0 / 2.0,
            written: 2048.0 * 512.0 / 2.0,
        })
    );
}

#[test]
fn more_than_ten_seconds_between_readings_is_a_gap() {
    let dir = copy_fixture("desktop");
    let root = dir.path();
    let mut reader = Reader::new(root);
    reader.read(1000.0, Want::default());

    write_stat(root, "1075 50 500 8025 40 30 20 0 0 0", &BASE_CORES);
    write_diskstats(root, 21_000, 12_000);
    let late = reader.read(1011.0, Want::default());
    assert_eq!(late.cpu.load, None, "11 s is too long");
    assert_eq!(late.disk_io, None);

    // Exactly ten seconds still says something.
    write_stat(root, "1150 50 500 8050 40 30 20 0 0 0", &BASE_CORES);
    write_diskstats(root, 24_000, 16_000);
    let ten = reader.read(1021.0, Want::default());
    assert_eq!(ten.cpu.load, Some(75.0));
    assert_eq!(
        ten.disk_io,
        Some(DiskIo {
            read: 3000.0 * 512.0 / 10.0,
            written: 4000.0 * 512.0 / 10.0,
        })
    );
}

#[test]
fn an_intel_pc_without_a_gpu_has_no_gpu_and_no_swap() {
    let mut reader = Reader::new(&fixture("no_gpu"));
    let s = reader.read(1000.0, Want::default());

    assert_eq!(s.gpu, Gpu::default());
    assert_eq!(s.cpu.name.as_deref(), Some("Core i5-8400"));
    assert_eq!(s.cpu.temp, Some(51.0), "coretemp's Package id 0");
    assert_eq!(s.ram.used, Some(2_048_000_000));
    assert_eq!(s.ram.total, Some(8_192_000_000));
    assert_eq!(s.ram.swap, Some(0));
    assert_eq!(s.disk_io, None);
}

#[test]
fn a_sensor_that_disappears_is_the_only_one_missing() {
    let dir = copy_fixture("desktop");
    let root = dir.path();
    let mut reader = Reader::new(root);

    let before = reader.read(1000.0, DETAIL);
    assert_eq!(before.gpu.junction, Some(51.0));

    // The file is still there, but empty: a sensor that stopped answering.
    fs::write(
        root.join("sys/class/drm/card1/device/hwmon/hwmon1/temp2_input"),
        "",
    )
    .unwrap();
    let after = reader.read(1002.0, DETAIL);

    assert_eq!(after.gpu.junction, None);
    assert_eq!(after.gpu.edge, Some(48.0));
    assert_eq!(after.gpu.mem_temp, Some(58.0));
    assert_eq!(after.gpu.core_mhz, Some(104.0));
    assert_eq!(after.gpu.name, before.gpu.name);
    assert_eq!(after.cpu.temp, before.cpu.temp);
}

#[test]
fn a_gpu_that_appears_later_is_found_after_the_rescan() {
    let dir = copy_fixture("desktop");
    let root = dir.path();
    fs::remove_dir_all(root.join("sys/class/drm")).unwrap();
    let mut reader = Reader::new(root);

    assert_eq!(reader.read(1000.0, Want::default()).gpu, Gpu::default());
    assert_eq!(reader.read(1030.0, Want::default()).gpu, Gpu::default());

    copy_tree(
        &fixture("desktop").join("sys/class/drm"),
        &root.join("sys/class/drm"),
    );
    let late = reader.read(1061.0, Want::default());
    assert_eq!(late.gpu.name.as_deref(), Some("Radeon RX 9060 XT"));
    assert_eq!(late.gpu.vram_total, Some(17_095_983_104));
}

#[test]
fn an_empty_root_is_all_missing_and_does_not_panic() {
    let dir = tempfile::tempdir().unwrap();
    let mut reader = Reader::new(dir.path());
    let s = reader.read(1000.0, Want::default());

    assert_eq!(
        s.cpu,
        Cpu {
            name: None,
            load: None,
            temp: None
        }
    );
    assert!(s.cores.is_empty());
    assert_eq!(s.ram, Ram::default());
    assert_eq!(s.gpu, Gpu::default());
    assert_eq!(s.disk_io, None);
}
