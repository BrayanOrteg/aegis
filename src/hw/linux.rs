//! The hardware on Linux, from `/proc` and `/sys`, without privileges.
//!
//! Sensors are found by their driver's name and their label, never by their
//! hwmon number, which changes between boots. The files stay open between
//! readings: opening them costs more than reading them.

use super::proc::{self, Proc};
use super::{Core, Cpu, DiskIo, Gpu, MAX_GAP, Ram, Sample, Space, Want};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};

/// Seconds between two looks at the free space.
const SPACE_EVERY: f64 = 10.0;
/// Seconds between two searches for a sensor that is missing: a driver loaded
/// late, a GPU that came back under another number.
const RESCAN: f64 = 60.0;

/// The chips that know the CPU's temperature, and the labels to prefer. On
/// the Ryzens where they differ, `Tctl` is `Tdie` plus an offset for the fans.
const CPU_TEMPS: [(&str, &[&str]); 3] = [
    ("k10temp", &["Tdie", "Tctl"]),
    ("zenpower", &["Tdie", "Tctl"]),
    ("coretemp", &["Package id 0"]),
];

/// A file that is read again and again.
#[derive(Debug)]
struct Source {
    path: PathBuf,
    file: Option<File>,
}

impl Source {
    fn new(path: PathBuf) -> Source {
        Source { path, file: None }
    }

    /// The whole file. `None` when it cannot be read; the next call opens it
    /// again.
    fn read<'b>(&mut self, buf: &'b mut Vec<u8>) -> Option<&'b str> {
        if self.file.is_none() {
            self.file = File::open(&self.path).ok();
        }
        let file = self.file.as_ref()?;
        if buf.is_empty() {
            buf.resize(4096, 0);
        }
        let mut n = 0;
        loop {
            match file.read_at(&mut buf[n..], n as u64) {
                Ok(0) => break,
                Ok(k) => n += k,
                Err(_) => {
                    self.file = None;
                    return None;
                }
            }
            if n == buf.len() {
                buf.resize(n * 2, 0);
            }
        }
        std::str::from_utf8(&buf[..n]).ok()
    }
}

/// One number in one file, in the unit `scale` turns it into.
#[derive(Debug)]
struct Sensor {
    source: Source,
    scale: f64,
}

impl Sensor {
    fn new(path: PathBuf, scale: f64) -> Sensor {
        Sensor {
            source: Source::new(path),
            scale,
        }
    }

    fn read(&mut self, buf: &mut Vec<u8>) -> Option<f64> {
        let v: f64 = self.source.read(buf)?.trim().parse().ok()?;
        Some(v * self.scale)
    }
}

/// The GPU's files; the ones this card or driver lacks are `None`.
#[derive(Debug, Default)]
struct GpuFiles {
    /// Its PCI address, as its clients know it.
    pci: Option<String>,
    name: Option<String>,
    load: Option<Sensor>,
    core_mhz: Option<Sensor>,
    mem_mhz: Option<Sensor>,
    mem_load: Option<Sensor>,
    bytes_per_mhz: Option<f64>,
    vram_used: Option<Sensor>,
    vram_total: Option<Sensor>,
    edge: Option<Sensor>,
    junction: Option<Sensor>,
    mem_temp: Option<Sensor>,
    fan: Option<Sensor>,
    mv: Option<Sensor>,
    cap_w: Option<Sensor>,
}

/// A CPU's running totals: all its time, and the part it was idle.
#[derive(Clone, Copy, Debug)]
struct Ticks {
    total: u64,
    idle: u64,
}

/// The counters of the previous reading.
#[derive(Debug, Default)]
struct Last {
    at: f64,
    cpu: Option<Ticks>,
    cores: BTreeMap<usize, Ticks>,
    /// Bytes read and written, per disk.
    disks: BTreeMap<String, (u64, u64)>,
}

