# aegis

Live power consumption and energy history TUI for this PC. Rust + ratatui.
Design: `docs/designs/aegis.md` (project root, rev. 3).

Status: v1 complete. All five phases' exit criteria are met on the real
machine: live panel, hourly/daily/monthly history, the fold timer, the pruner
and the `Mod+P` launch.

## Keys

`q` / `Esc` quit · `t` `w` `m` `a` history range (Today / Week / Month / All)
· `l` back to live · `←` `→` select a bar · `r` re-read now · `c` toggle
dynamic ↔ fixed theme.

The mouse is click-only: clicking a bar in the history view selects it. No
hover, no scroll, no motion tracking (that last part is deliberate: motion
events would turn every pointer move into a redraw).

## Screen bands

The design promises "correct at 80×24", a 70×20 degrade band and a refusal
under 60×16 but never spelled out the steps; `live::band` is that ladder:
`≥90×28` full (adds the kWh bridge line) · `≥70×20` standard · `≥60×16`
compact (drops the profile chip) · anything smaller refuses with a message.
The refusal is checked once in `app`, so no screen can skip it.

## History

One bar = one bucket (`hourly.tsv`), scaled to the largest non-gap bar in
view. An hour with no data is a glitch column, never a zero bar, and a range
with no data at all says so instead of printing `0.0000 kWh`. R5's ladder
picks hourly/daily/monthly/yearly by count, and the summary line states the
span, the resolution, the total and the CPU coverage.

## Rules that bind every contributor

- Canonical rules R1–R7 live in the design doc; this README never restates
  them, only points to them.
- Module data loading is always off-thread. Disk scans are scoped to
  configured roots and cached — never triggered synchronously by a keypress.
- Only `--ingest` writes derived files. The TUI reads.
- `live values are the last 5 s sample, not instantaneous`.
- Measured: CPU (RAPL) + GPU (amdgpu hwmon). Board/RAM/SSD/PSU losses
  (~15–40 W) are not software-measurable.
- Single-user, per-machine history. Raw CSV is machine-wide; derived data is
  in `$XDG_DATA_HOME/aegis/`.
- v1 prunes nothing from derived data. Raw is pruned by `power-meter` per R4.
  Raw grows ~1.1 MB/day while the fold is stalled; ~2.2 MB steady otherwise.
- Privacy gate: `grep -r '/home/brayan' tests/fixtures/ && exit 1` before any
  push. No real CSVs in git.

## Dev

```
make check    # fmt + clippy -D warnings + cargo test + tests/prune.sh
make install  # binary + user timer + linger (Phase 5 wires the niri stanza)
```

## Install

Installed and live: `~/.local/bin/aegis`, user timer `aegis-ingest.timer`
(every 10 min, `Linger=yes`), `Mod+P` bind and `app-id="aegis"` window rule
in `~/.config/niri/config.kdl`.

The pruner lives in `power-meter`, which runs as root, so it needs sudo:

```
sudo install -m 755 ~/.local/bin/power-meter /usr/local/bin/power-meter
sudo systemctl restart power-meter
```

`~/.local/bin/power-meter` is the single source of truth for that script; keep
editing it there and re-run the two commands. `make uninstall` removes the
binary and the timer but keeps `~/.local/share/aegis/` — deleting that
directory deletes all folded history.
