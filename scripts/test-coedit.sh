#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
export PATH="$HOME/.blood/bin:$PATH"
ORACLE_CLI="${KICAD_ORACLE_CLI:-/home/user/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli}"

if [ -f /home/user/Documents/Backplane/Backplane/scripts/lib-bptmp.sh ]; then
    # shellcheck disable=SC1091
    . /home/user/Documents/Backplane/Backplane/scripts/lib-bptmp.sh
else
    BP_TMP="${BP_TMP:-$HOME/.cache/bp-tmp}"
    mkdir -p "$BP_TMP"
fi

DB="$BP_TMP/blood-db-coedit-$$"
ISO="$BP_TMP/iso-coedit-$$"
BIN="$BP_TMP/kicad-coedit-test-$$"
OUT="$BP_TMP/coedit-out-$$"
trap 'rm -rf "$DB" "$ISO" "$BIN" "$OUT"' EXIT

mkdir -p "$DB" "$ISO/pkg" "$OUT"
cat > "$ISO/workspace.blood" <<'EOF'
Workspace { members: ["pkg/*"] }
EOF
cp -r "$ROOT/pkg/kicad_sexpr" "$ISO/pkg/"
cp -r "$ROOT/pkg/kicad_doc" "$ISO/pkg/"
cp -r "$ROOT/pkg/kicad_coedit_test" "$ISO/pkg/"

echo "==> Running kicad_doc unit tests (incl. multi-actor leases & undo)..."
(cd "$ISO" && blood --db "$DB" test kicad_doc --show-output)

echo "==> Building release kicad_coedit_test..."
(cd "$ISO" && blood --db "$DB" build kicad_coedit_test.main.main --release -o "$BIN")

BOARDS=(
    "/home/user/Documents/i2cjak/Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler.kicad_pcb"
    "/home/user/Documents/i2cjak/usb-test-board/usb-test-board.kicad_pcb"
    "/home/user/Documents/i2cjak/MVAVE_FM1/boards/fm1_main/fm1_main.kicad_pcb"
)

echo "==> Running 1-human + 3-agent simultaneous co-editing + KiCad 10 oracle round-trip checks..."
for pcb in "${BOARDS[@]}"; do
    [ -f "$pcb" ] || continue
    base="$(basename "$pcb" .kicad_pcb)"
    saved="$OUT/${base}-coedit.kicad_pcb"
    "$BIN" "$pcb" "$saved"
    # Verify saved board opens cleanly in real KiCad 10 CLI oracle with identical POS/drill counts
    mkdir -p "$OUT/${base}-orig" "$OUT/${base}-saved"
    "$ORACLE_CLI" pcb export pos -o "$OUT/${base}-orig/pos.csv" --format csv --units mm "$pcb" >/dev/null
    "$ORACLE_CLI" pcb export pos -o "$OUT/${base}-saved/pos.csv" --format csv --units mm "$saved" >/dev/null
    diff -u "$OUT/${base}-orig/pos.csv" "$OUT/${base}-saved/pos.csv"
    "$ORACLE_CLI" pcb export drill -o "$OUT/${base}-orig/" "$pcb" >/dev/null
    "$ORACLE_CLI" pcb export drill -o "$OUT/${base}-saved/" "$saved" >/dev/null
    diff -u \
        <(grep -Ev '^; (DRILL file |#@! TF\.CreationDate,)' "$OUT/${base}-orig/${base}.drl") \
        <(grep -Ev '^; (DRILL file |#@! TF\.CreationDate,)' "$OUT/${base}-saved/${base}-coedit.drl")
    echo "  ORACLE PASS ${base}: real KiCad 10.99.0-bp.17.4 POS + Excellon drill byte-identical after 4-actor co-edit & save!"
done

echo "==> ALL MULTI-ACTOR CO-EDITING CONCURRENCY & ROUND-TRIP CHECKS PASSED!"