pub struct Reader {
    root: PathBuf,
    buf: Vec<u8>,
    stat: Source,
    meminfo: Source,
    diskstats: Source,
    cpu_name: Option<String>,
    cpu_temp: Option<Sensor>,
    /// Each logical CPU's clock, by number.
    clocks: Vec<Sensor>,
    gpu: Option<GpuFiles>,
    /// Whether a name in `diskstats` is a whole, physical disk.
    physical: BTreeMap<String, bool>,
    scanned: Option<f64>,
    last: Option<Last>,
    space: Option<(f64, Option<Space>)>,
    /// Only while they are asked for.
    processes: Option<proc::linux::Reader>,
}

impl Reader {
    /// `root` is what `/proc` and `/sys` hang from: `/`, or a made-up tree.
    pub fn new(root: &Path) -> Reader {
        let proc = root.join("proc");
        Reader {
            root: root.to_path_buf(),
            buf: Vec::new(),
            stat: Source::new(proc.join("stat")),
            meminfo: Source::new(proc.join("meminfo")),
            diskstats: Source::new(proc.join("diskstats")),
            cpu_name: cpu_name(&proc.join("cpuinfo")),
            cpu_temp: None,
            clocks: Vec::new(),
            gpu: None,
            physical: BTreeMap::new(),
            scanned: None,
            last: None,
            space: None,
            processes: None,
        }
    }

    /// One reading at `now`, in Unix seconds. What is counted since the
    /// previous reading (loads, disk traffic) is missing from the first one,
    /// after `MAX_GAP` seconds, and when a counter went backwards.
    pub fn read(&mut self, now: f64, want: Want) -> Sample {
        let missing = self.cpu_temp.is_none() || self.gpu.is_none();
        let due = |t: f64| missing && !(0.0..RESCAN).contains(&(now - t));
        if self.scanned.is_none_or(due) {
            self.scanned = Some(now);
            self.scan();
        }
        let old = self.last.take().unwrap_or_default();
        let dt = now - old.at;
        let mut new = Last {
            at: now,
            ..Last::default()
        };
        if let Some(text) = self.stat.read(&mut self.buf) {
            (new.cpu, new.cores) = ticks(text);
        }
        if let Some(text) = self.diskstats.read(&mut self.buf) {
            let (physical, sys) = (&mut self.physical, self.root.join("sys/block"));
            new.disks = sectors(text)
                .filter(|(name, _)| {
                    *physical
                        .entry((*name).to_string())
                        // zram, loop and dm have no device; partitions are
                        // not in `sys/block`
                        .or_insert_with(|| sys.join(name).join("device").exists())
                })
                .map(|(name, bytes)| (name.to_string(), bytes))
                .collect();
        }
        let temp = value(&mut self.cpu_temp, &mut self.buf);
        if temp.is_none() {
            self.cpu_temp = None; // its driver was reloaded: look for it again
        }
        let near = dt > 0.0 && dt <= MAX_GAP;
        let since = |a: Option<&Ticks>, b: Option<&Ticks>| load(a.filter(|_| near)?, b?);
        let sample = Sample {
            t: now as i64,
            cpu: Cpu {
                name: self.cpu_name.clone(),
                load: since(old.cpu.as_ref(), new.cpu.as_ref()),
                temp,
            },
            cores: if want.detail {
                self.cores(&new, |i| since(old.cores.get(&i), new.cores.get(&i)))
            } else {
                Vec::new()
            },
            ram: self
                .meminfo
                .read(&mut self.buf)
                .map(ram)
                .unwrap_or_default(),
            gpu: self.gpu(want.detail),
            disk_io: near.then(|| traffic(&old.disks, &new.disks, dt)).flatten(),
            space: self.space(now),
        };
        self.last = Some(new);
        sample
    }

