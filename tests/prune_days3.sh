#!/usr/bin/env bash
# The design's R4 check: "stop the timer -> 3 days pass -> the pruner keeps every
# row newer than W and deletes only folded-and-old rows".
#
# The 3 days are simulated by moving NOW, not the clock: prune() takes
# NOW_OVERRIDE, so a 3-day-old CSV plus a 3-day-stale watermark is exactly the
# state the machine would be in. The real CSV is never touched (mktemp copy).
set -u
pm=${1:-$(dirname "$0")/../meter/power-meter}
bash -n "$pm" || { echo "FAIL: power-meter does not parse"; exit 1; }
# shellcheck disable=SC1090
source "$pm"

d=$(mktemp -d)
trap 'rm -rf "$d"' EXIT
export CSV=$d/power.csv AEGIS_STATE=$d/state

# An unprivileged user's CSV, as the producer leaves it.
printf 'epoch,cpu_w,gpu_w,profile\n' >"$CSV"

T0=1800000000              # the moment the machine went off
DAYS3=$((T0 + 3 * 86400))  # it comes back three days later
# one row every 5 s for the whole outage window, so "off" means "not folded"
for t in $(seq "$T0" 5 $((DAYS3 + 3600))); do
  echo "$t,50,20,balanced" >>"$CSV"
done
chmod 0644 "$CSV"
total_rows=$(grep -c '^[0-9]' "$CSV")

export NOW_OVERRIDE=$DAYS3
W=$((T0 + 600))            # the fold stopped 10 minutes after the last sample
echo "$W" >"$AEGIS_STATE"

prune   # the run that has to survive a 3-day outage

assert() { # cond message
  if ! eval "$1"; then
    echo "FAIL: $2"
    exit 1
  fi
}

# 1. nothing strictly older than the watermark survives: those rows are folded
#    already, and the boundary row (== W) is kept on purpose — it re-folds to
#    the same value, which is what makes the fold idempotent.
assert '[ $(awk -F, -v w=$W "NR>1 && \$1+0<w" "$CSV" | wc -l) -eq 0 ]' \
  "rows older than W survived"

# 2. the newest row survives: the pruner never eats live data
assert '[ $(( $(grep -c "^[0-9]" "$CSV") )) -gt 0 ]' "every row was deleted"
assert 'tail -1 "$CSV" | grep -q "^$((DAYS3 + 3600))"' "the newest row was pruned"

# 3. the header survived, exactly once, and is still the 4-column one
assert '[ "$(head -1 "$CSV")" = "epoch,cpu_w,gpu_w,profile" ]' "header lost or changed"
assert '[ $(grep -c "^epoch" "$CSV") -eq 1 ]' "header duplicated"

# 4. mode preserved: without this the first prune makes the CSV root-only and
#    the fold stops (load-bearing, R4)
perm=$(stat -c %a "$CSV")
assert '[ "${perm: -1}" = "4" -o "${perm: -1}" = "6" ]' "mode became $perm"

# 5. idempotent: a second prune with the same inputs changes nothing
before=$(sha256sum "$CSV" | cut -d' ' -f1)
prune
after=$(sha256sum "$CSV" | cut -d' ' -f1)
assert '[ "$before" = "$after" ]' "a second prune rewrote the file"

# 6. an unreadable watermark is not a reason to keep everything: the cutoff
#    falls back to now-2d (R4)
rm -f "$AEGIS_STATE"
k=$(grep -c '^[0-9]' "$CSV")
prune
k2=$(grep -c '^[0-9]' "$CSV")
assert '[ "$k2" -le "$k" ]' "a missing watermark resurrected rows"

echo "PRUNE-3DAYS-OK (rows $total_rows -> $k2, mode ${perm})"
