#!/usr/bin/env bash
# Integration test for the R4 pruner (file #17). Sources prune() from the
# real power-meter script — no daemon, no root, no network.
set -u
pm=${1:-$(dirname "$0")/../meter/power-meter}
bash -n "$pm" || { echo "FAIL: power-meter no parsea"; exit 1; }
# shellcheck disable=SC1090
source "$pm"

d=$(mktemp -d); trap 'rm -rf "$d"' EXIT
export CSV=$d/power.csv AEGIS_STATE=$d/state
NOW=1800000000; export NOW_OVERRIDE=$NOW

mk() {
  printf 'epoch,cpu_w,gpu_w,profile\n' >"$CSV"
  for t in $((NOW-259200)) $((NOW-216000)) $((NOW-190080)) $((NOW-172700)) $((NOW-60)) $NOW; do
    echo "$t,50,20,balanced" >>"$CSV"
  done
}
rows() { grep -c '^[0-9]' "$CSV"; }

# case 1: sin watermark -> corte estricto now-2d (descarta NOW-3d, -2.5d, -2.2d)
rm -f "$AEGIS_STATE"; mk; prune
[[ $(rows) == 3 ]] || { echo "FAIL case1: esperaba 3 filas, hay $(rows)"; exit 1; }

# case 2: watermark atorado en NOW-2.5d -> corte min(now-2d, W)=W: conserva la
# fila sin plegar de NOW-2.2d que el caso 1 habria borrado
echo $((NOW-216000)) >"$AEGIS_STATE"; mk; prune
[[ $(rows) == 5 ]] || { echo "FAIL case2: esperaba 5 filas, hay $(rows)"; exit 1; }

# case 3: modo preservado (CSV sigue legible por usuario tras el rewrite)
[[ -r $CSV ]] || { echo "FAIL case3: CSV no legible"; exit 1; }
perm=$(stat -c %a "$CSV"); [[ ${perm: -1} == 4 || ${perm: -1} == 6 ]] || { echo "FAIL case3: modo $perm"; exit 1; }

# case 4: watermark sano (reciente) -> min elige now-2d igual que caso 1
echo $((NOW-600)) >"$AEGIS_STATE"; mk; prune
[[ $(rows) == 3 ]] || { echo "FAIL case4: esperaba 3 filas, hay $(rows)"; exit 1; }

# case 5: no AEGIS_STATE, as the service runs -> every home is searched, and the
# fold that is furthest behind decides; a home without aegis, a broken state and
# a pipe change nothing (and the pipe does not block)
unset AEGIS_STATE
homes() { printf '%s\n' "$d/none" "$d/ana" "$d/late one" "$d/broken" "$d/pipe"; }
for h in ana "late one" broken pipe; do mkdir -p "$d/$h/.local/share/aegis"; done
echo $((NOW-600)) >"$d/ana/.local/share/aegis/ingest.state"
echo "not a number" >"$d/broken/.local/share/aegis/ingest.state"
mkfifo "$d/pipe/.local/share/aegis/ingest.state"
mk; prune
[[ $(rows) == 3 ]] || { echo "FAIL case5: expected 3 rows, got $(rows)"; exit 1; }
echo $((NOW-216000)) >"$d/late one/.local/share/aegis/ingest.state"
mk; prune
[[ $(rows) == 5 ]] || { echo "FAIL case5: expected 5 rows, got $(rows)"; exit 1; }

echo "PRUNE-OK"