    /// The processes at `now`, after a `read` (it finds the GPU and counts
    /// the CPUs). What is counted since the previous reading is missing from
    /// the first one, and nothing is kept once they are not wanted.
    pub fn processes(&mut self, now: f64, want: Want) -> Option<Vec<Proc>> {
        if !want.processes {
            self.processes = None;
            return None;
        }
        let ask = proc::linux::Ask {
            cpus: self.last.as_ref().map_or(1, |l| l.cores.len()),
            gpu: self.gpu.as_ref().and_then(|g| g.pci.as_deref()),
            io: want.io,
        };
        let proc = self.root.join("proc");
        let reader = self
            .processes
            .get_or_insert_with(|| proc::linux::Reader::new(proc));
        Some(reader.read(now, ask))
    }

    fn cores(&mut self, new: &Last, load: impl Fn(usize) -> Option<f64>) -> Vec<Core> {
        let n = new.cores.keys().last().map_or(0, |last| last + 1);
        let cpus = self.root.join("sys/devices/system/cpu");
        while self.clocks.len() < n {
            let cpu = cpus.join(format!("cpu{}/cpufreq/scaling_cur_freq", self.clocks.len()));
            self.clocks.push(Sensor::new(cpu, 1e-3));
        }
        (0..n)
            .map(|i| Core {
                load: load(i),
                mhz: self.clocks[i].read(&mut self.buf),
            })
            .collect()
    }

    fn gpu(&mut self, detail: bool) -> Gpu {
        let Some(g) = &mut self.gpu else {
            return Gpu::default();
        };
        let buf = &mut self.buf;
        let mut gpu = Gpu {
            name: g.name.clone(),
            load: value(&mut g.load, buf),
            core_mhz: value(&mut g.core_mhz, buf),
            vram_used: value(&mut g.vram_used, buf).map(|b| b as u64),
            vram_total: value(&mut g.vram_total, buf).map(|b| b as u64),
            edge: value(&mut g.edge, buf),
            ..Gpu::default()
        };
        if detail {
            gpu.mem_mhz = value(&mut g.mem_mhz, buf);
            gpu.mem_load = value(&mut g.mem_load, buf);
            let peak = |mhz: f64| Some(mhz * g.bytes_per_mhz?);
            gpu.mem_peak = gpu.mem_mhz.and_then(peak);
            gpu.junction = value(&mut g.junction, buf);
            gpu.mem_temp = value(&mut g.mem_temp, buf);
            gpu.fan = value(&mut g.fan, buf);
            gpu.mv = value(&mut g.mv, buf);
            gpu.cap_w = value(&mut g.cap_w, buf);
        }
        if gpu.vram_total.is_none() {
            self.gpu = None; // the card is gone: look for it again
        }
        gpu
    }

    fn space(&mut self, now: f64) -> Option<Space> {
        if let Some((at, space)) = self.space
            && (0.0..SPACE_EVERY).contains(&(now - at))
        {
            return space;
        }
        let space = crate::data::space::system_volume().ok().map(|v| v.1);
        self.space = Some((now, space));
        space
    }

    fn scan(&mut self) {
        let sys = self.root.join("sys/class");
        if self.cpu_temp.is_none() {
            self.cpu_temp = cpu_temp(&sys.join("hwmon"));
        }
        if self.gpu.is_none() {
            self.gpu = gpu_files(&sys.join("drm"), &self.root);
        }
    }

