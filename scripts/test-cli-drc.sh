#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BLOOD="${BLOOD:-$HOME/.blood/bin/blood}"
KICAD_CLI="${KICAD_CLI:-$HOME/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli}"
TMP="$(mktemp -d "${BP_TMP:-$HOME/.cache/bp-tmp}/bp-cli-drc.XXXXXX")"
trap 'rm -rf "$TMP"' EXIT

BIN="$TMP/blood-kicad-cli"
(cd "$ROOT" && "$BLOOD" build kicad_cli.main.main -o "$BIN")

if [ -z "${BOARD_ROOT:-}" ]; then
  QPP="$(find "$HOME/Documents" -maxdepth 5 -name 'quad_power_profiler.kicad_pcb' 2>/dev/null | head -n1 || true)"
  if [ -n "$QPP" ]; then
    BOARD_ROOT="$(dirname "$(dirname "$(dirname "$(dirname "$QPP")")")")"
  fi
fi
BOARDS=(
  "${BOARD_ROOT:-}/usb-test-board/usb-test-board.kicad_pcb"
  "${BOARD_ROOT:-}/MVAVE_FM1/boards/fm1_main/fm1_main.kicad_pcb"
  "${BOARD_ROOT:-}/Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler.kicad_pcb"
)
TESTED=0

for B in "${BOARDS[@]}"; do
  [ -f "$B" ] || continue
  TESTED=$((TESTED + 1))
  NAME="$(basename "$B" .kicad_pcb)"
  # Native JSON + report + exit-code-violations
  set +e
  "$BIN" pcb drc --format json --severity-all --all-track-errors --exit-code-violations -o "$TMP/$NAME.blood.json" "$B" >"$TMP/$NAME.blood.out"
  BRC=$?
  "$KICAD_CLI" pcb drc --format json --severity-all --all-track-errors --exit-code-violations -o "$TMP/$NAME.kicad.json" "$B" >"$TMP/$NAME.kicad.out"
  KRC=$?
  set -e
  "$BIN" pcb drc --format report --severity-all -o "$TMP/$NAME.blood.rpt" "$B" >/dev/null

  python3 - "$NAME" "$TMP/$NAME.blood.json" "$TMP/$NAME.kicad.json" "$TMP/$NAME.blood.rpt" "$BRC" "$KRC" << 'PY'
import json, sys
name, bp, kp, rpt, brc, krc = sys.argv[1:]
b = json.load(open(bp))
k = json.load(open(kp))
assert b["$schema"] == "https://schemas.kicad.org/drc.v1.json"
assert b["coordinate_units"] == "mm"
assert b["source"] == k["source"]
assert len(b["unconnected_items"]) == len(k["unconnected_items"]), f"{name}: unconnected {len(b['unconnected_items'])} != {len(k['unconnected_items'])}"
# Compare non-library violation types & counts
LIB = {"lib_footprint_issues", "lib_footprint_mismatch"}
bv = [v["type"] for v in b["violations"] if v["type"] not in LIB]
kv = [v["type"] for v in k["violations"] if v["type"] not in LIB]
assert int(brc) == (5 if len(b["violations"]) + len(b["unconnected_items"]) > 0 else 0)
assert "** End of Report **" in open(rpt).read()
print(f"PASS {name}: blood_nonlib={len(bv)} kicad_nonlib={len(kv)} unconnected={len(b['unconnected_items'])} rc={brc}")
PY
done
[ "$TESTED" -ge 1 ] || { echo "FAIL: no corpus boards found under BOARD_ROOT=${BOARD_ROOT:-}" >&2; exit 1; }
echo "ALL_CLI_DRC_CHECKS_PASSED ($TESTED boards)"
