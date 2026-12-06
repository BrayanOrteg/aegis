#!/usr/bin/env bash
# Test 2's external oracle (design file #13, item 2): on the two DST days of
# 2026 in Madrid (23 h and 25 h), the day total aegis folds must equal
# `power-meter report <date>` within 1 %. Day totals only: the oracle puts an
# interval in the later sample's hour, so per-hour values differ by design.
# Synthetic CSV in a temp dir; the real CSV and history are never touched.
set -u
here=$(cd "$(dirname "$0")" && pwd)
pm=${1:-$here/../meter/power-meter}
aegis=${AEGIS_BIN:-$here/../target/debug/aegis}
[ -x "$aegis" ] || { echo "FAIL: build aegis first ($aegis)"; exit 1; }
export TZ=Europe/Madrid
d=$(mktemp -d); trap 'rm -rf "$d"' EXIT

fail=0
for day in 2026-03-29 2026-10-25; do
  ini=$(date -d "$day 00:00" +%s); fin=$(date -d "$day +1 day" +%s)
  hours=$(( (fin - ini) / 3600 ))
  csv=$d/$day.csv
  # 5 s cadence over the day plus 2 h on each side at 1000 W: a day boundary
  # off by even one hour pulls in or drops a 1 kWh hour, far past 1 %.
  awk -v i=$ini -v f=$fin 'BEGIN{
    print "epoch,cpu_w,gpu_w,profile"
    for (t = i - 7200; t <= f + 7200; t += 5)
      if (t < i || t >= f) printf "%d,1000.0,0.0,performance\n", t
      else printf "%d,%.1f,%.1f,balanced\n", t, 40 + (t - i) / 600, 15 + (t % 7) }' >"$csv"

  want=$(CSV=$csv bash "$pm" report "$day" | awk '/^TOTAL/{print $3}')
  rm -rf "$d/data"
  CSV=$csv AEGIS_DATA=$d/data "$aegis" --ingest >/dev/null 2>&1 || { echo "FAIL: ingest $day"; fail=1; continue; }
  # hourly.tsv: hour_utc, cpu_uj, gpu_uj, ... Madrid days start on UTC hours.
  got=$(awk -v a=$ini -v b=$fin '$1>=a && $1<b {e+=$2+$3} END{printf "%.3f", e/3.6e12}' "$d/data/hourly.tsv")
  ok=$(awk -v g="$got" -v w="$want" 'BEGIN{r=(g-w)/w; if(r<0)r=-r; print (r<0.01)?"ok":"FAIL"}')
  echo "$day (${hours} h): aegis $got kWh, power-meter $want kWh -> $ok"
  [ "$ok" = ok ] || fail=1
  [ "$hours" = 23 ] || [ "$hours" = 25 ] || { echo "FAIL: $day is not a DST day"; fail=1; }
done
[ $fail = 0 ] && echo ORACLE-OK || exit 1
