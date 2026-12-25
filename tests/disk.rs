//! The Disk screen's data: the walk over made-up trees, what is kept of it
//! and for how long, and what grew.

use aegis::disk::growth::{Period, growth};
use aegis::disk::{Node, Scan, What};

#[cfg(target_os = "linux")]
mod walk {
    use aegis::disk::kinds::Kind;
    use aegis::disk::scan::{Progress, Roots, clean, roots, scan};
    use aegis::disk::{Scan, What};
    use std::ffi::OsStr;
    use std::fs::{self, File};
    use std::io::Write;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::Ordering::Relaxed;
    use tempfile::{TempDir, tempdir};

    const MIB: usize = 1 << 20;

    /// A file of `mib` that uses its blocks: not zeros, which a filesystem
    /// may leave out.
    fn put(dir: &TempDir, path: &str, mib: usize) -> PathBuf {
        let at = dir.path().join(path);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        let mut f = File::create(&at).unwrap();
        let block: Vec<u8> = (0..MIB).map(|i| (i * 7 + i / 251) as u8).collect();
        (0..mib).for_each(|_| f.write_all(&block).unwrap());
        f.sync_all().unwrap(); // btrfs counts the blocks when it writes them
        at
    }

    fn read(dir: &Path) -> Scan {
        let roots = Roots {
            enter: vec![dir.into()],
            ..Roots::default()
        };
        scan(&roots, &Progress::default())
    }

    /// `path bytes-in-MiB` of every node.
    fn list(s: &Scan) -> Vec<(String, u64)> {
        let mut path: Vec<&str> = Vec::new();
        let mut out = Vec::new();
        for n in &s.nodes {
            path.truncate(n.depth as usize);
            path.push(&n.name);
            out.push((path[1..].join("/"), n.bytes / MIB as u64));
        }
        out
    }

    #[test]
    fn folders_add_up_and_small_ones_are_left_out() {
        let d = tempdir().unwrap();
        put(&d, "b/deep/x.mkv", 3);
        put(&d, "b/y.mkv", 2);
        put(&d, "a/z.gguf", 1);
        fs::create_dir(d.path().join("empty")).unwrap();
        fs::write(d.path().join("note.txt"), "hi").unwrap();
        let s = read(d.path());
        let expected = [("", 6), ("a", 1), ("b", 5), ("b/deep", 3)];
        assert_eq!(list(&s), expected.map(|(p, b)| (p.to_string(), b)));
        assert_eq!(s.files, 4);
        assert_eq!(s.nodes[2].what, What::Folder { files: 2 });
        assert_eq!(s.kinds[Kind::Video as usize] / MIB as u64, 5);
        assert_eq!(s.kinds[Kind::Models as usize] / MIB as u64, 1);
        assert_eq!(s.denied, 0);
    }

    #[test]
    fn a_big_file_is_a_node() {
        let d = tempdir().unwrap();
        put(&d, "vm/disk.img", 101);
        put(&d, "vm/other/small.img", 2);
        let s = read(d.path());
        let expected = [
            ("", 103),
            ("vm", 103),
            ("vm/disk.img", 101),
            ("vm/other", 2),
        ];
        assert_eq!(list(&s), expected.map(|(p, b)| (p.to_string(), b)));
        assert_eq!(s.nodes[2].what, What::File);
        let vm: Vec<usize> = s.children(1).collect();
        assert_eq!(vm, [2, 3]);
    }

    /// Whatever order the threads take, it is in the same folder every time.
    #[test]
    fn a_file_with_two_names_counts_once_and_in_the_same_place() {
        let d = tempdir().unwrap();
        for i in 0..40 {
            put(&d, &format!("m{i:02}/own"), 1);
        }
        let file = put(&d, "z/file", 4);
        for i in 0..40 {
            fs::hard_link(&file, d.path().join(format!("m{i:02}/link"))).unwrap();
        }
        let first = read(d.path());
        assert_eq!(first.total() / MIB as u64, 44);
        assert_eq!(first.files, 41);
        let list = list(&first);
        assert_eq!(list[1], ("m00".into(), 5));
        assert!(!list.iter().any(|(p, _)| p == "z"), "nothing left in it");
        for _ in 0..10 {
            assert_eq!(read(d.path()), first);
        }
    }

