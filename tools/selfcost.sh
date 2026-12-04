#!/usr/bin/env bash
# Self-cost check (design Verification Plan): does drawing aegis change the power
# the producer measures?
#
# Deviation from the plan's "10 min focused vs 10 min unfocused", and why: this
# desktop drifts (video, background jobs), so two long windows compare two
# different computers. Instead the arms are interleaved — A/B/A/B, 5 min each —
# and each arm is the mean of its two chunks, which cancels slow drift. Same
# 20 minutes of wall clock, same comparison.
#
# Preflight refuses to run when the box is busy or when another aegis is open,
# because either one silently invalidates the result.
set -u
CSV=${CSV:-/var/lib/power-meter/power.csv}
OUT=${OUT:-/tmp/opencode/selfcost}
CHUNK=${CHUNK:-300}
mkdir -p "$OUT" || { echo "FAIL: cannot create $OUT"; exit 1; }

# Mean watts over [from,to) with the producer's own Δt rule (R1: 1..=15 s).
mean_w() {
  awk -F, -v a="$1" -v b="$2" '
    NR==1{next}
    {t=$1+0
     if (p && t>=a && t<b) {dt=t-p; if (dt>=1 && dt<=15) {s+=($2+$3)*dt; w+=dt}}
     p=t}
    END{ if (w>0) printf "%.4f", s/w; else printf "nan" }' "$CSV"
}

# --- preflight ---------------------------------------------------------------
load1=$(cut -d' ' -f1 /proc/loadavg)
if awk -v l="$load1" 'BEGIN{exit !(l > 2.0)}'; then
  echo "ABORT: load1=$load1 — the box is busy; this measurement needs it quiet"
  exit 2
fi
if pgrep -f 'bin/aegis' >/dev/null; then
  echo "ABORT: an aegis is already open; close it (phase B must have none)"
  exit 2
fi
[ -r "$CSV" ] || { echo "ABORT: cannot read $CSV"; exit 2; }

# --- one arm: aegis drawing in a pty that consumes every frame ---------------
run_focused() { # $1 = seconds
  python3 - "$OUT/esc-$RANDOM.txt" "$1" <<'EOF'
import os, pty, fcntl, termios, struct, select, sys, time
sink, secs = sys.argv[1], float(sys.argv[2])
pid, fd = pty.fork()
if pid == 0:
    os.execv(os.path.expanduser('~/.local/bin/aegis'), ['aegis'])
fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', 30, 100, 0, 0))
end, esc = time.time() + secs - 15, 0   # quit 15 s before the chunk ends
while time.time() < end:
    r, _, _ = select.select([fd], [], [], 0.05)
    if r:
        try:
            esc += os.read(fd, 65536).count(b'\x1b[')
        except OSError:
            break
try:
    os.write(fd, b'q')
except OSError:
    pass
try:
    os.waitpid(pid, 0)
except ChildProcessError:
    pass
open(sink, 'w').write(f'{esc}\n')
EOF
}

focused=(); idle=()
: >"$OUT/log.txt"
for i in 1 2; do
  load1=$(cut -d' ' -f1 /proc/loadavg)
  if awk -v l="$load1" 'BEGIN{exit !(l > 3.0)}'; then
    echo "ABORT mid-run: load1=$load1 rose above 3.0 during chunk A$i"
    exit 2
  fi
  a=$(date +%s)
  run_focused "$CHUNK"
  b=$(date +%s)
  focused+=("$(mean_w "$a" "$b")")
  echo "A$i ${a}..${b} mean_w=${focused[-1]}" >>"$OUT/log.txt"

  sleep 5
  c=$(date +%s)
  sleep "$CHUNK"
  d=$(date +%s)
  idle+=("$(mean_w "$c" "$d")")
  echo "B$i ${c}..${d} mean_w=${idle[-1]}" >>"$OUT/log.txt"
  sleep 5
done

fa=$(printf '%s\n' "${focused[@]}" | awk '{s+=$1; n++} END{printf "%.4f", s/n}')
ib=$(printf '%s\n' "${idle[@]}" | awk '{s+=$1; n++} END{printf "%.4f", s/n}')
{
  cat "$OUT/log.txt"
  echo "focused_mean=$fa idle_mean=$ib"
  awk -v a="$fa" -v b="$ib" 'BEGIN{
    d=a-b
    printf "delta_w=%.4f\nverdict=%s\n", d, (d<2.0 ? "PASS (<2 W)" : "FAIL (>=2 W)")
  }'
} | tee "$OUT/result.txt"