    /// `aegis --sensors`: every value and the file it came from, for when one
    /// is missing (and for bug reports).
    pub fn report(&mut self, s: &Sample) -> String {
        let mut out = String::new();
        let mut line = |name: &str, value: Option<String>, from: Option<&Path>| {
            let value = value.unwrap_or_else(|| "cannot be read".into());
            let from = from.map_or("no such sensor".into(), |p| p.display().to_string());
            out += &format!("  {name:<14}{value:<26}{from}\n");
        };
        let at = |s: &Option<Sensor>| s.as_ref().map(|s| s.source.path.clone());
        let gib = |b: u64| format!("{:.2} GiB", b as f64 / f64::from(1 << 30));
        let unit = |v: Option<f64>, unit: &str| v.map(|v| format!("{v:.1} {unit}"));
        let (stat, mem) = (self.stat.path.as_path(), self.meminfo.path.as_path());

        line(
            "CPU",
            s.cpu.name.clone(),
            Some(&self.root.join("proc/cpuinfo")),
        );
        line("load", unit(s.cpu.load, "%"), Some(stat));
        line(
            "temperature",
            unit(s.cpu.temp, "°C"),
            at(&self.cpu_temp).as_deref(),
        );
        line(
            "clock",
            unit(s.cpu_mhz(), "MHz"),
            Some(Path::new("the fastest of these")),
        );
        for (i, c) in s.cores.iter().enumerate() {
            let text = format!(
                "{}, {}",
                unit(c.load, "%").unwrap_or("—".into()),
                unit(c.mhz, "MHz").unwrap_or("—".into())
            );
            line(
                &format!("cpu{i}"),
                Some(text),
                Some(&self.clocks[i].source.path),
            );
        }
        line("RAM used", s.ram.used.map(gib), Some(mem));
        line("RAM total", s.ram.total.map(gib), Some(mem));
        line("swap used", s.ram.swap.map(gib), Some(mem));

        let none = GpuFiles::default();
        let g = self.gpu.as_ref().unwrap_or(&none);
        line(
            "GPU",
            s.gpu.name.clone(),
            g.name.as_ref().map(|_| Path::new(AMD_NAMES)),
        );
        line("load", unit(s.gpu.load, "%"), at(&g.load).as_deref());
        line(
            "core clock",
            unit(s.gpu.core_mhz, "MHz"),
            at(&g.core_mhz).as_deref(),
        );
        line(
            "memory clock",
            unit(s.gpu.mem_mhz, "MHz"),
            at(&g.mem_mhz).as_deref(),
        );
        line(
            "memory load",
            unit(s.gpu.mem_load, "%"),
            at(&g.mem_load).as_deref(),
        );
        line(
            "bandwidth",
            s.gpu.bandwidth().map(|b| format!("~{:.0} GB/s", b / 1e9)),
            Some(Path::new("memory load × clock × bus")),
        );
        line(
            "VRAM used",
            s.gpu.vram_used.map(gib),
            at(&g.vram_used).as_deref(),
        );
        line(
            "VRAM total",
            s.gpu.vram_total.map(gib),
            at(&g.vram_total).as_deref(),
        );
        line("edge", unit(s.gpu.edge, "°C"), at(&g.edge).as_deref());
        line(
            "junction",
            unit(s.gpu.junction, "°C"),
            at(&g.junction).as_deref(),
        );
        line(
            "memory temp.",
            unit(s.gpu.mem_temp, "°C"),
            at(&g.mem_temp).as_deref(),
        );
        line("fan", unit(s.gpu.fan, "rpm"), at(&g.fan).as_deref());
        line("voltage", unit(s.gpu.mv, "mV"), at(&g.mv).as_deref());
        line(
            "power limit",
            unit(s.gpu.cap_w, "W"),
            at(&g.cap_w).as_deref(),
        );

        let io = s.disk_io;
        let rate = |b: f64| format!("{:.2} MB/s", b / 1e6);
        let disks: Vec<&str> = self
            .physical
            .iter()
            .filter_map(|(name, &yes)| yes.then_some(name.as_str()))
            .collect();
        let from = PathBuf::from(format!(
            "{} ({})",
            self.diskstats.path.display(),
            disks.join(", ")
        ));
        line("disk read", io.map(|d| rate(d.read)), Some(&from));
        line("disk written", io.map(|d| rate(d.written)), Some(&from));
        let volume = Some(Path::new("statvfs(/)"));
        line("volume", s.space.map(|v| gib(v.total)), volume);
        line("free", s.space.map(|v| gib(v.available)), volume);
        out
    }
}

fn value(s: &mut Option<Sensor>, buf: &mut Vec<u8>) -> Option<f64> {
    s.as_mut()?.read(buf)
}