    #[test]
    fn a_folder_that_does_not_open_is_said() {
        let d = tempdir().unwrap();
        put(&d, "a/x", 1);
        let shut = d.path().join("a/shut");
        fs::create_dir(&shut).unwrap();
        fs::set_permissions(&shut, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read_dir(&shut).is_ok() {
            return; // root opens everything
        }
        let s = read(d.path());
        fs::set_permissions(&shut, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(s.denied, 1);
        let node = s.nodes.last().unwrap();
        assert_eq!((node.name.as_str(), node.what), ("shut", What::Denied));
    }

    #[test]
    fn links_are_not_followed_and_what_is_skipped_is_not_there() {
        let d = tempdir().unwrap();
        put(&d, "in/x", 2);
        put(&d, "mnt/other/y", 3);
        std::os::unix::fs::symlink(d.path(), d.path().join("in/loop")).unwrap();
        let roots = Roots {
            enter: vec![d.path().into()],
            skip: [d.path().join("mnt/other")].into(),
            ..Roots::default()
        };
        let s = scan(&roots, &Progress::default());
        assert_eq!(list(&s), [("".to_string(), 2), ("in".to_string(), 2)]);
    }

    #[test]
    fn it_tells_how_far_it_is_and_stops_when_told() {
        let d = tempdir().unwrap();
        put(&d, "a/x", 2);
        let roots = Roots {
            enter: vec![d.path().into()],
            ..Roots::default()
        };
        let p = Progress::default();
        scan(&roots, &p);
        assert_eq!(p.files.load(Relaxed), 1);
        assert_eq!(p.bytes.load(Relaxed) / MIB as u64, 2);
        p.stop.store(true, Relaxed);
        assert_eq!(scan(&roots, &p).files, 0);
    }

    #[test]
    fn names_that_are_not_text_can_be_told_apart() {
        let name = |b: &[u8]| clean(OsStr::from_bytes(b));
        assert_eq!(name("Vídeos 2026".as_bytes()), "Vídeos 2026");
        assert_eq!(name(b"a\tb\nc"), "a\\x09b\\x0ac");
        assert_eq!(name(b"caf\xe9"), "caf\\xe9");
        assert_eq!(name(b"caf\\xe9"), "caf\\\\xe9");
        assert_eq!(name("a\u{9b}b".as_bytes()), "a\\xc2\\x9bb");
    }

    const BTRFS: &str = "\
43 1 0:37 /@ / rw,noatime shared:1 - btrfs /dev/nvme0n1p6 rw,compress=zstd:1,subvolid=256,subvol=/@
40 43 0:9 / /dev rw,nosuid shared:2 - devtmpfs devtmpfs rw,size=4096k
62 43 0:54 / /tmp rw,noatime shared:153 - tmpfs tmpfs rw,inode64
61 43 0:37 /@home /home rw,noatime shared:168 - btrfs /dev/nvme0n1p6 rw,subvolid=257,subvol=/@home
63 43 0:37 /@home/ana/data /srv/data rw,noatime shared:168 - btrfs /dev/nvme0n1p6 rw,subvolid=257,subvol=/@home
71 43 0:37 /@cache /var/cache rw,noatime shared:173 - btrfs /dev/nvme0n1p6 rw,subvolid=260,subvol=/@cache
72 43 0:37 /@snapshots /.snapshots rw,noatime shared:174 - btrfs /dev/nvme0n1p6 rw,subvolid=270,subvol=/@snapshots
73 43 259:3 / /mnt/My\\040Windows rw,relatime shared:175 - ntfs3 /dev/nvme0n1p3 rw,uid=1000
224 43 259:5 / /boot/efi rw,relatime shared:188 - vfat /dev/nvme0n1p5 rw,fmask=0077
300 43 0:80 / /home/ana/nas rw,relatime shared:190 - nfs4 nas:/ana rw,vers=4.2
";

    fn paths(r: &Roots) -> Vec<&str> {
        r.enter.iter().map(|p| p.to_str().unwrap()).collect()
    }

    /// Windows on the same disk, a folder mounted twice, snapshots.
    #[test]
    fn each_subvolume_of_the_system_once() {
        let r = roots(BTRFS, Path::new("/home/ana"));
        assert_eq!(paths(&r), ["/", "/home", "/var/cache"]);
        assert_eq!(r.filesystems, [Path::new("/")], "one, however many mounts");
        let skipped = [
            "/.snapshots",
            "/mnt/My Windows",
            "/srv/data",
            "/home/ana/nas",
            "/tmp",
            "/boot/efi",
        ];
        for p in skipped {
            assert!(r.skip.contains(Path::new(p)), "{p}: {:?}", r.skip);
        }
    }

    #[test]
    fn a_home_of_its_own_is_walked_too() {
        let table = "\
20 1 8:2 / / rw shared:1 - ext4 /dev/sda2 rw
21 20 8:3 / /home rw shared:2 - ext4 /dev/sda3 rw
22 20 8:4 / /data rw shared:3 - ext4 /dev/sda4 rw
23 20 8:3 /ana/pub /srv/pub rw shared:2 - ext4 /dev/sda3 rw
";
        let r = roots(table, Path::new("/home/ana"));
        assert_eq!(paths(&r), ["/", "/home"]);
        assert_eq!(r.filesystems, [Path::new("/"), Path::new("/home")]);
        let r = roots(table, Path::new("/root"));
        assert_eq!(paths(&r), ["/"], "nobody asked for that one");
    }

    #[test]
    fn a_home_over_the_network_is_not_walked() {
        let table = "\
20 1 8:2 / / rw shared:1 - ext4 /dev/sda2 rw
21 20 0:50 / /home rw shared:2 - nfs4 server:/home rw
";
        assert_eq!(paths(&roots(table, Path::new("/home/ana"))), ["/"]);
    }

    #[test]
    fn a_system_that_runs_from_a_snapshot_is_the_system() {
        let table = "\
20 1 0:30 /@/.snapshots/1/snapshot / rw shared:1 - btrfs /dev/sda2 rw,subvolid=267,subvol=/@/.snapshots/1/snapshot
21 20 0:30 /@/.snapshots /.snapshots rw shared:2 - btrfs /dev/sda2 rw,subvolid=266,subvol=/@/.snapshots
22 20 0:30 /@/home /home rw shared:3 - btrfs /dev/sda2 rw,subvolid=260,subvol=/@/home
";
        let r = roots(table, Path::new("/home/ana"));
        assert_eq!(paths(&r), ["/", "/home"]);
    }
}

/// The same walk on Windows: what a folder's listing says of each file, without
/// opening it.
#[cfg(windows)]
mod walk {
    use aegis::disk::kinds::Kind;
    use aegis::disk::scan::{Progress, Roots, clean, scan};
    use aegis::disk::{Scan, What};
    use std::ffi::OsString;
    use std::fs::{self, File};
    use std::io::Write;
    use std::os::windows::ffi::OsStringExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::atomic::Ordering::Relaxed;
    use tempfile::{TempDir, tempdir};

    const MIB: usize = 1 << 20;

    fn put(dir: &TempDir, path: &str, mib: usize) -> PathBuf {
        let at = dir.path().join(path);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        let mut f = File::create(&at).unwrap();
        let block: Vec<u8> = (0..MIB).map(|i| (i * 7 + i / 251) as u8).collect();
        (0..mib).for_each(|_| f.write_all(&block).unwrap());
        f.sync_all().unwrap();
        at
    }

    fn read(dir: &Path) -> Scan {
        let roots = Roots {
            enter: vec![dir.into()],
            ..Roots::default()
        };
        scan(&roots, &Progress::default())
    }

    fn list(s: &Scan) -> Vec<(String, u64)> {
        let mut path: Vec<&str> = Vec::new();
        let mut out = Vec::new();
        for n in &s.nodes {
            path.truncate(n.depth as usize);
            path.push(&n.name);
            out.push((path[1..].join("/"), n.bytes / MIB as u64));
        }
        out
    }

    #[test]
    fn folders_add_up_and_small_ones_are_left_out() {
        let d = tempdir().unwrap();
        put(&d, "b/deep/x.mkv", 3);
        put(&d, "b/y.mkv", 2);
        put(&d, "a/z.gguf", 1);
        fs::create_dir(d.path().join("empty")).unwrap();
        fs::write(d.path().join("note.txt"), "hi").unwrap();
        let s = read(d.path());
        let expected = [("", 6), ("a", 1), ("b", 5), ("b/deep", 3)];
        assert_eq!(list(&s), expected.map(|(p, b)| (p.to_string(), b)));
        assert_eq!(s.files, 4);
        assert_eq!(s.nodes[2].what, What::Folder { files: 2 });
        assert_eq!(s.kinds[Kind::Video as usize] / MIB as u64, 5);
        assert_eq!(s.kinds[Kind::Models as usize] / MIB as u64, 1);
        assert_eq!(s.denied, 0);
    }

    #[test]
    fn a_big_file_is_a_node() {
        let d = tempdir().unwrap();
        put(&d, "vm/disk.img", 101);
        put(&d, "vm/other/small.img", 2);
        let s = read(d.path());
        let expected = [
            ("", 103),
            ("vm", 103),
            ("vm/disk.img", 101),
            ("vm/other", 2),
        ];
        assert_eq!(list(&s), expected.map(|(p, b)| (p.to_string(), b)));
        assert_eq!(s.nodes[2].what, What::File);
    }

    #[test]
    fn a_file_with_two_names_counts_once_and_in_the_same_place() {
        let d = tempdir().unwrap();
        for i in 0..40 {
            put(&d, &format!("m{i:02}/own"), 1);
        }
        let file = put(&d, "z/file", 4);
        let big = put(&d, "y/big", 101);
        for i in 0..40 {
            fs::hard_link(&file, d.path().join(format!("m{i:02}/link"))).unwrap();
        }
        fs::hard_link(&big, d.path().join("m05/big")).unwrap();
        let first = read(d.path());
        assert_eq!(first.total() / MIB as u64, 145);
        assert_eq!(first.files, 42);
        let list = list(&first);
        assert_eq!(list[1], ("m00".into(), 5));
        assert!(list.contains(&("m05/big".into(), 101)), "{list:?}");
        assert!(
            !list.iter().any(|(p, _)| p == "y" || p == "z"),
            "nothing left in them"
        );
        for _ in 0..10 {
            assert_eq!(read(d.path()), first);
        }
    }

    /// Everyone may not list it: the user is in everyone.
    #[test]
    fn a_folder_that_does_not_open_is_said() {
        let d = tempdir().unwrap();
        put(&d, "a/x", 1);
        let shut = d.path().join("a/shut");
        fs::create_dir(&shut).unwrap();
        let icacls = |args: &[&str]| {
            let ok = Command::new("icacls")
                .arg(&shut)
                .args(args)
                .output()
                .unwrap();
            assert!(ok.status.success());
        };
        icacls(&["/deny", "*S-1-1-0:(RD)"]);
        let s = read(d.path());
        icacls(&["/remove:d", "*S-1-1-0"]);
        assert_eq!(s.denied, 1);
        let node = s.nodes.last().unwrap();
        assert_eq!((node.name.as_str(), node.what), ("shut", What::Denied));
    }

    /// A junction needs no rights to be made, as a symbolic link does.
    #[test]
    fn junctions_are_not_followed() {
        let d = tempdir().unwrap();
        put(&d, "in/x", 2);
        put(&d, "other/y", 3);
        let junction = d.path().join("in").join("loop");
        let made = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&junction)
            .arg(d.path().join("other"))
            .output()
            .unwrap();
        assert!(made.status.success());
        let roots = Roots {
            enter: vec![d.path().join("in")],
            ..Roots::default()
        };
        let s = scan(&roots, &Progress::default());
        assert_eq!(list(&s), [("".to_string(), 2)]);
    }

    #[test]
    fn it_tells_how_far_it_is_and_stops_when_told() {
        let d = tempdir().unwrap();
        put(&d, "a/x", 2);
        let roots = Roots {
            enter: vec![d.path().into()],
            ..Roots::default()
        };
        let p = Progress::default();
        scan(&roots, &p);
        assert_eq!(p.files.load(Relaxed), 1);
        assert_eq!(p.bytes.load(Relaxed) / MIB as u64, 2);
        p.stop.store(true, Relaxed);
        assert_eq!(scan(&roots, &p).files, 0);
    }

    #[test]
    fn names_that_are_not_text_can_be_told_apart() {
        let name = |w: &[u16]| clean(&OsString::from_wide(w));
        let text = |s: &str| s.encode_utf16().collect::<Vec<_>>();
        assert_eq!(name(&text("Vídeos 2026")), "Vídeos 2026");
        assert_eq!(name(&text("a\tb")), "a\\x09b");
        // no name has a `\`, so this text is no other name's
        assert_eq!(name(&[0x61, 0xD800, 0x62]), "a\\u{d800}b");
    }
}

/// A scan from its tree: `depth name MiB`, a folder unless the name ends in
/// `*` (a file) or `!` (one that did not open).
fn made(at: i64, tree: &[(u16, &str, u64)]) -> Scan {
    let nodes = tree.iter().map(|&(depth, name, mib)| {
        let what = match name.chars().last() {
            Some('*') => What::File,
            Some('!') => What::Denied,
            _ => What::Folder { files: 1 },
        };
        Node {
            depth,
            bytes: mib << 20,
            what,
            name: name.trim_end_matches(['*', '!']).into(),
        }
    });
    Scan {
        at,
        used: 500 << 30,
        files: 7,
        denied: 1,
        kinds: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
        nodes: nodes.collect(),
    }
}

mod kept {
    use super::*;
    use aegis::disk::store::{LIMIT, keep, list, load, parse, prune, save, text};
    use chrono::{DateTime, Duration, TimeZone, Utc};
    use chrono_tz::Europe::Madrid;
    use std::fs;
    use tempfile::tempdir;

