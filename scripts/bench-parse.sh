#!/usr/bin/env bash
# One fresh process per sample. Times cover UTF-8 reading and preorder
# indexing, excluding process startup, rendering and spatial indexing.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.blood/bin:$PATH"
mkdir -p .blood
blood build kicad_roundtrip.main -o .blood/roundtrip
if (($# == 0)); then
    base="$HOME/Documents/kicad-boards"
    set -- "$base"/Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler.kicad_pcb \
        "$base"/usb-test-board/usb-test-board.kicad_pcb \
        "$base"/MVAVE_FM1/boards/fm1_main/fm1_main.kicad_pcb
fi
for board in "$@"; do
    for ((i=0; i<${RUNS:-5}; ++i)); do
        .blood/roundtrip --bench "$board"
    done
done
