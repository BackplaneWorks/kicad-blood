#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.blood/bin:$PATH"
blood --version
blood test pkg/kicad_doc --engine native
blood check pkg/kicad_doc
blood lint pkg/kicad_doc
mkdir -p .blood
blood build kicad_doc_probe.main -o .blood/doc-probe
if (($# == 0)); then
    base="${KICAD_TEST_PROJECTS:-${BOARD_ROOT:-$HOME/Documents/kicad-boards}}"
    quad="$base/Quad_Power_Profiler/boards/quad_power_profiler"
    set -- "$quad"/*.{kicad_pcb,kicad_sch} \
        "$base/usb-test-board/usb-test-board.kicad_pcb" \
        "$base/MVAVE_FM1/boards/fm1_main/fm1_main.kicad_pcb"
fi
.blood/doc-probe "$@"