    fn one(at: i64) -> Scan {
        made(
            at,
            &[
                (0, "/", 900),
                (1, "home", 800),
                (2, "caf\\xe9 a\\x09b", 300),
                (3, "disk.img*", 200),
                (2, "shut!", 0),
                (1, "usr", 100),
            ],
        )
    }

    #[test]
    fn what_is_saved_is_read_back() {
        let d = tempdir().unwrap();
        let scan = one(1_797_800_000);
        let path = save(d.path(), &scan).unwrap();
        assert_eq!(path.file_name().unwrap(), "20261220T205320Z.tsv");
        assert_eq!(load(&path).as_ref(), Some(&scan));
        let all = list(d.path());
        assert_eq!((all.len(), all[0].at), (1, scan.at));
        assert_eq!(all[0].bytes, text(&scan).len() as u64);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "only the user may read it");
        }
    }

    #[test]
    fn a_damaged_scan_is_no_scan() {
        let whole = text(&one(1_797_800_000));
        assert!(parse(&whole).is_some());
        for cut in (0..whole.len() - 1).step_by(7) {
            assert_eq!(parse(&whole[..cut]), None, "cut at {cut}");
        }
        let bad = [
            ("aegis-scan\t1", "aegis-scan\t2"),
            ("1\t838860800", "2\t838860800"), // under nothing
            ("1\t104857600", "0\t104857600"), // a second root
            ("1\t104857600", "1\t-5"),
            ("kinds\t1 2", "kinds\t1"),
            ("nodes\t6", "nodes\t7"),
        ];
        for (from, to) in bad {
            assert!(whole.contains(from), "{from}");
            assert_eq!(parse(&whole.replacen(from, to, 1)), None, "{to}");
        }
    }

    #[test]
    fn what_cannot_be_saved_leaves_nothing() {
        let d = tempdir().unwrap();
        assert!(save(&d.path().join("not-there"), &one(1)).is_err());
        // a folder in the way of the last step
        let scan = one(1_797_800_000);
        fs::create_dir_all(d.path().join("20261220T205320Z.tsv/x")).unwrap();
        assert!(save(d.path(), &scan).is_err());
        assert!(!d.path().join("new").exists());
    }

    /// Hourly for 60 days, over a change of the clocks: at every moment there
    /// is one from about a day, a week and a month ago, and they are few.
    #[test]
    fn scanning_every_hour_keeps_a_day_a_week_and_a_month() {
        let start = Madrid.with_ymd_and_hms(2026, 9, 14, 0, 20, 0).unwrap();
        let mut kept: Vec<(i64, u64)> = Vec::new();
        for hour in 0..60 * 24 {
            let now = start + Duration::hours(hour);
            kept.push((now.timestamp(), 700_000));
            let stay = keep(&kept, &now, LIMIT);
            let mut stay = stay.into_iter();
            kept.retain(|_| stay.next().unwrap());
            assert!(kept.len() <= 13, "{} at {now}", kept.len());
            assert_eq!(kept.last().unwrap().0, now.timestamp());
            let dates: Vec<i64> = kept.iter().map(|k| k.0).collect();
            let away = |p: Period| {
                let days = (now.timestamp() - p.closest(&dates, now.timestamp()).unwrap()) as f64;
                days / 86_400.0
            };
            if hour > 45 * 24 {
                let (d, w, m) = (away(Period::Day), away(Period::Week), away(Period::Month));
                assert!((0.5..=1.5).contains(&d), "{d} days at {now}");
                assert!((6.0..=8.0).contains(&w), "{w} days at {now}");
                assert!((26.0..=34.0).contains(&m), "{m} days at {now}");
            }
        }
    }

    #[test]
    fn past_the_limit_the_oldest_go_and_never_the_last() {
        let now = Utc.with_ymd_and_hms(2026, 12, 20, 12, 0, 0).unwrap();
        let days = |n: i64| (now - Duration::days(n)).timestamp();
        let scans = [(days(3), 10), (days(2), 30), (days(1), 30), (days(0), 30)];
        assert_eq!(keep(&scans, &now, 100), [true; 4]);
        assert_eq!(keep(&scans, &now, 90), [false, true, true, true]);
        assert_eq!(keep(&scans, &now, 70), [false, false, true, true]);
        assert_eq!(keep(&scans, &now, 5), [false, false, false, true]);
        assert!(keep(&[], &now, 5).is_empty());
    }

    #[test]
    fn pruning_touches_only_scans() {
        let d = tempdir().unwrap();
        let now = DateTime::from_timestamp(1_797_800_000, 0).unwrap();
        for hours in [0, 1, 2] {
            save(d.path(), &one(now.timestamp() - hours * 3600)).unwrap();
        }
        fs::write(d.path().join("notes.txt"), "mine").unwrap();
        prune(d.path(), &now);
        let left: Vec<i64> = list(d.path()).iter().map(|s| s.at).collect();
        assert_eq!(left, [now.timestamp()]);
        assert!(d.path().join("notes.txt").exists());
    }
}

