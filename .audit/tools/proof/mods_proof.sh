#!/usr/bin/env bash
# The mods' first-enable log lines of a scripted run, to compare two exes.
# Usage: [PORT_BIN=...] bash mods_proof.sh OUTDIR   ->   OUTDIR/mods.lines (timings masked)
source "$(dirname -- "$0")/../project.sh" || exit 1
OUT="$(cygpath -am -- "${1:?output folder}")" || exit 1; mkdir -p "$OUT"
CMDS="timing frame; date 2026-11-12 01:00:00; wait 900; mods list; mods on skate3; wait 400; skate state; mods on viltrumite; wait 700; hero state; mods off; wait 60; mods on nosuchmod; wait 30"
SE_SANDBOX=1 SE_SANDBOX_SPOT=7 bash "$REPO/.audit/tools/runport.sh" "$OUT/mods.png" 5 "$CMDS" > /dev/null
grep -E " mods: " "$OUT/mods.png.log" | sed -E 's/^[0-9TZ:.-]+ +//; s/[0-9]+ ms/N ms/g' > "$OUT/mods.lines"
wc -l < "$OUT/mods.lines"
