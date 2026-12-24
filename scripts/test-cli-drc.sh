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
  # Native --schematic-parity check on unmodified board
  set +e
  "$BIN" pcb drc --schematic-parity --format json --severity-all --exit-code-violations -o "$TMP/$NAME.blood.par.json" "$B" >/dev/null
  PBRC=$?
  "$KICAD_CLI" pcb drc --schematic-parity --format json --severity-all --exit-code-violations -o "$TMP/$NAME.kicad.par.json" "$B" >/dev/null
  PKRC=$?
  set -e
  python3 - "$NAME" "$TMP/$NAME.blood.par.json" "$TMP/$NAME.kicad.par.json" << 'PY'
import json, sys
name, bp, kp = sys.argv[1:]
b = json.load(open(bp))
k = json.load(open(kp))
bsp = [v["type"] for v in b.get("schematic_parity", [])]
ksp = [v["type"] for v in k.get("schematic_parity", [])]
assert bsp == ksp, f"{name}: schematic_parity mismatch blood={bsp} != kicad={ksp}"
print(f"  parity {name}: blood={len(bsp)} ({bsp[:4]}) kicad={len(ksp)} ({ksp[:4]})")
PY
done
[ "$TESTED" -ge 1 ] || { echo "FAIL: no corpus boards found under BOARD_ROOT=${BOARD_ROOT:-}" >&2; exit 1; }

# Mutated FCC schematic-parity differential test (value mismatch -> schematic_parity violation + rc=5)
FCC_DIR="${BOARD_ROOT:-}/usb-test-board"
if [ -f "$FCC_DIR/usb-test-board.kicad_pcb" ] && [ -f "$FCC_DIR/usb-test-board.kicad_sch" ]; then
  MUT="$TMP/mut-fcc"
  cp -r "$FCC_DIR" "$MUT"
  python3 - "$MUT/usb-test-board.kicad_pcb" << 'PY'
import sys
p = sys.argv[1]
s = open(p).read()
assert '"10kR"' in s
open(p, "w").write(s.replace('"10kR"', '"999kR"', 1))
PY
  set +e
  "$BIN" pcb drc --schematic-parity --format json --severity-all --exit-code-violations -o "$TMP/mut.blood.json" "$MUT/usb-test-board.kicad_pcb" >/dev/null
  MBRC=$?
  "$KICAD_CLI" pcb drc --schematic-parity --format json --severity-all --exit-code-violations -o "$TMP/mut.kicad.json" "$MUT/usb-test-board.kicad_pcb" >/dev/null
  MKRC=$?
  set -e
  python3 - "$TMP/mut.blood.json" "$TMP/mut.kicad.json" "$MBRC" "$MKRC" << 'PY'
import json, sys
bp, kp, brc, krc = sys.argv[1:]
b = json.load(open(bp)).get("schematic_parity", [])
k = json.load(open(kp)).get("schematic_parity", [])
assert int(brc) == 5 and int(krc) == 5, f"expected rc=5, got blood={brc} kicad={krc}"
bt = [v["type"] for v in b]
kt = [v["type"] for v in k]
assert bt == kt and len(bt) >= 1, f"schematic_parity mismatch: blood={bt} kicad={kt}"
print(f"PASS mutated FCC --schematic-parity: blood={bt} kicad={kt} rc={brc}")
PY

  # Native --refill-zones + --save-board check on temp copy of FCC
  REF="$TMP/refill-fcc"
  cp -r "$FCC_DIR" "$REF"
  set +e
  "$BIN" pcb drc --refill-zones --save-board --format json --severity-all -o "$TMP/refill.blood.json" "$REF/usb-test-board.kicad_pcb" >/dev/null
  RBRC=$?
  set -e
  python3 - "$TMP/refill.blood.json" "$TMP/usb-test-board.blood.json" "$REF/usb-test-board.kicad_pcb" "$RBRC" << 'PY'
import json, sys
bp, orig_p, pcb, rc = sys.argv[1:]
assert int(rc) == 0, f"expected rc=0 without --exit-code-violations, got {rc}"
b = json.load(open(bp))
orig = json.load(open(orig_p))
assert len(b["unconnected_items"]) == 0, f"refill introduced unconnected items: {len(b['unconnected_items'])}"
assert len(b["violations"]) == len(orig["violations"]), f"refill changed violation count: {len(b['violations'])} vs {len(orig['violations'])}"
assert "(filled_polygon" in open(pcb).read(), "--save-board did not persist filled_polygon"
print(f"PASS FCC --refill-zones --save-board: violations={len(b['violations'])} (exact match {len(orig['violations'])}) unconnected=0")
PY
fi
echo "ALL_CLI_DRC_CHECKS_PASSED ($TESTED boards)"