mod grew {
    use super::*;

    /// `path +MiB`, with a `*` when it was not there.
    fn list(old: &[(u16, &str, u64)], new: &[(u16, &str, u64)]) -> Vec<String> {
        let g = growth(&made(0, old), &made(9, new));
        g.branches
            .iter()
            .map(|b| {
                let mark = if b.new { "*" } else { "" };
                format!("/{}{mark} +{}", b.path.join("/"), b.grew >> 20)
            })
            .collect()
    }

    #[test]
    fn a_deep_branch_is_named_where_it_grew() {
        let old = [
            (0, "/", 1000),
            (1, "home", 900),
            (2, "ana", 900),
            (3, "Steam", 500),
            (4, "common", 500),
            (5, "Old", 500),
            (3, "Docs", 400),
            (1, "usr", 100),
        ];
        let new = [
            (0, "/", 15_060),
            (1, "home", 14_950),
            (2, "ana", 14_950),
            (3, "Steam", 14_500),
            (4, "common", 14_500),
            (5, "Game", 14_000),
            (6, "data", 13_900),
            (5, "Old", 500),
            (3, "Docs", 450),
            (1, "usr", 110),
        ];
        assert_eq!(
            list(&old, &new),
            [
                "/home/ana/Steam/common/Game* +14000",
                "/home/ana/Docs +50",
                "/usr +10",
            ]
        );
    }

