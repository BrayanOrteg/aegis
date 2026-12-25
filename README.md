# aegis

What the PC is doing, and what it costs: live power and its history, who uses
the hardware, the sensors and what fills the disk. In a window of its own or in
a terminal. Rust + ratatui.

![Home: the eye wakes, the Geass flies out and the ring of the four screens opens](docs/media/home.webp)

## A look

The real app on a made-up PC. System and Disk are only on Linux for now.

**Energía**: what the PC draws now; the calendar in kWh or in money; and how a
week added up.

![Energy: the live panel, the calendar and the chart](docs/media/energy.webp)

Your currency and what your kWh costs, from the app (`e`).

![The form for the price: another currency, a price and the panel with it](docs/media/price.webp)

**Sistema**: who uses the CPU, the GPU, the memory and the disk. Search an app,
open it to see its processes, close it.

![System: the apps ordered by each component, a search and the closing dialog](docs/media/system.webp)

**Sensores**: the CPU and the GPU, with their last ten minutes.

![Sensors: load, temperature, power, clocks and memory](docs/media/sensors.webp)

**Disco**: what fills the disk, by folder and by kind, and what grew.

![Disk: into a folder, the kinds of file and what grew in a week](docs/media/disk.webp)

**Mini mode**: a small window, always on top; the wheel goes from one view to
the next.

![The four mini views: Energy, System, Sensors and Disk](docs/media/mini.png)

## The screens

Design: `docs/designs/aegis.md` (project root, rev. 3), and for the tabs and
the new screens `docs/designs/aegis-pantallas.md`.

aegis opens on **Home**: an eye with the Geass sigil, and the screens it
leads to, each with one live figure. A tab bar on every other screen, and
the keys `0` to `4`, move between them:

| key | screen | |
|---|---|---|
| `0` | Inicio (Home) | the eye and the four destinations |
| `1` | Energía | what the PC draws, and what it has used |
| `2` | Sistema | who uses the CPU, the GPU, the memory and the disk (Linux; dimmed on Windows) |
| `3` | Sensores | the CPU and the GPU, with their last ten minutes |
| `4` | Disco | what fills the disk, and what grew (Linux; dimmed on Windows) |

Energy has three levels, each one deeper than the last:

- **Panel**: what the PC draws now, and what today, this week and this month
  have used.
- **Calendar**: the month by day, with the day, week or month selected.
- **Chart**: the energy or money of a range, adding up hour by hour.

Each tab keeps where it was left: Energy comes back on the calendar it was
showing. The screens are in Spanish; the code and its documentation are in
English.

## Keys

A key goes first to the screen, and only if the screen does not use it to
the keys every screen shares: `0`–`4` change tabs, `Esc` / `Backspace` undo
one thing (on Energy, go up one level; from its panel, to Home; at Home,
nothing), `c` switches fixed ↔ dynamic colours, `r` re-reads the data now,
`q` quits (in the window, hides it). The bottom line says where `Esc` goes.

| key | Home | panel | calendar | chart |
|---|---|---|---|---|
| arrows | move the selection | | `←` `→` one selection, `↑` `↓` a week (a month in month view) | `←` `→` previous / next range |
| `Enter` | open the selection | | chart of the selection | |
| `t` `w` `m` | | open the calendar on today's day / week / month | select day / week / month; the current one again goes back to today | same, for the range |
| `a` | | chart of the whole record | chart of the whole record | the whole record |
| `[` `]` | | | previous / next month | previous / next range |
| `Home` | | | today | today |
| `x` | | | kWh ↔ money | kWh ↔ money |
| space | | | | draw it again |
| `l` | | | the panel | the panel |
| `p` | | the price reading | the price reading | the price reading |
| `e` | | set the price | set the price | set the price |

On Sensores, `←` `→` go from the CPU to the GPU when both do not fit, and
`r` also reads the hardware now.

On Sistema, `←` `→` choose the box that orders the list, `↑` `↓` (and `PgUp`
`PgDn` `Home` `End`) the app; one by one, as with the wheel, the first follows
the last. `Enter` shows its processes or hides them, and `/` searches. While
the search is being written every key is text, digits and `q` too: `Enter`
keeps it, `Esc` clears it. `Esc` undoes the search, then the open app, then the
box, and then goes Home. `x` closes the app, after asking ("Closing an app",
below). In its dialog `←` `→` or `Tab` choose, `Enter` or a click on a button
answers, `Esc` or a click out of it is a no, and no other key does anything.

On Disco, `←` `→` go from one view to the next (folders, kinds, what grew),
`↑` `↓` (and `PgUp` `PgDn` `Home` `End`) choose a line, and `Enter` goes into
the folder; on what grew, to where it is. `Esc` leaves the folder, and from
`/` goes Home. `s` starts a scan, or cancels the one that is running. On what
grew, `t` `w` `m` compare with a day, a week or a month ago. `r` also reads
the saved scans again.