/// The share of the time between two readings that a CPU was not idle.
fn load(old: &Ticks, new: &Ticks) -> Option<f64> {
    let total = new.total.checked_sub(old.total).filter(|&d| d > 0)?;
    let idle = new.idle.checked_sub(old.idle)?;
    Some(100.0 * (1.0 - idle as f64 / total as f64).max(0.0))
}

/// `cpu  user nice system idle iowait irq softirq steal guest guest_nice`:
/// guest time is already inside user's.
fn ticks(text: &str) -> (Option<Ticks>, BTreeMap<usize, Ticks>) {
    let (mut all, mut cores) = (None, BTreeMap::new());
    for line in text.lines().take_while(|l| l.starts_with("cpu")) {
        let mut f = line.split_ascii_whitespace();
        let name = f.next().unwrap_or_default();
        let v: Vec<u64> = f.take(8).map_while(|v| v.parse().ok()).collect();
        if v.len() < 4 {
            continue;
        }
        let t = Ticks {
            total: v.iter().sum(),
            idle: v[3] + v.get(4).unwrap_or(&0),
        };
        match name["cpu".len()..].parse() {
            Ok(i) => {
                cores.insert(i, t);
            }
            Err(_) => all = Some(t),
        }
    }
    (all, cores)
}

fn ram(text: &str) -> Ram {
    let field = |name: &str| {
        let line = text.lines().find_map(|l| l.strip_prefix(name))?;
        let kb: u64 = line.strip_suffix("kB")?.trim().parse().ok()?;
        Some(kb * 1024)
    };
    let less = |a: Option<u64>, b: Option<u64>| a?.checked_sub(b?);
    let total = field("MemTotal:");
    Ram {
        used: less(total, field("MemAvailable:")),
        total,
        swap: less(field("SwapTotal:"), field("SwapFree:")),
    }
}

/// Bytes read and written by each name of `diskstats`; its sectors are 512
/// bytes on every disk.
fn sectors(text: &str) -> impl Iterator<Item = (&str, (u64, u64))> {
    text.lines().filter_map(|l| {
        let f: Vec<&str> = l.split_ascii_whitespace().take(10).collect();
        let bytes = |i: usize| Some(f.get(i)?.parse::<u64>().ok()? * 512);
        Some((*f.get(2)?, (bytes(5)?, bytes(9)?)))
    })
}

/// The disks in both readings, added up; a counter that went backwards is a
/// disk that was plugged in again, and the whole reading says nothing.
fn traffic(
    old: &BTreeMap<String, (u64, u64)>,
    new: &BTreeMap<String, (u64, u64)>,
    dt: f64,
) -> Option<DiskIo> {
    let mut sum = None;
    for (name, b) in new {
        let Some(a) = old.get(name) else { continue };
        let (r, w) = sum.unwrap_or((0, 0));
        sum = Some((r + b.0.checked_sub(a.0)?, w + b.1.checked_sub(a.1)?));
    }
    sum.map(|(r, w)| DiskIo {
        read: r as f64 / dt,
        written: w as f64 / dt,
    })
}

fn cpu_name(cpuinfo: &Path) -> Option<String> {
    let text = fs::read_to_string(cpuinfo).ok()?;
    let line = text.lines().find(|l| l.starts_with("model name"))?;
    super::short_cpu_name(line.split_once(':')?.1)
}

fn text(path: &Path) -> Option<String> {
    Some(fs::read_to_string(path).ok()?.trim().to_string())
}

/// The folders of `dir`, in a stable order.
fn folders(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| Some(e.ok()?.path()))
        .collect();
    v.sort();
    v
}

/// The `<kind>N_input` of a hwmon whose `<kind>N_label` is `label`.
fn labelled(hwmon: &Path, kind: &str, label: &str) -> Option<PathBuf> {
    folders(hwmon).into_iter().find_map(|p| {
        let name = p.file_name()?.to_str()?;
        let stem = name.strip_prefix(kind)?.strip_suffix("_label")?;
        (text(&p)? == label).then(|| hwmon.join(format!("{kind}{stem}_input")))
    })
}