    #[test]
    fn a_folder_that_grew_everywhere_is_named_itself() {
        let old = [
            (0, "/", 100),
            (1, "home", 100),
            (2, "ana", 100),
            (3, "Photos", 50),
            (4, "a", 10),
            (4, "b", 10),
            (4, "c", 10),
            (4, "d", 10),
            (4, "e", 10),
        ];
        let new = [
            (0, "/", 200),
            (1, "home", 200),
            (2, "ana", 200),
            (3, "Photos", 150),
            (4, "a", 30),
            (4, "b", 30),
            (4, "c", 30),
            (4, "d", 30),
            (4, "e", 30),
        ];
        assert_eq!(list(&old, &new), ["/home/ana/Photos +100"]);
    }

    /// What shrank does not hide what grew beside it.
    #[test]
    fn a_folder_that_shrank_shows_what_grew_in_it() {
        let old = [
            (0, "/", 900),
            (1, "a", 900),
            (2, "gone", 700),
            (2, "b", 200),
        ];
        let new = [(0, "/", 500), (1, "a", 500), (2, "b", 500)];
        assert_eq!(list(&old, &new), ["/a/b +300"]);
        let g = growth(&made(0, &old), &made(9, &new));
        assert_eq!((g.since, g.net), (0, -(400 << 20)));
    }