`l`, `p` and `e` belong to Energy and mean nothing elsewhere. While the form
for the price is open every key is its own: `↑` `↓` choose a field, `←` `→` the
currency, `Enter` goes on, `Esc` leaves it as it was.

The mouse clicks: the tabs, a destination on Home, Hoy / Semana / Mes on
the panel, a day on the calendar (double click opens its chart), and the
chart's tabs, arrows and curve (a click on the curve shows that hour). On
Sensores, a click on the other part's name does the same as the arrow. On
Sistema, a click on a box orders by it (again, stops), on an app selects it,
twice opens it, and on `/ buscar` starts a search. A right click on an app
opens its menu there, with what can be done with it: today one item, close,
or force when it did not answer (an item that cannot be done says why). A
click on `x cerrar` in the bottom line is `x`. On Disco, a click on a view, a
period or a line chooses it, twice on a line is `Enter`, on a name of the
path goes back to that folder, and on `s escanear` is `s`. The wheel moves the
selection on Home, on Sistema and on Disco. No hover: the only motion followed is the
pointer's, by Home's eye, in the window, from one cell to another, while
Home is up. Elsewhere, and in a terminal, motion would turn every pointer
move into a redraw, and the eye follows the selection.

## Home

The eye looks at what was used last, the pointer or the selection, and
after 3 s without either it goes back to its resting look. It moves at most
20 frames a second, paced like the panel's wave, and draws nothing while
still. From 84×24 the eye sits inside the ring; smaller, the destinations are
a list under a small eye; smaller still, the list alone (from 30×8). The
sigil needs an eye of 23×7 cells to read: with less, the pupil is a red disc.
The eye is Lelouch's: a heavy lid with its lashes, the fold over it in
shadow, and a wide iris the lid cuts, dark so that the sigil is what shines.
It is a pure drawing (`src/ui/eye.rs`), and all its colors are its own, like
the cat's orange: `c` does not change them. The figures are the watts,
the CPU's load, the GPU's temperature and how full the disk is; System's and
Disk's are dimmed on Windows, which does not have those screens yet.

Around the eye, the ring (`src/ui/ring.rs`): a quarter for each screen, drawn
its way. The last ten minutes of the watts in dots, of the CPU's load in a
line under two dotted ones (all of the load, and half) and of the
GPU's temperature in lamps, each point the highest of its seconds; for the
disk, blocks: what each kind of file takes in the last scan,
the largest first, and at the end what is free (without a scan, only used and
free). The chosen quarter is lit, in a quarter of a second, and its figure is
large under the eye; the others are dimmed, each with its figure beside its
name and a small planet that fills with it. A click on a quarter, on its
planet or on its name opens the screen. The window draws the ring on its own
pixels, and the terminal in braille.

The first time the window is seen, the eye wakes: it opens, light closes on
its pupil, the Geass unfolds from a slit in it and flies at you, its wings
out of the window before its point, and the quarters of the ring (in the
list, its rows) open as they obey. 3.1 s, once each time aegis-app starts.
Any key, click or wheel skips it and does what it does; moving the pointer
does not.

## Energy totals and money

Totals come from `hourly.tsv`, so they are as fresh as the timer (10 min),
while the watts are the latest 5 s sample. A span with no records reads `—`,
never `0`.

Money is not a measurement — it is your contract, so it is never guessed: until
you say what a kWh costs, there is no money on screen. `e` on Energy (or a
click on "Tarifa") opens a form with the currency, the price and, for a bill
with two, the other one. The currency (16 of them, `CURRENCIES` in
`src/tariff.rs`) only says how an amount is written, `$1.665`, `US$0.28`,
`0,28 €`: nothing is converted. It writes a file, that can be edited too:

```
~/.config/aegis/tariff          (or $AEGIS_TARIFF)
  currency = COP
  price_per_kwh = 500
  label = Example utility, subsidized rate
  price_per_kwh_above = 900
  label_above = Example utility, full rate
```

Saving changes only those lines: comments and labels stay. The first names,
`cop_per_kwh` and `cop_per_kwh_above`, are still read. A currency that is not
in the list leaves the price unknown. No installer writes this file.

With two prices, `p` switches between the two readings of the same contract, and the screen says
which one it is showing: `@ $900/kWh marginal` by default (what this PC adds
once the home has used up its subsidized allowance, the honest reading for a
house with a fridge) or `@ $500/kWh media` (what the subsidized energy costs).
aegis measures only this PC and cannot see the rest of the household.

## Panel

Full from 92×27, compact from 60×19, minimal from 40×11 (the tab bar takes
a row); anything smaller refuses with a message.

The wave at the bottom is the real total watts of the last 5 minutes on a log
scale. The ripple on top shows how hard the machine is working: its size, speed
and colour follow five bands, split by default at 40, 80, 150 and 230 W.
`~/.config/aegis/panel` moves them:

```
bands = 40, 80, 150, 230
```

Time without samples has no wave.

## Calendar

