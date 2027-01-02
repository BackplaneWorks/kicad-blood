#!/usr/bin/env bash
# Checks the IPC server: types, unit tests, byte parity with kicad-cli api-server, and live co-editing.
# usage: scripts/test-ipc.sh [BOARD.kicad_pcb ...]   boards are copied, never written
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
export PATH="$HOME/.blood/bin:$PATH"
cd "$ROOT"

BP_TMP="${BP_TMP:-$HOME/.cache/bp-tmp}"
mkdir -p "$BP_TMP"
WORK="$(mktemp -d "$BP_TMP/ipc-XXXXXX")"
trap 'rm -rf "$WORK"' EXIT
# The checks copy boards and start servers; /tmp may be a RAM disk.
export TMPDIR="$WORK"
export BLOOD_DB="${BLOOD_DB:-$WORK/db}"
BIN="$WORK/kicad-blood-ipc"

P="${KICAD_TEST_PROJECTS:-$HOME/Documents/kicad-boards}"
COEDIT="${COEDIT_BOARD:-$P/usb-test-board/usb-test-board.kicad_pcb}"
if [ $# -gt 0 ]; then BOARDS=("$@"); else
    BOARDS=("$P/usb-test-board/usb-test-board.kicad_pcb" "$P/MVAVE_FM1/boards/fm1_main/fm1_main.kicad_pcb"
        "$P/Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler.kicad_pcb")
fi

python3 -c "import shapely.geometry, shapely.ops" || { echo "Refill geometry checks require Python Shapely" >&2; exit 1; }
echo "==> Types and unit tests"
blood check pkg/kicad_ipc pkg/kicad_ipc_server
# Let Blood select the VM for deterministic fiber tests. The native engine
# refuses those tests because it executes fiber_spawn inline.
blood test kicad_ipc
echo "==> Release build"
blood build kicad_ipc_server.main.main --release -o "$BIN"
echo "==> The .proto lists the commands served"
diff <(grep -oP '^message \K\w+(?= )' pkg/kicad_ipc/backplane_v2.proto | grep -v 'Response$') \
     <(sed -n '/^pub const RPCS/,/^]/p' pkg/kicad_ipc/src/v2.blood | grep -oP '^    \("\K\w+')
echo "==> Same answers as kicad-cli api-server"
printf '%s\0' "${BOARDS[@]}" | xargs -0 -P4 -I{} python3 pkg/kicad_ipc/test/oracle_diff.py "$BIN" {}
echo "==> API discovery and descriptor closure"
python3 pkg/kicad_ipc/test/describe.py "$BIN" "$COEDIT"
python3 pkg/kicad_ipc/test/save_nets_live.py "$BIN"
python3 pkg/kicad_ipc/test/sch_sheets_test.py "$BIN"
python3 pkg/kicad_ipc/test/shutdown_test.py "$BIN"
python3 pkg/kicad_ipc/test/sch_place.py "$BIN"
python3 pkg/kicad_ipc/test/board_ops_live.py "$BIN" "$P/usb-test-board/usb-test-board.kicad_pcb"
python3 pkg/kicad_ipc/test/plan_live.py "$BIN" "$COEDIT"
python3 pkg/kicad_ipc/test/plan_file_test.py "$BIN" "${BOARDS[@]}"
python3 pkg/kicad_ipc/test/plan_audit_test.py "$BIN" "${BOARDS[@]}"
python3 pkg/kicad_ipc/test/plan_route_test.py "$BIN" "${BOARDS[@]}"
python3 pkg/kicad_ipc/test/sketch_route_test.py "$BIN" "${BOARDS[@]}"
echo "==> Bundles routed along a guide, against KiCad"
python3 pkg/kicad_ipc/test/sketch_guide_test.py "$BIN" "${BOARDS[@]}"
RECTIFIER="${KICAD_SIM_RECTIFIER:-$ROOT/.ref/Backplane_KiCad/demos/simulation/rectifier/rectifier.kicad_sch}"
if [[ -f "$RECTIFIER" ]] && command -v "${KICAD_NGSPICE:-ngspice}" >/dev/null; then
    python3 pkg/kicad_ipc/test/sim_live.py "$BIN" "$RECTIFIER"
else
    echo "Skipping live simulation (requires ngspice and KICAD_SIM_RECTIFIER)"
fi
python3 pkg/kicad_ipc/test/replicate_live.py "$BIN" "$P/Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler.kicad_pcb"
python3 pkg/kicad_ipc/test/import_netlist.py "$BIN" "$P/usb-test-board/usb-test-board.kicad_pcb"
python3 pkg/kicad_ipc/test/review.py "$BIN" "$COEDIT"
python3 pkg/kicad_ipc/test/selection.py "$BIN" "${BOARDS[@]}"
python3 pkg/kicad_ipc/test/custom_rules.py "$BIN" "$COEDIT"
python3 pkg/kicad_ipc/test/unopened_board.py "$BIN" "$COEDIT"
python3 pkg/kicad_ipc/test/assembly.py "$BIN" "$COEDIT"
echo "==> The API descriptor, without KiCad's"
python3 pkg/kicad_ipc/test/api_descriptor_test.py "$BIN" "$COEDIT"
echo "==> Footprint preservation and FlipItems geometry"
python3 pkg/kicad_ipc/test/footprint_test.py "$BIN" "$COEDIT"
echo "==> Zones read, edited and saved as KiCad does"
python3 pkg/kicad_ipc/test/zone_test.py "$BIN" "${BOARDS[@]}"
echo "==> Compare refilled copper by zone and layer, including missing and extra pieces"
python3 pkg/kicad_ipc/test/refill_test.py "$BIN" "${BOARDS[@]}"
echo "==> KiCad DRC on saved IPC fills versus KiCad's own refill"
python3 pkg/kicad_ipc/test/refill_drc_live.py "$BIN" \
    "$P/usb-test-board/usb-test-board.kicad_pcb" \
    "$P/MVAVE_FM1/boards/fm1_main/fm1_main.kicad_pcb" \
    "$P/Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler.kicad_pcb"
echo "==> 3D models checked and set as KiCad does"
python3 pkg/kicad_ipc/test/pcb_sync_live.py "$BIN"
python3 pkg/kicad_ipc/test/flip.py "$BIN" "${BOARDS[@]}"
python3 pkg/kicad_ipc/test/hierarchy.py "$BIN" "${BOARDS[@]}"
python3 pkg/kicad_ipc/test/sch_netlist.py "$BIN" \
    "$P/usb-test-board/usb-test-board.kicad_pcb" \
    "$P/MVAVE_FM1/boards/fm1_main/fm1_main.kicad_pcb" \
    "$P/Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler.kicad_pcb"
if [[ -n "${KICAD_RUNTIME:-}" && -d "${KICAD_DEMOS:-}" ]]; then
    echo "==> Moved symbols and sheets, their texts, pins and mirrors as KiCad does"
    python3 pkg/kicad_ipc/test/sch_texts.py "$BIN"
    python3 pkg/kicad_ipc/test/sch_mirror.py "$BIN"
else
    echo "Skipping the comparison of moved symbols (requires KICAD_RUNTIME and KICAD_DEMOS)"
fi
echo "==> Memory of one long session"
python3 pkg/kicad_ipc/test/memory_test.py "$BIN" "$P/Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler.kicad_pcb"
echo "==> A person and agents on one board"
python3 pkg/kicad_ipc/test/coedit_test.py "$BIN" "$COEDIT"
echo "IPC checks passed"
