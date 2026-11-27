#!/usr/bin/env bash
# Fail if any function in the firmware ELF realigns the stack pointer without
# MOVSP (`and aX, a1, ...` then `add/sub a1, a1, aX` right after `entry`).
# The Xtensa LLVM backend does that for over-aligned locals at opt-level s/z;
# an interrupt spilling register windows at that moment corrupts the stack
# (esp-rs/rust#284). Run in pull-dev after a build:
#   tools/check-realign.sh [path/to/elf]
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ELF="${1:-$ROOT/firmware/target/xtensa-esp32s3-espidf/release/pull-firmware}"
OBJDUMP="$(ls -d "$HOME"/.espressif/tools/esp-clang/*/esp-clang/bin/llvm-objdump 2>/dev/null | tail -1)"
[ -x "$OBJDUMP" ] || { echo "no llvm-objdump from esp-clang under ~/.espressif/tools" >&2; exit 2; }
"$OBJDUMP" -d --mcpu=esp32s3 --no-show-raw-insn "$ELF" 2>/dev/null | python3 -c '
import re, sys
sym = re.compile(r"^[0-9a-f]+ <(.+)>:$")
fn, n, reg, hits = None, None, None, []
for line in sys.stdin:
    m = sym.match(line)
    if m:
        fn, n = m.group(1), None
        continue
    p = line.rstrip("\n").split("\t")
    if len(p) < 3:
        continue
    op, args = p[1], p[2]
    if op == "entry":
        n, reg = 0, None
        continue
    if n is None:
        continue
    n += 1
    if n > 8:
        n = None
        continue
    m = re.match(r"(a\d+), a1, a\d+$", args)
    if op == "and" and m:
        reg = m.group(1)
    elif op in ("add", "add.n", "sub") and reg and args == f"a1, a1, {reg}":
        hits.append(fn)
        n = None
for f in hits:
    print("realigns without MOVSP:", f)
print(f"{len(hits)} function(s) realign the stack without MOVSP")
sys.exit(1 if hits else 0)
'