From 60×21 (with the tab bar); the side panel needs 84 columns. Each day shows its energy (or
cost) and a dot sized against the month's heaviest day; taller cells add mean
watts and a bar. Comparisons with the average leave today out, because it is
not over. A cat sleeps under the side panel where there is room (`src/ui/cat.rs`).

## Chart

From 60×19 (with the tab bar). The line is the running total; it draws itself in 2.5 s and then
stays still. Flags mark round numbers. Inside an hour the energy is spread
evenly, so on the day view a flag's minute is an estimate (`~20:40`). The dots
under the line are that hour's use. Time without records is a faint area in
another colour: the total did not grow because nothing was measured.

## Sensors

The CPU and the GPU, side by side from 92 columns, one at a time from 60×21
(with the tab bar). Every value's curve is ten minutes, kept in memory only
and read even while the window is hidden. A gap (a suspension) is blank, and
a value that cannot be read is `—`, never 0. When the hardware stops
answering, the box says since when and the watts go on, because another
thread reads them; the watts come from the sampler's CSV, never from here.

Every sensor has a box of its own, and each side a way to draw: the CPU is an
oscilloscope, a line with its colour fading under it, and the GPU an equaliser,
columns of small lamps. Each point is the highest of its seconds, so a short
peak keeps its height. The window draws the line smooth and each lamp; a
terminal gets the line in braille dots and whole bars. The memories are a field,
of which the used part is lit.

The two temperatures move by themselves, like the watts of Energía: a ripple
over the curve, larger and faster the hotter it is. The figure is the reading;
the ripple is only on the drawing. Each thread has a bar, its load and its clock; from 60×21, where the bars do not fit,
only the figures.

Temperatures have the colours of the watts: they change at 50, 65, 80 (warning)
and 90 °C (critical), 10 °C more for the hottest spot and the memory. With several GPUs it shows the one with
the most memory: on Linux an AMD one, on Windows an AMD or NVIDIA one. Intel
cards are not read yet, nor NVIDIA ones on Linux.

| value | on Linux | on Windows |
|---|---|---|
| CPU load | `/proc/stat` | the `% Processor Time` counter, as Task Manager since 2025 |
| CPU temperature | hwmon `k10temp`, `zenpower` or `coretemp` | a Ryzen's, from AMD Software (below); `—` without it |
| CPU clock (its fastest thread) and threads' clocks | `cpufreq` in `/sys/devices/system/cpu` | the `% Processor Performance` counter × the nominal clock |
| RAM and swap | `/proc/meminfo` (used = total minus available) | `GlobalMemoryStatusEx`, the `Paging File` counter |
| GPU | the `amdgpu` files in `/sys/class/drm` and their hwmon | ADL, from AMD's driver; its power limit is `—`. NVML, from NVIDIA's driver: it has no hot spot, memory temperature or voltage, which read `—` |
| GPU name | `/usr/share/libdrm/amdgpu.ids` | DXCore |

A CPU's temperature sensor is reached only through a kernel driver. On
Windows aegis installs none: it reads what AMD Software (Adrenalin) already
publishes for its own window, which it reads through Ryzen Master's driver.
So a Ryzen's temperature shows when AMD Software is installed, and reads `—`
with an Intel CPU, without AMD Software, or if a new version changes what it
publishes. `aegis --sensors` says which.

On Windows the GPU's load is the card's own sensor, as on Linux. Task Manager
shows its busiest engine instead, and reads a few points less at idle (6 for
9). Its CPU clock is a mean, not the fastest thread's.

The memory clock is the one LACT and AMD's own program show: for GDDR6,
twice the Linux kernel's figure. On an NVIDIA card it is `nvidia-smi`'s: half
what each pin moves (10501 MHz for 21 Gbps).
`Banda` is the VRAM's bandwidth, `~148 de 322 GB/s`: how busy the card says
its memory is, times what that memory can move at its present clock. It is an
estimate, the card does not count the bytes.

Every 2 s; the threads and the GPU's secondary values only while Sensors
shows. On Windows the GPU is read every 4 s while it does not, because its
driver's answer costs more than all the rest: Home's temperature may be that
old. `aegis --sensors` prints each value and where it came from.

## Sistema

Four boxes (CPU, GPU, RAM, disk) over a list with one row per app. Full from
92×27; from 60×21 the boxes are one line. Each box
draws in its own way: the CPU's line and the GPU's lamps, as in Sensores; the
RAM, a field of which the used part is lit; and the disk, a wave that goes up by
what it reads and down by what it writes. No disk says how fast it can be, so
its wave is full at the most of these ten minutes (10 MB/s at least). The
processes of an open app go in from it, names and figures (the last column has no room for it).

"Estado" is `abierta`, or how a closing goes: `cerrando…`, `no responde`. Its
letters turn when it changes, and the title says which step it is at.
The last row is always "otros / sin acceso": each total minus the rows, never
under zero, so a column adds up to what its box says.

What is an app (`src/hw/apps.rs`); the first rule that applies wins:

1. A job in a terminal: its process group, when it is not the shell's. Named
   by its first process, or by the script when that is an interpreter.
