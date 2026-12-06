#!/usr/bin/env bash
# Self-cost check (design Verification Plan): does running aegis change the
# power it reports?
#
# RAPL measures the whole package, so aegis's own draw is already inside every
# number; the question is only whether opening it moves the reading. The plan
# compared CSV watts focused vs unfocused, but on this desktop background drift
# (12.5 W between chunks) is thousands of times larger than the effect, so that
# comparison cannot resolve it. This measures the cause directly: the CPU time
# aegis spends (utime+stime from /proc) while it draws into a pty that consumes
# every frame, in each view. Deterministic, ~3.5 min, no quiet box needed.
#
# Criterion: < 1 % of one core in every view. A fully busy core on this CPU is
# ~10-15 W, so 1 % bounds the effect near 0.15 W, an order below the plan's 2 W.
# Not counted: the terminal that renders the bytes (reported as bytes/s).
set -u
BIN=${BIN:-$HOME/.local/bin/aegis}
SECS=${SECS:-30}
LIMIT=${LIMIT:-1.0}
COLS=${COLS:-100}
ROWS=${ROWS:-30}
[ -x "$BIN" ] || { echo "ABORT: no aegis at $BIN"; exit 2; }

python3 - "$BIN" "$SECS" "$LIMIT" "$COLS" "$ROWS" <<'PY'
import os, pty, fcntl, termios, struct, select, sys, time
binp, secs, limit = sys.argv[1], float(sys.argv[2]), float(sys.argv[3])
cols, rows = int(sys.argv[4]), int(sys.argv[5])
tck = os.sysconf('SC_CLK_TCK')

def arm(key):
    pid, fd = pty.fork()
    if pid == 0:
        # Out of any niri window: "unfocused" must measure the hidden case
        # (a visible-but-unfocused panel animates and costs what "live" does).
        os.environ.pop('NIRI_SOCKET', None)
        os.execv(binp, ['aegis'])
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', rows, cols, 0, 0))
    def cpu():
        f = open(f'/proc/{pid}/stat').read().rsplit(')', 1)[1].split()
        return (int(f[11]) + int(f[12])) / tck
    def drain(until):
        n = 0
        while time.time() < until:
            r, _, _ = select.select([fd], [], [], 0.05)
            if r:
                try: n += len(os.read(fd, 65536))
                except OSError: break
        return n
    drain(time.time() + 2)            # startup and first frame are not steady state
    if key: os.write(fd, key)
    t0, c0 = time.time(), cpu()
    n = drain(t0 + secs)
    c1, t1 = cpu(), time.time()
    rss = next(l.split()[1] for l in open(f'/proc/{pid}/status') if l.startswith('VmRSS'))
    os.write(fd, b'q')
    # keep reading until it exits: a frame larger than the pty buffer would
    # otherwise block it mid-write, before it ever sees the `q`
    while os.waitpid(pid, os.WNOHANG) == (0, 0):
        drain(time.time() + 0.2)
    return 100 * (c1 - c0) / (t1 - t0), n / (t1 - t0), int(rss) / 1024

worst = 0.0
print(f"{cols}x{rows}")
print(f"{'view':<10}{'core %':>8}{'term B/s':>10}{'RSS MB':>8}")
# ESC [ O = the terminal reporting lost focus.
for name, key in (('live', b''), ('unfocused', b'\x1b[O'), ('cal-day', b't'), ('cal-month', b'm'), ('history', b'a')):
    pct, bps, rss = arm(key)
    worst = max(worst, pct)
    print(f"{name:<10}{pct:>8.2f}{bps:>10.0f}{rss:>8.1f}")
ok = worst < limit
print(f"worst={worst:.2f}% of one core, limit {limit}% -> {'PASS' if ok else 'FAIL'}")
sys.exit(0 if ok else 1)
PY