fn cpu_temp(class: &Path) -> Option<Sensor> {
    let all = folders(class);
    CPU_TEMPS.iter().find_map(|(chip, labels)| {
        let hwmon = all
            .iter()
            .find(|h| text(&h.join("name")).as_deref() == Some(*chip))?;
        let path = labels
            .iter()
            .find_map(|l| labelled(hwmon, "temp", l))
            .unwrap_or_else(|| hwmon.join("temp1_input"));
        path.exists().then(|| Sensor::new(path, 1e-3))
    })
}

/// The AMD card with the most memory of its own. An integrated GPU takes a
/// small piece of the RAM, so beside a discrete one it loses.
fn gpu_files(drm: &Path, root: &Path) -> Option<GpuFiles> {
    let card = folders(drm)
        .into_iter()
        // `renderD128` is the same card again
        .filter(|c| {
            c.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("card"))
        })
        .map(|c| c.join("device"))
        .filter_map(|d| {
            let vram: u64 = text(&d.join("mem_info_vram_total"))?.parse().ok()?;
            Some((vram, d))
        })
        .max_by_key(|(vram, _)| *vram)?
        .1;
    let hwmon = folders(&card.join("hwmon")).into_iter().next();
    let file = |path: PathBuf, scale| path.exists().then(|| Sensor::new(path, scale));
    let input = |kind: &str, label: &str, scale| {
        labelled(hwmon.as_deref()?, kind, label).and_then(|p| file(p, scale))
    };
    let plain = |name: &str, scale| file(hwmon.as_ref()?.join(name), scale);
    let (kind, bus_bits) = vram(&card, root).map_or((None, 0), |(k, b)| (Some(k), b));
    Some(GpuFiles {
        // `card1/device` is a link to `…/0000:09:00.0`
        pci: fs::canonicalize(&card)
            .ok()
            .and_then(|p| Some(p.file_name()?.to_str()?.to_string()))
            .filter(|name| name.contains(':')),
        name: gpu_name(&card, root),
        load: file(card.join("gpu_busy_percent"), 1.0),
        core_mhz: input("freq", "sclk", 1e-6),
        mem_mhz: input("freq", "mclk", 1e-6 * clocking(kind).0),
        mem_load: file(card.join("mem_busy_percent"), 1.0),
        bytes_per_mhz: bytes_per_mhz(kind, bus_bits),
        vram_used: file(card.join("mem_info_vram_used"), 1.0),
        vram_total: file(card.join("mem_info_vram_total"), 1.0),
        edge: input("temp", "edge", 1e-3),
        junction: input("temp", "junction", 1e-3),
        mem_temp: input("temp", "mem", 1e-3),
        fan: plain("fan1_input", 1.0),
        mv: input("in", "vddgfx", 1.0),
        cap_w: plain("power1_cap", 1e-6),
    })
}

/// How a kind of memory (`AMDGPU_VRAM_TYPE_*`) counts the kernel's clock,
/// which is the bus's: `(times it is shown, bits each line moves per tick)`.
/// GDDR6 is sold, and shown by LACT and by AMD's own program, at twice its
/// clock: 1258 MHz is "2516 MHz". Any other memory keeps the kernel's figure,
/// and one not listed moves an unknown amount.
fn clocking(kind: Option<u32>) -> (f64, Option<f64>) {
    match kind {
        Some(5) => (1.0, Some(4.0)),  // GDDR5
        Some(6) => (1.0, Some(2.0)),  // HBM
        Some(9) => (2.0, Some(16.0)), // GDDR6
        _ => (1.0, None),
    }
}

/// What the memory can move in a second for each MHz it is shown at, in
/// bytes.
fn bytes_per_mhz(kind: Option<u32>, bus_bits: u32) -> Option<f64> {
    let (shown, per_tick) = clocking(kind);
    Some(1e6 / shown * per_tick? * f64::from(bus_bits) / 8.0)
}

