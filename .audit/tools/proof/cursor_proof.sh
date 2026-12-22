#!/usr/bin/env bash
# The cursor's grab through a run that really grabs it (SE_HERO_GRAB=1): the walker, the Q menu, the hero, the seat.
# Usage: [PORT_BIN=...] bash cursor_proof.sh OUTDIR   ->   OUTDIR/cursor.lines
source "$(dirname -- "$0")/../project.sh" || exit 1
OUT="$(cygpath -am -- "${1:?output folder}")" || exit 1; mkdir -p "$OUT"
CMDS="timing frame; date 2026-11-12 01:00:00; wait 900; menu off; wait 120; sbx menu on; wait 60; sbx menu off; wait 60"
CMDS="$CMDS; mods on viltrumite; wait 600; mods off; wait 120; sw spawn; wait 900; sw board; wait 240; sw leave; wait 120; menu on; wait 60"
SE_SANDBOX=1 SE_MENU=1 SE_HERO_GRAB=1 SE_SANDBOX_SPOT=7 bash "$REPO/.audit/tools/runport.sh" "$OUT/cursor.png" 5 "$CMDS" > /dev/null
grep -E "main menu: cursor|sidewinder: (boarded|seated|left)|mods: .* (on|off)" "$OUT/cursor.png.log" | sed -E 's/^[0-9TZ:.-]+ +//' | cut -c1-120 > "$OUT/cursor.lines"
wc -l < "$OUT/cursor.lines"
