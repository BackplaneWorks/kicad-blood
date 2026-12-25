#!/usr/bin/env bash
# Compare real STEP substrate solids through a test-only OpenCascade reader.
# This checks topology and outer dimensions. The volume limit allows
# 10 parts per million for the chord approximation of arcs and slots.
# Also validates STL and GLB exports whenever blood-kicad-cli implements them.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.blood/bin:$PATH"
oracle=${KICAD_ORACLE_CLI:-$HOME/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli}
scratch=${BP_TMP:-$HOME/.cache/bp-tmp}
mkdir -p "$scratch"
export TMPDIR
TMPDIR=$(mktemp -d "$scratch/step-check.XXXXXXXX")
trap 'rm -rf "$TMPDIR"' EXIT
blood --db "$TMPDIR/db" build kicad_cli.main.main --release -o "$TMPDIR/cli"
"${CXX:-c++}" -std=c++17 -isystem "${OCCT_INCLUDE:-/usr/include/opencascade}" \
    test/step/verify.cpp -o "$TMPDIR/verify" -lTKDESTEP -lTKXSBase \
    -lTKTopAlgo -lTKBRep -lTKG3d -lTKMath -lTKernel
if (($# == 0)); then
    base="${KICAD_TEST_PROJECTS:-$HOME/Documents/kicad-boards}"
    set -- "$base/Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler.kicad_pcb" \
        "$base/usb-test-board/usb-test-board.kicad_pcb" \
        "$base/MVAVE_FM1/boards/fm1_main/fm1_main.kicad_pcb"
fi
for board in "$@"; do
    echo "$board"
    output=$(mktemp -d "$TMPDIR/board.XXXXXXXX")
    "$TMPDIR/cli" pcb export step --board-only -o "$output/blood.step" "$board"
    "$oracle" pcb export step --board-only -o "$output/kicad.step" "$board" > "$output/log" || {
        cat "$output/log" >&2
        exit 1
    }
    "$TMPDIR/verify" "$output/blood.step" "$output/kicad.step" | tee "$output/measured"
    awk -F= '
        /kicad.step volume_mm3=/ { reference = $2 + 0 }
        /^volume_delta_mm3=/ { delta = $2 + 0; found = 1 }
        END {
            if (!found || reference <= 0 || (delta < 0 ? -delta : delta) > reference * 0.00001) {
                print "STEP volume differs by more than 10 ppm or was unavailable" > "/dev/stderr"
                exit 1
            }
        }
    ' "$output/measured"

    # Validate native board-only GLB / STL substrate exports
    if "$TMPDIR/cli" pcb export glb --board-only -o "$output/blood.glb" "$board" >/dev/null 2>&1; then
        python3 - "$output/blood.glb" <<'PY'
import struct, sys
data = open(sys.argv[1], "rb").read()
assert len(data) >= 20, f"GLB too short: {len(data)}"
magic, ver, length = struct.unpack("<4sII", data[:12])
assert magic == b"glTF" and ver == 2 and length == len(data), f"invalid GLB header: {magic!r} v{ver} len={length} actual={len(data)}"
print(f"  GLB OK: {len(data)} bytes (glTF v2)")
PY
    fi

    if "$TMPDIR/cli" pcb export stl --board-only -o "$output/blood.stl" "$board" >/dev/null 2>&1; then
        python3 - "$output/blood.stl" <<'PY'
import struct, sys
data = open(sys.argv[1], "rb").read()
assert len(data) >= 84, f"STL too short: {len(data)}"
if data.startswith(b"solid ") and b"endsolid" in data:
    tris = data.count(b"endfacet")
    assert tris > 0, "ASCII STL has 0 facets"
    print(f"  STL OK (ASCII): {tris} facets, {len(data)} bytes")
else:
    tris = struct.unpack("<I", data[80:84])[0]
    expected = 84 + tris * 50
    assert tris > 0 and len(data) == expected, f"invalid binary STL: tris={tris}, len={len(data)}, expected={expected}"
    print(f"  STL OK (binary): {tris} triangles, {len(data)} bytes")
PY
    fi
done