    /// It passed the 100 MB a file needs to be in the tree: it did not appear
    /// with all of them.
    #[test]
    fn a_file_that_was_a_little_smaller_grew_a_little() {
        let old = [(0, "/", 99), (1, "vm", 99)];
        let new = [(0, "/", 105), (1, "vm", 105), (2, "disk.img*", 105)];
        assert_eq!(list(&old, &new), ["/vm +6"]);
        let later = [(0, "/", 305), (1, "vm", 305), (2, "disk.img*", 305)];
        assert_eq!(list(&new, &later), ["/vm/disk.img +200"]);
    }

    #[test]
    fn a_folder_that_did_not_open_before_is_no_growth() {
        let old = [(0, "/", 10), (1, "root!", 0), (1, "usr", 10)];
        let new = [(0, "/", 90), (1, "root", 70), (1, "usr", 20)];
        assert_eq!(list(&old, &new), ["/usr +10"]);
    }

    #[test]
    fn nothing_grew() {
        let same = [(0, "/", 10), (1, "usr", 10)];
        assert!(list(&same, &same).is_empty());
        let empty = growth(&Scan::default(), &made(9, &same));
        assert!(empty.branches.is_empty());
    }

    #[test]
    fn ten_at_most_the_largest_first() {
        let names: Vec<String> = (0..15).map(|i| format!("d{i:02}")).collect();
        let tree = |f: fn(u64) -> u64| {
            let sizes: Vec<u64> = (0..15).map(f).collect();
            let mut v = vec![(0, "/", sizes.iter().sum())];
            v.extend(names.iter().zip(sizes).map(|(n, s)| (1, n.as_str(), s)));
            v
        };
        let grew = list(&tree(|_| 5), &tree(|i| 10 + i));
        assert_eq!(grew.len(), 10);
        assert_eq!(
            (grew[0].as_str(), grew[9].as_str()),
            ("/d14 +19", "/d05 +10")
        );
    }

