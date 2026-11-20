#!/usr/bin/env bash
# Prepare the UI fonts from an unpacked Inter release (https://github.com/rsms/inter, OFL-1.1).
#   tools/prepare-fonts.sh <path to unpacked Inter-4.1.zip>
# - freezes `tnum` so every digit has the same advance (tabular numbers by default;
#   LVGL's TTF renderer does not apply OpenType features)
# - subsets to Latin + the punctuation the UI uses, to keep flash small
set -euo pipefail
src="${1:?path to unpacked Inter release}"
out="$(cd "$(dirname "$0")/.." && pwd)/ui/assets/fonts"
venv="${XDG_CACHE_HOME:-$HOME/.cache}/pull-font-venv"
[ -x "$venv/bin/pyftsubset" ] || { python3 -m venv "$venv"; "$venv/bin/pip" -q install fonttools==4.60.1 opentype-feature-freezer==1.32.2; }
tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"' EXIT
unicodes="U+0020-007E,U+00A0-00FF,U+0100-017F,U+2013-2014,U+2018-201D,U+2026,U+00B7,U+2212,U+2009,U+202F"
for w in Regular Medium; do
  "$venv/bin/pyftfeatfreeze" -f tnum "$src/extras/ttf/Inter-$w.ttf" "$tmp/Inter-$w.ttf" >/dev/null
  "$venv/bin/pyftsubset" "$tmp/Inter-$w.ttf" --unicodes="$unicodes" \
      --layout-features='kern' --no-hinting --desubroutinize \
      --output-file="$out/Inter-$w-tnum.ttf"
done
cp "$src/LICENSE.txt" "$out/Inter-LICENSE.txt"
ls -l "$out"
