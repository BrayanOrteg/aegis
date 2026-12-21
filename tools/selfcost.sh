#!/usr/bin/env bash
# Self-cost check (design Verification Plan): does running aegis change the
# power it reports?
#
# RAPL measures the whole package, so aegis's own draw is already inside every
# number; the question is only whether opening it moves the reading. The plan
# compared CSV watts focused vs unfocused, but on this desktop background drift
# (12.5 W between chunks) is thousands of times larger than the effect, so that
# comparison cannot resolve it. This measures the cause directly: the CPU time
# aegis spends (its CPU clock, in ns) while it draws into a pty that consumes
# every frame, in each view. Deterministic, ~3 min, no quiet box needed.
#
# Criterion, per view: < 0.1 % of one core when hidden or unfocused (it must
# idle), < 1 % on every visible screen, < 2 % on System. A fully busy core on this CPU is
# ~10-15 W, so 1 % bounds the effect near 0.15 W, an order below the plan's
# 2 W. LIMIT overrides every per-view limit. Not counted: the terminal that
# renders the bytes (reported as bytes/s).
#
# VIEWS="system sys-disk" measures only those.
#
# --app [hidden|shown|system]: measure an already running aegis-app, found via
# aegis-app.service, instead of starting one; it sends no keys or signals.
set -u
BIN=${BIN:-$HOME/.local/bin/aegis}
SECS=${SECS:-30}
LIMIT=${LIMIT:-}
export VIEWS=${VIEWS:-}
COLS=${COLS:-100}
ROWS=${ROWS:-30}

if [ "${1:-}" = --app ]; then
  label=${2:-shown}
  case $label in hidden|shown|system) ;; *) echo "ABORT: --app takes 'hidden', 'shown' or 'system', not '$label'"; exit 2 ;; esac
  pid=$(systemctl --user show -p MainPID --value aegis-app.service 2>/dev/null)
  case $pid in
    ''|0|*[!0-9]*) echo "ABORT: aegis-app.service is not running (MainPID='${pid:-empty}')"; exit 2 ;;
  esac
  python3 - "$pid" "$label" "$SECS" "$LIMIT" <<'PY'
import os, sys, time
pid, label, secs = int(sys.argv[1]), sys.argv[2], float(sys.argv[3])
override = float(sys.argv[4]) if sys.argv[4] else None
lim = override if override is not None else {'hidden': 0.1, 'shown': 1.0, 'system': 2.0}[label]
def clock(pid):
    """The process's CPU clock, to the ns. /proc's utime+stime count clock ticks
    (10 ms): one tick in 30 s is 0.03 %, a third of the hidden limit."""
    return (~pid << 3) | 2  # MAKE_PROCESS_CPUCLOCK(pid, CPUCLOCK_SCHED)


def cpu():
    return time.clock_gettime(clock(pid))

def rss():
    return int(next(l.split()[1] for l in open(f'/proc/{pid}/status') if l.startswith('VmRSS'))) / 1024

where = {'hidden': 'hidden', 'shown': 'on the screen you want measured', 'system': 'on System'}[label]
print(f"pid {pid}: keep the window {where} for the whole {secs:.0f}s run; no keys are sent.")
try:
    t0, c0 = time.time(), cpu()
    time.sleep(secs)
    c1, t1 = cpu(), time.time()
    r = rss()
except OSError:
    print(f"ABORT: process {pid} is gone")
    sys.exit(2)
pct = 100 * (c1 - c0) / (t1 - t0)
ok = pct < lim
print(f"{'state':<8}{'core %':>8}{'RSS MB':>8}{'limit':>7}  ok")
print(f"{label:<8}{pct:>8.2f}{r:>8.1f}{lim:>7.1f}  {'ok' if ok else 'FAIL'}")
sys.exit(0 if ok else 1)
PY
  exit $?
fi

[ -x "$BIN" ] || { echo "ABORT: no aegis at $BIN"; exit 2; }

python3 - "$BIN" "$SECS" "$LIMIT" "$COLS" "$ROWS" <<'PY'
import os, pty, fcntl, termios, struct, select, sys, time
binp, secs = sys.argv[1], float(sys.argv[2])
override = float(sys.argv[3]) if sys.argv[3] else None
cols, rows = int(sys.argv[4]), int(sys.argv[5])
def clock(pid):
    """The process's CPU clock, to the ns. /proc's utime+stime count clock ticks
    (10 ms): one tick in 30 s is 0.03 %, a third of the hidden limit."""
    return (~pid << 3) | 2  # MAKE_PROCESS_CPUCLOCK(pid, CPUCLOCK_SCHED)

# name, keys written before sampling, own limit in % of one core
views = (
    ('home', (), 1.0),                    # it starts on Home, no key needed
    ('live', (b'1',), 1.0),
    ('unfocused', (b'1', b'\x1b[O'), 0.1),  # ESC [ O = terminal reports lost focus
    ('cal-day', (b'1t',), 1.0),
    ('cal-month', (b'1m',), 1.0),
    ('chart', (b'1a',), 1.0),
    ('sensors', (b'3',), 1.0),
    ('system', (b'2',), 2.0),             # it reads every process
    ('sys-disk', (b'2\x1b[C\x1b[C\x1b[C\x1b[C',), 2.0),  # and its disk traffic
    ('disk', (b'4',), 1.0),               # the last scan; it starts none
)

def arm(keys):
    pid, fd = pty.fork()
    if pid == 0:
        # Out of any niri window: "unfocused" must measure the hidden case
        # (a visible-but-unfocused panel animates and costs what "live" does).
        os.environ.pop('NIRI_SOCKET', None)
        os.execv(binp, ['aegis'])
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', rows, cols, 0, 0))
    def cpu():
        return time.clock_gettime(clock(pid))
    def drain(until):
        n = 0
        while time.time() < until:
            r, _, _ = select.select([fd], [], [], 0.05)
            if r:
                try: n += len(os.read(fd, 65536))
                except OSError: break
        return n
    drain(time.time() + 2)            # startup and first frame are not steady state
    for k in keys:                    # switch view first, then sample it
        os.write(fd, k)
        drain(time.time() + 0.4)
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

only = os.environ['VIEWS'].split()
views = [v for v in views if not only or v[0] in only]
print(f"{cols}x{rows}")
print(f"{'view':<10}{'core %':>8}{'term B/s':>10}{'RSS MB':>8}{'limit':>7}  ok")
rows_out = []
for name, keys, own in views:
    lim = override if override is not None else own
    pct, bps, rss = arm(keys)
    ok = pct < lim
    rows_out.append((name, ok))
    print(f"{name:<10}{pct:>8.2f}{bps:>10.0f}{rss:>8.1f}{lim:>7.1f}  {'ok' if ok else 'FAIL'}")
bad = [n for n, ok in rows_out if not ok]
print('FAIL: over limit in ' + ', '.join(bad) if bad else 'PASS: every view within its limit')
sys.exit(1 if bad else 0)
PY
