#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.blood/bin:$PATH"
if (($# == 0)); then
    base="$HOME/Documents/kicad-boards"
    quad="$base/Quad_Power_Profiler/boards/quad_power_profiler"
    ref="${KICAD_REF:-.ref/Backplane_KiCad}"
    set -- "$ref"/qa/data/cli/basic_test/custom_ds.kicad_wks "$quad"/*.{kicad_sch,kicad_pcb,kicad_pro,kicad_dru} "$quad"/*-lib-table \
        "$base"/usb-test-board/usb-test-board.kicad_pcb \
        "$base"/MVAVE_FM1/boards/fm1_main/fm1_main.kicad_pcb \
        "$HOME/Documents/KiCad/kicad-symbols/Device.kicad_symdir/R.kicad_sym" \
        "$HOME/Documents/KiCad/kicad-footprints/Resistor_SMD.pretty/R_0603_1608Metric.kicad_mod"
fi
mkdir -p .blood
blood build kicad_roundtrip.main -o .blood/roundtrip
.blood/roundtrip "$@"
