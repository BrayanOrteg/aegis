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
| Sistema | dimmed, no reader yet |
| Disco | dimmed, no scan yet |
| mini views | Energía and Sensores work; the other two come with their screens |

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

Its own pull request. To write:

- **The processes.** `Reader::processes` in `src/hw/windows.rs` returns `None`.
  It must return a `Vec<Proc>` (`src/hw/proc.rs`), as `src/hw/proc/linux.rs`
  does. `report` in the same file already asks Windows for processes, times,
  memory and I/O, and says which answered. A value that cannot be read is
  `None`, never 0. GPU use by process: the `GPU Engine` and `GPU Process
  Memory` counters are the candidates; check them against Task Manager.
- **Apps from processes.** `src/hw/apps.rs` groups by Linux's ideas: terminal
  jobs, Steam's `reaper`, systemd units. Windows has none of them. What to
  group by (the program's file, the parent, the window's owner) is to be
  designed from what a real PC shows, and agreed with the author.
- **Closing.** `src/hw/close.rs` has the rules, pure, and Linux's signals. On
  Windows asking is `WM_CLOSE` to its windows, and forcing is
  `TerminateProcess`. Forcing is never automatic: it is a second order with its
  own question. aegis itself, the session and the system's processes can never
  be closed; the Linux list of those does not apply.
- **The right button in the mini view.** It should change which component leads
  (`System::next_lead`), but on Windows it opens the window's menu
  (`WM_NCRBUTTONUP` in `src/win/mod.rs`). Ask the author which one stays.

`tests/keys.rs` and `tests/home.rs` have tests for Linux only, because the tab
is off elsewhere: they should run on Windows too once it is on.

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
