#!/usr/bin/env bash
# Compare real STEP substrate solids through a test-only OpenCascade reader.
# This checks topology and outer dimensions. Volume differences are reported
# separately because drilled holes and internal contours affect material mass.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.blood/bin:$PATH"
oracle=${KICAD_ORACLE_CLI:-$HOME/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli}
scratch=${BP_TMP:-$HOME/.cache/bp-tmp}
mkdir -p "$scratch"
export TMPDIR
TMPDIR=$(mktemp -d "$scratch/step-check.XXXXXXXX")
trap 'rm -rf "$TMPDIR"' EXIT
blood build kicad_cli.main.main -o "$TMPDIR/cli"
"${CXX:-c++}" -std=c++17 -isystem "${OCCT_INCLUDE:-/usr/include/opencascade}" \
    test/step/verify.cpp -o "$TMPDIR/verify" -lTKDESTEP -lTKXSBase \
    -lTKTopAlgo -lTKBRep -lTKG3d -lTKMath -lTKernel
if (($# == 0)); then
    base="$HOME/Documents/i2cjak"
    set -- "$base/Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler.kicad_pcb" \
        "$base/usb-test-board/usb-test-board.kicad_pcb" \
        "$base/MVAVE_FM1/boards/fm1_main/fm1_main.kicad_pcb"
fi
for board in "$@"; do
    echo "$board"
    output=$(mktemp -d "$TMPDIR/board.XXXXXXXX")
    "$TMPDIR/cli" pcb export step -o "$output/blood.step" "$board"
    "$oracle" pcb export step --board-only -o "$output/kicad.step" "$board" > "$output/log" || {
        cat "$output/log" >&2
        exit 1
    }
    "$TMPDIR/verify" "$output/blood.step" "$output/kicad.step"
done
