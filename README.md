# aegis

Live power consumption and energy history TUI for this PC. Rust + ratatui.
Design: `docs/designs/aegis.md` (project root, rev. 3).

Status: Phases 1–3 done (data spine + fold + pruner, theme, live TUI shell).
Phase 4: history + animations. Phase 5: system install.

## Keys (v1 so far)

`q` / `Esc` quit · `r` re-read the CSV now · `c` toggle dynamic ↔ fixed theme.

## Screen bands

The design promises "correct at 80×24", a 70×20 degrade band and a refusal
under 60×16 but never spelled out the steps; `live::band` is that ladder:
`≥90×28` full (adds the kWh bridge line) · `≥70×20` standard · `≥60×16`
compact (drops the profile chip) · anything smaller refuses with a message.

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
