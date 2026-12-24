#!/usr/bin/env bash
# Makes the README's pictures again (docs/media), from a made-up PC: see
# tests/readme.rs. Needs ffmpeg with libwebp. The clips are filmed at the
# clock's pace, all at once: about 10 s, and another while to write them.
set -euo pipefail
cd "$(dirname "$0")/.."
out=docs/media
raw=$(mktemp -d)
trap 'rm -rf "$raw"' EXIT
mkdir -p "$out"

AEGIS_SHOTS=$raw cargo test --release --test readme -- --ignored

jobs=()
for clip in home energy price system sensors disk; do
  ffmpeg -v error -y -i "$raw/$clip.mkv" -c:v libwebp_anim -lossless 0 -q:v 82 \
    -compression_level 5 -loop 0 "$out/$clip.webp" &
  jobs+=($!)
done
# Each mini view, half a second into its own.
ffmpeg -v error -y -i "$raw/mini.mkv" -filter_complex "
  [0]select='eq(n,10)+eq(n,30)+eq(n,50)+eq(n,70)',format=rgba,
  pad=iw+32:ih+32:16:16:color=0x00000000,tile=2x2:color=0x00000000" \
  -frames:v 1 -update 1 "$out/mini.png" &
jobs+=($!)
for job in "${jobs[@]}"; do wait "$job"; done
ls -l "$out"