2. A Steam game: all that hangs from `reaper SteamLaunch`. Named by its
   biggest process.
3. A child of either goes with it, wherever it runs.
4. The systemd unit: an app's scope (`app-niri-firefox-11754.scope` is
   "firefox", all its windows) or a service, another user's too. One program
   in two units is one row, a scope that names nothing goes with whoever
   started it, and a generic name gives way to the program's ("brave", not
   "Chromium").
5. The rest, with the kernel, is "otros".

| column | what it is |
|---|---|
| CPU % | of the whole CPU, not of a core; with the children that ended since the last reading |
| Tiempo CPU | of the processes that are alive |
| RAM aprox. | resident minus shared: shared memory, the kernel's and a model's mapped file are in "otros" or in the cache |
| GPU % | its busiest engine (3D, compute, video, copy). Engines work at once, so the column may pass the box |
| VRAM aprox. | resident minus shared, from `fdinfo`; only of the card on screen |
| Leído/s, Escrito/s | what reached the disk, not what the cache served |

`—` is what cannot be read: of another user's process, its GPU and its disk.
Ollama as a system service is one: its CPU and RAM show, and its GPU is in
"otros". llama.cpp with Vulkan, run by you, shows everything (seen on
2026-12-14: 45 % of compute and 12.9 GiB).

### Closing an app

`x` opens a dialog with "No" marked: how many processes the app has, the three
with the most memory, and the terminal jobs or games inside it, which would
close too. The list is held still meanwhile. A row is the whole app: all its
windows, and what was started from it without a unit of its own (a browser
that a terminal opened, for one). With one of its processes selected, it is
still the app.

Yes asks it to close (SIGTERM), and the row says "cerrando…". After 5 s with
something still there it says "no responde", and `x` offers to force it
(SIGKILL to each process the row has then), with another question. One stuck
in a driver may ignore that too. SIGTERM goes to:

| row | who is asked |
|---|---|
| an app | its first processes, which close the rest. When one is a shell script (`steam.sh`, `xdg-open`), what it started too: a script dies and leaves it running |
| a terminal's job | its whole process group, one by one |
| a Steam game | all its processes: Steam's `reaper` dies and leaves the game running |

Each process is held by a `pidfd` and its start time checked before the
signal, so it cannot reach another one that got the same pid.

What cannot be closed, and `x` says why: aegis and what it runs in; the
session (`session.slice`, `init.scope`, D-Bus, the compositor, and what
started it from a text console); the X server (`xwayland-satellite`), because
every X11 app would go with it; another user's processes; and "otros". Hiding
the window, the mini mode or a window too small to show the dialog is a no.

### How it is read

The processes are read every 2 s, only while System can be seen. Who uses
the GPU is found by looking at every open file, every 10 s; a new process is
looked at as it appears. The disk is asked of each process only with its box
chosen.

### On Windows

The same screen, read without administrator rights
(`src/hw/proc/windows.rs`): one `SystemProcessInformation` question gives
every process with its CPU time, memory and I/O, the system's too, as Task
Manager asks it; the GPU comes from the `GPU Engine` and `GPU Process Memory`
counters. A reading takes about 4 ms.

Windows has no terminals' jobs, units or Steam `reaper`, so an app is told by
who started it and where its program lives (`src/hw/apps/windows.rs`):

