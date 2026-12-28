#!/bin/bash
# Hardware-free check for a built bundle on a Mac.
set -euo pipefail
app="${1:-/Applications/Vigil.app}"
c="$app/Contents"
tmp="$(mktemp -d)"
trap 'rm -f "$tmp/input.png" "$tmp/cpu.txt" "$tmp/cpu.mp4" "$tmp/cpu.png"; rmdir "$tmp"' EXIT
codesign --verify --deep --strict "$app"
plutil -lint "$c/Info.plist"
ff="$c/Helpers/ffmpeg"
"$ff" -v error -f lavfi -i testsrc2=size=1280x720 -frames:v 1 "$tmp/input.png"
"$c/MacOS/Vigil" --bench "$tmp/input.png" 320 cpu "$tmp/cpu.txt" export
grep -Fq '320 | CPU | 100 frames |' "$tmp/cpu.txt"
"$ff" -v error -xerror -i "$tmp/cpu.png" -f null -
"$ff" -v error -xerror -i "$tmp/cpu.mp4" -f null -
cat "$tmp/cpu.txt"
echo "CPU inference, PNG export and MP4 decode passed."
