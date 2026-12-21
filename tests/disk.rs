//! The Disk screen's data: the walk over made-up trees, what is kept of it
//! and for how long, and what grew.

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
        fs::set_permissions(&shut, fs::Permissions::from_mode(0)).unwrap();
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