1. A process goes with the one that started it, up to one started by a
   launcher of Windows (`explorer`, `services`, `svchost`…) or by one that
   ended. That one names the row, by its program's name; rows of one
   program are one (a browser's 25 processes, its two windows).
2. A program from another folder than its parent's is an app of its own: a
   game a launcher started, a command typed in a terminal. One cut a line,
   the nearest its top, so what a command or a game starts stays with it. A
   subfolder of the parent's, a program of Windows (`cmd`, `conhost`), a web
   view's engine and a terminal's console do not cut.
3. A service is a row of its own: `MsMpEng` is Defender.
4. Windows' own processes are one row, "Windows": the kernel's, the
   session's, `dwm`, `explorer`, the shared `svchost`s and what they start.
   A task that `svchost` started elevated cannot be told from Windows'
   brokers, and goes there too. A shell opened from the desktop is an app.

| column | on Windows |
|---|---|
| CPU % | without the children that ended: Windows does not keep them |
| RAM aprox. | the private working set, Task Manager's "Memoria" |
| GPU %, VRAM aprox. | Task Manager's, of every GPU |
| Leído/s, Escrito/s | all its file and device I/O, not only the disk's |

Closing asks with `WM_CLOSE` to the app's windows, as their close button. One
without a window "no responde" at once, and forcing (`TerminateProcess`) is
asked for, as on Linux. What is not in your session (services, another
person's) is "de otro usuario": Windows refuses it without administrator
rights. "Windows" cannot be closed: "es parte de Windows". In the mini view
the right button turns which component leads; the window's menu is on the
tray icon.

## Disco

The free space on top, with what changed since yesterday (from `space.tsv`, no
scan needed), and under it the last scan in three views. From 60×21 (with the
tab bar). From 92 columns, a map of the same lines beside the list, and the
free space of the last days, one line each, where there is height for it. In
the map a box's area is its size; the smallest are drawn somewhat larger, to
be seen, and the figures are exact. While a scan runs a floppy takes the
map's place: its tracks fill with the approximate percentage, they are not
the disk's own.

- **Carpetas**: the folders, the largest first. "lo demás" is what has no line
  of its own: files under 100 MB and folders under 1 MB.
- **Tipos**: each file in one of ten kinds, by the folder it is in and only
  then by its extension (`src/disk/kinds.rs`): a video in `~/.cache` is cache,
  and everything in a game's folder is the game.
- **Qué creció**: against the scan closest to a day, a week or a month ago,
  with its real date. It names the ten folders (or big files) that explain the
  growth, not every one on the way: a folder gives its place to what is in it
  while one to three of them make 80 % of what it grew. A folder that was not
  there before is named itself.

### The scan

`s` runs `aegis --scan` (or `aegis-app --scan`), a process of its own with the
lowest priority, that tells how far it is every 250 ms. The percentage is
approximate: it compares what it has counted with the space in use, corrected
by how the two compared in the last scan. Hiding the window does not cancel
it. Quitting aegis does, and nothing is saved. Two cannot run at once.

It walks the filesystems of `/` and of the home, each btrfs subvolume once,
with four threads. It does not go into other partitions, the network, virtual
filesystems, subvolumes that are not mounted, or snapshots. A folder it may
not open is "sin acceso": without root, those of other users.

A file's size is the blocks it uses, and one with several names (hard links)
counts once, in the first of its folders. btrfs tells the size before
compression, so the total may be more than what is in use; the line under the
list has both and the difference. Snapshots and what could not be read push
the other way.

Measured on 2026-12-20, 1.86 million files and 481 GiB on an NVMe: 5.8 s the
first time and 1.5 s again, 64 MB of memory while it runs. The total was the
same, to the byte, as `du -x` of each subvolume.

### What is kept

Each scan is a file in `scans/`, next to the history, with mode 0600: it has
the names of your folders, and it never leaves the PC. The last one of each
day is kept for a week and the last one of each week for five, some 12 files
of about 0.5 MB. If they pass 50 MB the oldest go, never the last one. A
damaged one is ignored. If the disk is too full to write it, the scan is
shown anyway and the screen says it was not saved.

### On Windows

The same screen and scans (`src/disk/scan/windows.rs`), without administrator
rights. It walks the system's volume, which is `/`, and the home's when it is
another one, which hangs from it by its letter (`D:`). Each folder is listed
by `NtQueryDirectoryFile`, which tells each file's size on the disk and its id
without opening it:

- A compressed or sparse file counts what it takes, and a OneDrive file that
  is only in the cloud counts nothing: it is never opened, so never
  downloaded.
- A file with several names counts once, by its id. Windows' own folder has
  many (`WinSxS`).
- Junctions, symbolic links and a volume mounted on a folder are not
  followed.
- What may not be listed without administrator rights is "sin acceso":
  `System Volume Information`, `Recovery`, another user's folders. It and
  the file system's own records are why the total is less than what is in
  use.

The kinds know Windows' folders too: `Windows`, `Program Files`,
`ProgramData` and `AppData\Local\Programs` are programs and system; the
stores' and launchers' game folders are games; `Temp` and the GPUs' and
browsers' caches are caches.

The scan runs in Windows' background mode, which lowers its disk reads too,
but out of Windows 11's efficiency mode, which would only slow it down while
aegis is hidden or mini. Its file is in `%LOCALAPPDATA%\aegis\scans`, which only you (and the
system) may read.

Measured on 2026-12-25, 1.35 million files on an NVMe: 59 s the first time
and 18 s again, at most 133 MB of memory. It counted 400 GiB of the 459 in
use; 643 folders were "sin acceso".

Sizes say GB and MB and count in powers of 1024, as RAM is sold and as Windows
does; a disk's maker counts in powers of 1000, so its GB are more.

## Colours

The UI names roles (`src/theme`), never colours; `tests/no_color_literals.rs`
enforces it. aegis opens in **fixed** (its own neon palette); **dynamic** maps
the roles from DankMaterialShell's `~/.cache/dms/dms-colors.json`, keeping ok
green, warn orange and critical red, nudged toward the desktop's primary. The
cat is orange in both.

## When it animates

While it can be seen: focused, or, under niri, on a workspace that some monitor
shows (`src/visibility.rs` listens to niri's event stream). Elsewhere (tmux,
ssh, other compositors) only with focus. Out of sight nothing moves; a
hidden window keeps new data without drawing it, and draws once when it is
seen again. Where aegis cannot know (`Seen::Unknown`), it draws new data.

On Sensores the temperatures' ripple moves, seven to ten frames a second.
Sistema and Disco move only when something changes, for half a second at most
(the boxes' drawings rise when Sistema opens, a state's letters turn, the map goes into
a folder), and Disco while a scan runs. The mini mode never does.

## The window

`aegis-app` shows the same screens in a window of its own, on Linux (Wayland,
`src/wayland/`) and on Windows (`src/win/`). `aegis` still runs in a terminal.

- The icon by the clock has the watts, in the panel's colors. Click it to show
  or hide the window; its menu has the mini mode and "Salir", which ends it.
- Closing the window (or `q`) only hides it: it comes back as it was, on
  the screen it was showing. It is at least 60×21 cells.
- The first of the title bar's buttons is the mini mode: a small window,
  always on top. With the pointer on it, the wheel goes from one view to the
  next: Energy (the watts, their parts, today's cost and the last five
  minutes), System (how much of the CPU, GPU, RAM and VRAM is in use, and of
  one of them its last ten minutes and who uses the most; the right button
  changes which one; Linux), Sensors (load, clock, temperature and memory) and
  Disk (how full it is, since yesterday, and with what; Linux).
  It opens on the screen you were on, or on Energy from Home.
  Drag it anywhere; double-click to go back.
- Drag the title bar to move it, any side or corner to resize it. It remembers
  its size and place.
- The CPU paints it, only where it changes: aegis must not raise the power it
  measures.

`opacity = 80` in a file called `window`, next to the tariff, sets the
background (20 to 100); restart it to apply. The font is JetBrains Mono,
bundled (`assets/font/OFL.txt`).

### On Linux

`make install` starts it with the session (`aegis-app.service`). A key of the
compositor shows and hides it: `aegis-app --toggle`. The blur needs
`ext-background-effect` (niri 26.04 has it), and without it the background is
solid. The mini mode needs `wlr-layer-shell`.

Under niri, pressing the key when the window is on another workspace brings it
over, and its place is remembered per monitor. In `~/.config/niri/config.kdl`:

```
window-rule {
    match app-id="^aegis$"
    draw-border-with-background false
    open-floating true
    // Empty: aegis opens at its own size instead of being resized.
    default-column-width {}
    default-window-height {}
    // Blur what is right behind it; niri's default shows the wallpaper.
    background-effect { xray false; }
}
layer-rule {
    match namespace="^aegis-mini$"
    background-effect { xray false; }
}
binds {
    Mod+P repeat=false { spawn "/path/to/aegis-app" "--toggle"; }
}
```

Building needs `libxkbcommon` (`libxkbcommon-dev` on Debian and Ubuntu).

## Windows

What is left to do here, and how: `docs/windows-next.md`.

Same screens, same files, same fold; only the sampler changes. `power-meter.exe`
(`src/bin/power-meter.rs`) runs in the background without a window, and does
the work of `meter/power-meter`, its service and the fold's timer. It needs
neither administrator rights nor extra drivers (`src/sensors/`):

| | read through | tried on real hardware |
|---|---|---|
| CPU, AMD or Intel | RAPL package energy, from Windows' `Energy Meter` counter | Ryzen 7 5700X |
| AMD GPU | ADL, from its driver | RX 9060 XT |
| NVIDIA GPU | NVML, from its driver | RTX 4070 |
| Intel Arc GPU | Level Zero, from its driver | not yet |

- aegis asks Windows which GPUs there are and reads the discrete ones, added
  up. If one cannot be read, the GPU and the total read `—`.
- An integrated GPU is already inside the CPU's figure, so without a discrete
  one the GPU reads 0 W.
- A CPU whose energy Windows does not publish reads `—`: some old ones, ARM,
  and most virtual machines.
- On a laptop, reading a discrete GPU every 5 s may keep it from powering off,
  which costs battery.
- The profile is Windows' power mode, or the power plan when the mode is
  neutral.

#### CPU temperature: needs AMD Software

Everything else needs only Windows and the GPU's own driver. The CPU's
temperature also needs **AMD Software (Adrenalin)**, installed and with its
CPU metrics on:

| | CPU temperature |
|---|---|
| Ryzen, with AMD Software | yes |
| Ryzen, without AMD Software | `—` |
| Intel | `—` |

The sensor is reached only through a kernel driver, and aegis installs none.
AMD Software does: at logon its scheduled task `AMDRyzenMasterSDKTask` starts
`CPUMetricsServer.exe`, elevated, which reads the CPU through Ryzen Master's
driver and publishes the figures for its own window. aegis reads them there,
as any user (`src/sensors/ryzen.rs`). So:

- It reads `—` while that server is not running: in the first seconds after
  logon, or if it ends.
- Not tried yet: a PC whose GPU is not a Radeon (AMD Software installed for
  the CPU alone), and Windows' memory integrity (Core isolation) on.
  `CPUMetricsServer.exe` asks Windows whether it is on, which suggests Ryzen
  Master's driver may not load with it.
- What AMD Software publishes is not documented; it was read on a Ryzen 7
  5700X with AMD Software 26.20.31.05. aegis checks the figures beside the
  temperature, and reads `—` rather than a wrong number if a new version
  moves them.

`aegis --sensors` says, on its `CPU temperature` line, which of these it is.

`aegis --sensors` prints what it found and how it reads it. It also asks
Windows for what the other screens will read (loads, clocks, temperatures,
memory, counts of processes). If yours is not in the last column, or
something is missing, open an issue with that output.

### The window on Windows

`Ctrl+Alt+P` shows and hides it from anywhere. It is blurred on Windows 11 22H2
or later and solid before. The mini mode shows over borderless games, not over
exclusive full screen. To change the key, in `%APPDATA%\aegis\window`
(`hotkey = none` turns it off):

```
hotkey = ctrl+alt+p
```

### Install

Download the `.zip` from Releases, extract it, and in its folder run:

```
powershell -ExecutionPolicy Bypass -File install.ps1
```

From the repository, the same script builds it first: `windows\install.ps1`.
Run it again to update; `-Uninstall` removes it and keeps the history.

It copies the programs to `%LOCALAPPDATA%\Programs\aegis`, starts the sampler
and the icon by the clock now and at every logon (`HKCU\...\Run`), and adds aegis to the Start
menu. The tariff and `panel` go in `%APPDATA%\aegis`; the CSV and the history,
in `%LOCALAPPDATA%\aegis`.

Building needs Rust and a linker. Without Visual Studio:

```
winget install MartinStorsjo.LLVM-MinGW.UCRT
rustup default stable-x86_64-pc-windows-gnullvm
```

- It needs Windows 10 2004 or later.
- It samples only while you are logged on.
- If the PC also boots Linux, Windows may start hours ahead until it syncs. The
  sampler moves what it recorded meanwhile to its real time.
- In a terminal, aegis animates only with focus.
- `windows\package.ps1` makes the release `.zip`.
- `cargo test` runs here; `make` and the bash tests are for Linux.

## License

MIT (`LICENSE`).

## Credits

The screens are adapted from ascii-magic-art (MIT, © 2026 ASCII Magic):
smart-home-panel, calendar-month and star-history-climb in Energía;
chiptune-tracker, departures-hall-board and blue-green-deploy in Sistema;
cpu-cores, oscilloscope-morph, graphic-eq-peak-hold and core-memory-plane in
Sensores; polar-clock in Inicio; treemap-shuffle and floppy-drive-read in Disco. The
originals, license and attribution are in `vendor/ascii-magic/`.

## The pruner's 3-day case

`tests/prune.sh` covers the cutoff arithmetic; `tests/prune_days3.sh` covers the
state the design actually worries about: a 3-day outage, an unprivileged CSV,
a stale watermark. It moves `NOW` (`NOW_OVERRIDE`) instead of waiting three
days, asserts nothing older than `W` survives, that live rows and the header
stay, that the mode stays `0644` (without it the first prune makes the CSV
root-only and the fold stops), and that a second run is a no-op.

## Test 2's oracle

`tests/oracle.sh` checks aegis against an implementation it shares no code
with: on Madrid's two 2026 DST days (23 h and 25 h) the day total folded by
`aegis --ingest` must equal `power-meter report <date>` within 1 %. The
synthetic day is wrapped in 2 h of 1000 W on each side, so a day boundary off
by one hour fails by ~30 %. `tests/buckets.rs` t2 keeps the exact in-process
arithmetic.

## Self-cost

`make selfcost` (`tools/selfcost.sh`) answers "does opening aegis move the
reading?". RAPL already includes aegis's own draw; the only question is how
much it adds, and comparing CSV watts with aegis open vs closed cannot see it
under this desktop's background drift. So it measures the cause: aegis's own
CPU time in each view, drawing into a pty, 30 s per view, as % of one core.
Each screen is reached with its key first. Measured 2026-12-21:

| view | 100×30 | 281×64 | limit |
|---|---|---|---|
| Home, eye still | 0.08 | 0.12 | 1 |
| panel | 0.39 | 0.85 | 1 |
| panel, out of sight | 0.06 | 0.08 | 0.1 |
| calendar, day | 0.22 | 0.60 | 1 |
| calendar, month | 0.06 | 0.62 | 1 |
| chart | 0.09 | 0.16 | 1 |
| Sensors | 0.32 | 0.87 | 1 |
| System | 0.95 | 0.99 | 2 |
| System, the disk's box | 1.02 | 1.04 | 2 |
| Disk | 0.04 | 0.09 | 1 |

PASS (RSS 7–10 MB, 13 on Disk). A scan has no limit: it runs apart, with the
lowest priority. The time is the process's CPU clock, to the nanosecond:
`/proc`'s count is in 10 ms ticks, and one tick in 30 s is a third of the
out of sight limit. Home's, Sensors' and System's rows are of 2026-12-22, System's with 566 processes open:
its cost is reading them, and the version before its meters cost the same
that day. With fewer it was 0.56 %, and it was also measured with 16 compilers running at
once, which start and end all the time: 0.75–0.85 %.

The calendar's cost is the cat; at 100×30 the month view
has no room for it. `Pacer` (`src/app.rs`) measures each frame of the
panel's wave and of Home's eye and slows them to stay near 0.8 % of a core,
between 20 and 12 fps; `AEGIS_FPS` (1–60) fixes the rate instead. A
terminal sends no pointer moves, so a moving eye is not in the table: drawn
by the window, a frame takes 0.7 ms at 112×35 and 1.4 ms at 281×64, which
the pacer brings to 12 fps (0.8 and 1.7 % of a core), and only while it
moves. Choosing another quarter paints two of them again for a quarter of a
second, at 10 to 16 ms a frame; new data, every 2 s, about 4 to 6 ms.

The window in full screen, 2560×1440, on 2026-12-24 (11 s each, a nearly idle
desktop, 71–73 MB of memory): Home 0.43, Energy 1.99, System 0.50, Sensors
1.74 and Disk 0.11 % of a core. Energy and Sensors pass their limit there: they
never stop moving, and the pacer does not go below its slowest rate.

`bash tools/selfcost.sh --app hidden` (or `shown`, or `system`) measures the `aegis-app`
already running, for as long as `SECS`, without touching it; the mini window
counts as shown. Hidden, it spends 0.08–0.09 % of a core (limit 0.1), of
which 0.06 % is reading the hardware every 2 s, mostly waiting for the GPU
to answer. On System it reads the processes too: the full window spends
0.36 %, the mini one 0.54 % (limit 2). That is why the GPU is asked for half of its values only
while Sensors shows.

The script is for Linux. On Windows, by the process's CPU time with the
window hidden (2026-12-13, Ryzen 7 5700X, RX 9060 XT): 0.10 % of a core over
9.5 minutes, and 0.16 % over 5 with the PC busier; counting cycles, 0.11 %
both times. Without the hardware it was about 0.05 %. A reading of the GPU
is 0.7–1.7 ms there, hence its 4 s out of sight.

## Rules that bind every contributor

- Canonical rules R1–R7 live in the design doc; this README never restates
  them, only points to them.
- Module data loading is always off-thread. A disk scan runs in its own
  process, only when asked for, and its results are kept in `scans/`.
- Only `--ingest` writes the histories and only `--scan` writes `scans/`. The
  TUI reads.
- `live values are the last 5 s sample, not instantaneous`.
- Measured: CPU (RAPL) + GPU (amdgpu hwmon). Board/RAM/SSD/PSU losses
  (~15–40 W) are not software-measurable.
- Single-user, per-machine history. Raw CSV is machine-wide; derived data is
  in `$XDG_DATA_HOME/aegis/`.
- The fold writes three histories: `hourly.tsv` (energy), `profiles.tsv` (the
  same hours split by power profile) and `space.tsv` (free space of the system
  volume, a row every 10 min, ~2.5 MB a year). The Disk screen reads
  `space.tsv`; no screen reads `profiles.tsv` yet: it is recorded now because
  it cannot be rebuilt later.
- `hourly.tsv` keeps its six columns: an older aegis would take any other
  number for a corrupt history.
- v1 prunes nothing from derived data. Raw is pruned by `power-meter` per R4.
  Raw grows ~1.1 MB/day while the fold is stalled; ~2.2 MB steady otherwise.
- The pruner finds the fold's state in `~/.local/share/aegis/` of every user, and
  keeps what the one furthest behind has not folded. With another
  `XDG_DATA_HOME`, tell it where: `sudo systemctl edit power-meter`, then
  `[Service]` and `Environment=AEGIS_STATE=/your/path/aegis/ingest.state`.
- Privacy gate: `make privacy` (part of `make check`) fails if `/home/brayan`
  appears anywhere under `tests/`, `src/` or `meter/`. No real CSVs in git.

## Dev

```
make check          # privacy gate + fmt + clippy -D warnings + cargo test
                    #   + the two pruner scripts + the test-2 oracle
make install        # binary + user timer + linger
make install-meter  # deploy meter/ (sudo): the root sampler and its unit
make meter-status   # deployed sampler == repo?
make selfcost       # ~5 min, against the installed binary
bash tools/readme-media.sh  # the pictures above, again (needs ffmpeg)
```

## Install

Installed and live: `~/.local/bin/aegis`, user timer `aegis-ingest.timer`
(every 10 min, `Linger=yes`), `Mod+P` bind and `app-id="aegis"` window rule
in `~/.config/niri/config.kdl`.

aegis measures nothing itself: `power-meter` (root, `power-meter.service`,
running since boot) samples RAPL and amdgpu every 5 s into the CSV, and also
owns the R4 pruner. Its source of truth is `meter/` in this repo (script and
unit), so the tests run against the same file that is deployed. Edit it there,
then `make install-meter` (sudo); `make meter-status` reports drift. The old
`~/.local/bin/power-meter` copy is no longer read by anything. `make uninstall` removes the
binary and the timer but keeps `~/.local/share/aegis/` — deleting that
directory deletes all folded history.
