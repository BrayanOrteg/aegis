# What is left on Windows

For whoever continues aegis on a Windows PC, a Claude agent included. Written on
Linux on 2026-12-24. Nothing here was looked at on Windows since the four
screens were redesigned: CI builds and tests it there, and no more than that.

Read first: this file, then `README.md` ("Windows", "The window", "Rules that
bind every contributor"), then the table at the top of `src/hw/windows.rs`,
with what a real PC answered.

## Where things are

| screen | on Windows |
|---|---|
| Inicio (Home) | drawn; needs a look |
| Energía | done; the new drawings need a look |
| Sensores | done; the new drawings need a look |
| Sistema | done; needs a look and its cost measured |
| Disco | dimmed, no scan yet |
| mini views | Energía, Sensores and Sistema work; Disco's comes with its screen |

The screens are shared: they draw from plain data and do not change. What is
missing is what fills that data on Windows. A tab is lit by `Tab::available`
in `src/screen.rs`.

## Step 1: try what there is

Build and install with `windows\install.ps1` (the README has the compiler), run
`cargo test`, then look, at 60×21, 112×35 and full screen, at 100 % scale and at
the monitor's own:

- Home: the ring around the eye, the pointer moving over it, the wheel, the
  Geass's flight the first time the window shows (about 3 s).
- Energía, Sensores: smooth lines, lamps, round corners, large figures. No box
  characters or empty squares where a drawing should be.
- Mini mode: the wheel goes from Energía to Sensores and back, drag, double
  click to return. It is painted on pixels (`src/ui/mini.rs`, `paint_sketch` in
  `src/window/surface.rs`). Text must not touch or leave the window.
- The price: `e` on Energía, another currency, a price, save. It writes
  `%APPDATA%\aegis\tariff`. A decimal comma and a point must both work, the
  numeric keypad's too.
- The key `Ctrl+Alt+P`, the icon by the clock, the blur, a change of scale
  between monitors, and sleep and wake.
- `aegis --sensors`: every value the screens show, or why it is missing.
  The GPU's power limit is `—` there; that is known. CPU temperature comes
  from AMD Software (`src/sensors/ryzen.rs`), `—` without it.

Fix what is broken in its own pull request before starting on a new screen.

## Step 2: Sistema

Written, in its own pull request: the processes (`src/hw/proc/windows.rs`),
apps by Windows' rules agreed with the author (`src/hw/apps/windows.rs`),
closing (`src/hw/close/windows.rs`), and the mini view's right button. The
README's "Sistema" says how.

Left:

- Its cost with Sistema in sight, over some minutes of the process' CPU
  time: the budget is 2 % of a core.
- A look at the screen, at the three sizes, and closing a real app, a
  windowless one (forced) and a service (refused).

## Step 3: Disco

Its own pull request. The kinds, the growth, the saved scans and the screen are
shared. To write:

- **The walk**: `src/disk/scan.rs` is for Linux (mounts, blocks in use, inodes).
  On Windows: the system's volume and the user's; do not follow junctions or
  symbolic links; count a file with several names once; use the size on disk,
  and do not download OneDrive's files that are only in the cloud.
- **The process**: `aegis --scan` in `src/disk/run.rs` and `src/main.rs`, and
  in `aegis-app`, with the lowest priority. No administrator rights: what it may
  not open is "sin acceso".
- **The kinds**: `src/disk/kinds.rs` knows Linux's folders. Add Windows' own
  (`Program Files`, `AppData`, the stores' game folders).
- A scan holds the names of the user's folders. It stays on the PC, in a folder
  only they can read: never in a test, a log, a commit or an issue.

`data::space` already records the free space on Windows.

## What binds every change

- **The design is approved.** Do not redraw a screen. If the code contradicts
  it, or a decision is missing that changes what the author sees, ask; small
  things are decided and written in the pull request.
- Code, comments, README and commits in English; what the screen says, in
  Spanish. Talk to the author in Spanish, briefly, and with honest opinions.
- One branch from `main` and one pull request for each step, a commit for each
  small one with its tests. The author merges, after trying it by hand.
- No made-up data on screen. What is missing reads `—`.
- No administrator rights, no extra drivers, no `sysinfo`: own readers.
- Colours come from the theme's roles (`c` changes them): a test forbids them
  elsewhere. No large boxes around things, no grids; space and shade divide.
- Sizes say GB and MB, in powers of 1024.
- Cost, of one core: under 1 % for a screen in sight, 2 % for Sistema, about
  0.1 % hidden (up to 0.16 % measured on Windows). `make selfcost` is for Linux:
  on Windows use the process's CPU time over some minutes.
- Nothing animates in the mini mode or hidden. Transitions last about half a
  second at most; only a scan in sight and Sensores' temperatures keep moving.
- `make check` does not run on Windows. There: `cargo fmt --check`,
  `cargo clippy -- -D warnings`, `cargo test`. CI runs Linux's on each pull
  request, so shared code must still pass there.
- Do not take snapshots again to make a test pass: read the difference first.
  They are shared by both systems.

The full design, in Spanish, is not in this repository; the author has it.