    #[test]
    fn the_closest_scan_to_a_period() {
        let day = 86_400;
        let dates = [0, 23 * day, 28 * day, 29 * day, 30 * day];
        let closest = |p: Period| p.closest(&dates, 30 * day);
        assert_eq!(closest(Period::Day), Some(29 * day));
        assert_eq!(closest(Period::Week), Some(23 * day));
        assert_eq!(closest(Period::Month), Some(0));
        assert_eq!(Period::Day.closest(&dates[..1], 0), None, "only itself");
    }
}

/// The process that scans and the thread that listens to it. Only made-up
/// scans: none of these tests walks the PC's disk for more than a moment.
#[cfg(any(target_os = "linux", windows))]
mod run {
    use super::*;
    use aegis::app::ModuleEvent;
    use aegis::disk::run::{Ask, End, Found, Report, Unsaved, Walking, folder, spawn_with};
    use aegis::disk::store::{save, text};
    use std::fs::{self, File};
    use std::io::{BufRead, BufReader};
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::time::{Duration, Instant};
    use tempfile::{TempDir, tempdir};

    const SOON: Duration = Duration::from_secs(20);

    fn next(rx: &Receiver<ModuleEvent>) -> Report {
        match rx.recv_timeout(SOON) {
            Ok(ModuleEvent::Scan(r)) => r,
            other => panic!("{other:?}"),
        }
    }

    /// The disk's thread, with a script in place of `aegis --scan`.
    #[cfg(target_os = "linux")]
    fn thread(d: &TempDir, script: &str) -> (Sender<Ask>, Receiver<ModuleEvent>) {
        use std::os::unix::fs::PermissionsExt;
        let program = d.path().join("fake");
        let text = d.path().join("fake.txt");
        fs::write(&text, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&text, fs::Permissions::from_mode(0o755)).unwrap();
        // Another process writes the program: a file this one had open to write
        // can be inherited by a test that starts its own at that moment, and
        // Linux does not run a file somebody can still write.
        let copied = std::process::Command::new("cp")
            .args([&text, &program])
            .status();
        assert!(copied.unwrap().success());
        let (tx, rx) = channel();
        (spawn_with(tx, d.path().into(), program), rx)
    }

    /// A batch file there: its `echo` ends a line in `\r\n`.
    #[cfg(windows)]
    fn thread(d: &TempDir, script: &str) -> (Sender<Ask>, Receiver<ModuleEvent>) {
        let program = d.path().join("fake.cmd");
        fs::write(&program, format!("@echo off\r\n{script}\r\n")).unwrap();
        let (tx, rx) = channel();
        (spawn_with(tx, d.path().into(), program), rx)
    }

    /// The same script in the shell of each system.
    fn script<'a>(sh: &'a str, cmd: &'a str) -> &'a str {
        if cfg!(windows) { cmd } else { sh }
    }

    fn at(days: i64) -> Scan {
        let when = chrono::Utc::now().timestamp() - days * 86_400;
        let size = (1000 - 10 * days) as u64;
        made(when, &[(0, "/", size), (1, "usr", size)])
    }

    #[test]
    fn what_is_saved_comes_with_what_grew() {
        let d = tempdir().unwrap();
        let (ask, rx) = thread(&d, "");
        ask.send(Ask::Load).unwrap();
        assert_eq!(next(&rx), Report::Space(Vec::new()));
        assert_eq!(next(&rx), Report::Found(None), "nothing yet");

        let dir = folder(d.path());
        fs::create_dir(&dir).unwrap();
        for days in [0, 1, 7] {
            save(&dir, &at(days)).unwrap();
        }
        // the one from a month ago is damaged: the next closest is a week's
        let month = save(&dir, &at(30)).unwrap();
        fs::write(month, "aegis-scan\t1\n").unwrap();
        ask.send(Ask::Load).unwrap();
        next(&rx);
        let Report::Found(Some(found)) = next(&rx) else {
            panic!("no scan")
        };
        assert_eq!(found.scan.total(), 1000 << 20);
        let grew = found.growth.clone().map(|g| g.unwrap().net >> 20);
        assert_eq!(grew, [10, 70, 70]);
        assert_eq!(found.kept.0, 4);

        ask.send(Ask::Load).unwrap();
        next(&rx);
        ask.send(Ask::Load).unwrap();
        let again = next(&rx);
        assert!(matches!(again, Report::Space(_)), "read again: {again:?}");
    }

