#!/usr/bin/env bash
# Compare every byte, including net aliases, fixed columns and record order.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.blood/bin:$PATH"
unset BLOOD_KICAD_BRIDGE
oracle=${KICAD_ORACLE_CLI:-$HOME/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli}
scratch=${BP_TMP:-$HOME/.cache/bp-tmp}
mkdir -p "$scratch"
work=$(mktemp -d "$scratch/ipcd356.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
blood --db "$work/db" build kicad_cli.main.main --release -o "$work/cli"
if (($# == 0)); then
    root=${KICAD_TEST_PROJECTS:-$HOME/Documents/i2cjak}
    set -- "$root/Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler.kicad_pcb" \
        "$root/usb-test-board/usb-test-board.kicad_pcb" \
        "$root/MVAVE_FM1/boards/fm1_main/fm1_main.kicad_pcb"
fi
for board in "$@"; do
    rm -f "$work/oracle.d356" "$work/native.d356"
    "$oracle" pcb export ipcd356 -o "$work/oracle.d356" "$board"
    "$work/cli" pcb export ipcd356 -o "$work/native.d356" "$board"
    test -s "$work/native.d356"
    cmp "$work/oracle.d356" "$work/native.d356"
    printf '%s  %s records identical\n' "${board##*/}" "$(wc -l < "$work/native.d356")"
done
