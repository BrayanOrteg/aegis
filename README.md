# aegis

Live power consumption and energy history TUI for this PC. Rust + ratatui.
Design: `docs/designs/aegis.md` (project root, rev. 3).

Status: v1 complete. All five phases' exit criteria are met on the real
machine: live panel, hourly/daily/monthly history, the fold timer, the pruner
and the `Mod+P` launch.

## Keys

`q` / `Esc` quit · `t` `w` `m` `a` history range (Today / Week / Month / All)
· `l` back to live · `←` `→` or click to select a bar · `r` re-read now ·
`c` toggle dynamic ↔ fixed theme · `p` toggle the price reading.

## Today's running total and money (COP)

The live panel ends with `today 0.4056 kWh ≈ $217` and `recorded 11 h`: the
fold's running total for the current local day and how many of its hours hold
data. It comes from `hourly.tsv`, so it is as fresh as the timer (10 min),
while the watts above it are the latest 5 s sample. Before the fold has
produced an hour of today it reads `—`, never `0.0000`.

Money is not a measurement — it is your contract, so it comes from a file and
is never guessed:

```
~/.config/aegis/tariff          (or $AEGIS_TARIFF)
  cop_per_kwh = 500
  label = Sample utility A, subsistencia (nov-2026)
  cop_per_kwh_above = 900
  label_above = Sample utility A, tarifa plena (nov-2026)
```

`make install` copies `config/tariff.example` (the numbers above) only when
there is no file yet — it never overwrites your contract.

No file, no price: the money sections simply do not exist.

`p` switches between the two readings of the same contract, and the screen
says which one it is showing: `@ $900/kWh marginal` by default (what this PC
adds once the home has passed its 173 kWh tranche — the honest reading for a
house with a fridge) or `@ $500/kWh media` (what the household pays on
average). The rate and its
label are printed next to the numbers so they stay auditable. Sample publishes
utility A at $500/kWh up to the household's 173 kWh/month subsistence and
$900/kWh above it (regulated, nov-2026); aegis measures only this PC and
cannot see the rest of the household, so the figure is optimistic once the
home crosses that step.

## Chart texture

Bars are graded by depth — `░` at the crest, `▓`, then `█` at the seabed — and
the crest itself is the only animated cell of a bar. The gradient is phaseless:
it costs the same cells as a flat fill and moves nothing, which is what lets it
exist at all in an app that measures the machine it runs on. Gaps are drawn in
`dim`, not `critical`: absence is not a fault, and the measured bars should be
the subject of the screen.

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
CPU time in each view, drawing into a pty. Measured 2026-12-05: **0.03 % of
one core** in live, today, week and all (RSS 5.5 MB, 0.1–8.5 KB/s to the
terminal) — PASS against a 1 % limit, i.e. hundredths of a watt.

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
- Privacy gate: `make privacy` (part of `make check`) fails if `/home/brayan`
  appears anywhere under `tests/` or `src/`. No real CSVs in git.

## Dev

```
make check          # privacy gate + fmt + clippy -D warnings + cargo test
                    #   + the two pruner scripts + the test-2 oracle
make install        # binary + user timer + linger (Phase 5 wires the niri stanza)
make install-meter  # deploy meter/ (sudo): the root sampler and its unit
make meter-status   # deployed sampler == repo?
make selfcost       # ~2 min, against the installed binary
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