    #[test]
    fn a_scan_from_the_future_is_not_the_newest() {
        let old = at(3);
        let d = tempdir().unwrap();
        save(d.path(), &old).unwrap();
        save(d.path(), &at(-2)).unwrap();
        let all = aegis::disk::store::list(d.path());
        let now = chrono::Utc::now().timestamp();
        assert_eq!(Found::newest(&all, now).unwrap().scan.at, old.at);
    }

    #[test]
    fn a_scan_tells_how_it_goes_and_how_it_ended() {
        let d = tempdir().unwrap();
        let says = script(
            r"printf 'walking\t5\t700\t1000\nsaved\n'",
            "echo walking\t5\t700\t1000\r\necho saved",
        );
        let (ask, rx) = thread(&d, says);
        ask.send(Ask::Scan).unwrap();
        let walking = Walking {
            files: 5,
            bytes: 700,
            used: 1000,
        };
        assert_eq!(next(&rx), Report::Walking(walking));
        // what it saved is read by itself, before or after the end is told
        let mut all = [next(&rx), next(&rx), next(&rx)].to_vec();
        all.retain(|r| matches!(r, Report::Ended(_)));
        assert_eq!(all, [Report::Ended(End::Saved)]);

        for (says, end) in [("echo busy", End::Busy), ("exit 1", End::Failed)] {
            let d = tempdir().unwrap();
            let (ask, rx) = thread(&d, says);
            ask.send(Ask::Scan).unwrap();
            assert_eq!(next(&rx), Report::Ended(end), "{says}");
        }
    }

    #[test]
    fn a_scan_that_could_not_be_saved_is_shown() {
        let d = tempdir().unwrap();
        fs::write(d.path().join("result"), text(&at(0))).unwrap();
        let result = d.path().join("result");
        let says = if cfg!(windows) {
            format!("echo unsaved\tfull\r\ntype \"{}\"", result.display())
        } else {
            format!(r"printf 'unsaved\tfull\n'; cat '{}'", result.display())
        };
        let (ask, rx) = thread(&d, &says);
        ask.send(Ask::Scan).unwrap();
        let Report::Found(Some(found)) = next(&rx) else {
            panic!("no scan")
        };
        assert_eq!(found.scan.total(), 1000 << 20);
        assert_eq!(next(&rx), Report::Ended(End::Unsaved(Unsaved::Full)));
    }

    #[test]
    fn a_cancelled_scan_ends_at_once_and_another_can_start() {
        let d = tempdir().unwrap();
        // `exec`: the signal reaches what is running
        #[cfg(target_os = "linux")]
        let (ask, rx) = thread(&d, r"printf 'walking\t1\t1\t9\n'; exec sleep 60");
        // what a batch file starts outlives it, so this is aegis itself, on
        // this PC's disk, ended at its first line
        #[cfg(windows)]
        let (ask, rx) = {
            let (tx, rx) = channel();
            let aegis = env!("CARGO_BIN_EXE_aegis").into();
            (spawn_with(tx, d.path().into(), aegis), rx)
        };
        for _ in 0..2 {
            ask.send(Ask::Scan).unwrap();
            assert!(matches!(next(&rx), Report::Walking(_)));
            ask.send(Ask::Scan).unwrap(); // one is enough
            let start = Instant::now();
            ask.send(Ask::Cancel).unwrap();
            assert_eq!(next(&rx), Report::Ended(End::Cancelled));
            assert!(start.elapsed() < Duration::from_secs(10));
        }
    }

    fn scan_into(data: &Path) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_aegis"));
        c.arg("--scan").env("AEGIS_DATA", data);
        c.stdout(Stdio::piped());
        c
    }

    #[test]
    fn two_at_once_are_one() {
        let d = tempdir().unwrap();
        fs::create_dir(folder(d.path())).unwrap();
        let lock = File::create(folder(d.path()).join("lock")).unwrap();
        lock.lock().unwrap();
        let out = scan_into(d.path()).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "busy\n");
        assert!(!out.status.success());
    }

    #[test]
    fn when_nobody_listens_any_more_it_ends_and_saves_nothing() {
        let d = tempdir().unwrap();
        let mut child = scan_into(d.path()).spawn().unwrap();
        let mut line = String::new();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        out.read_line(&mut line).unwrap();
        assert!(line.starts_with("walking\t"), "{line}");
        drop(out);
        assert!(!child.wait().unwrap().success());
        let left: Vec<_> = fs::read_dir(folder(d.path())).unwrap().collect();
        assert_eq!(left.len(), 1, "only the lock: {left:?}");
    }
}