/// The card's kind of memory and the width of its bus. No file tells them: the
/// driver is asked once through the card's render node, which any user can
/// open.
fn vram(card: &Path, root: &Path) -> Option<(u32, u32)> {
    use rustix::ioctl::{Setter, ioctl, opcode};

    /// `drm_amdgpu_info`, of `amdgpu_drm.h`.
    #[repr(C)]
    struct Ask {
        answer: u64,
        answer_size: u32,
        query: u32,
        unused: [u32; 4],
    }
    const INFO: rustix::ioctl::Opcode = opcode::write::<Ask>(b'd', 0x45);
    const DEV_INFO: u32 = 0x16;
    /// Where `drm_amdgpu_info_device` has its `vram_type`, in words; its
    /// `vram_bit_width` comes next.
    const VRAM_TYPE: usize = 176 / 4;

    let node = folders(&card.join("drm")).into_iter().find_map(|p| {
        let name = p.file_name()?.to_str()?.to_string();
        name.starts_with("renderD").then_some(name)
    })?;
    let file = File::open(root.join("dev/dri").join(node)).ok()?;
    let mut answer = [0u32; VRAM_TYPE + 2];
    let ask = Ask {
        answer: answer.as_mut_ptr() as u64,
        answer_size: size_of_val(&answer) as u32,
        query: DEV_INFO,
        unused: [0; 4],
    };
    // SAFETY: the opcode takes an `Ask`, and the driver writes at most
    // `answer_size` bytes at `answer`, which outlives the call.
    unsafe { ioctl(&file, Setter::<INFO, Ask>::new(ask)) }.ok()?;
    Some((answer[VRAM_TYPE], answer[VRAM_TYPE + 1]))
}

/// libdrm's list of AMD cards: `device, revision, name`, in hexadecimal.
const AMD_NAMES: &str = "/usr/share/libdrm/amdgpu.ids";

/// `AMD Radeon RX 9060 XT` → `Radeon RX 9060 XT`
fn gpu_name(card: &Path, root: &Path) -> Option<String> {
    let hex = |name: &str| {
        let v = text(&card.join(name))?;
        u32::from_str_radix(v.trim_start_matches("0x"), 16).ok()
    };
    let (device, revision) = (hex("device")?, hex("revision")?);
    let list = fs::read_to_string(root.join(AMD_NAMES.trim_start_matches('/'))).ok()?;
    let name = list.lines().find_map(|l| {
        let mut f = l.splitn(3, ',').map(str::trim);
        let id = |v: Option<&str>| u32::from_str_radix(v?, 16).ok();
        let found = id(f.next()) == Some(device) && id(f.next()) == Some(revision);
        found.then(|| f.next()).flatten()
    })?;
    Some(name.trim_start_matches("AMD ").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_gddr6_counts_twice() {
        assert_eq!(clocking(Some(9)).0, 2.0);
        assert_eq!(clocking(Some(6)).0, 1.0, "HBM");
        assert_eq!(clocking(None).0, 1.0, "it did not say");
    }

    /// Their makers' figures: an RX 9060 XT (322 GB/s), an RX 580 (256 GB/s)
    /// and a Radeon VII (1024 GB/s).
    #[test]
    fn the_most_a_memory_can_move() {
        let gb =
            |kind, bits, mhz: f64| (bytes_per_mhz(Some(kind), bits).unwrap() * mhz / 1e9).round();
        assert_eq!(gb(9, 128, 2516.0), 322.0);
        assert_eq!(gb(5, 256, 2000.0), 256.0);
        assert_eq!(gb(6, 4096, 1000.0), 1024.0);
        assert_eq!(bytes_per_mhz(Some(12), 128), None, "LPDDR5");
        assert_eq!(bytes_per_mhz(None, 0), None);
    }
}
