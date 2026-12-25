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
    root=${KICAD_TEST_PROJECTS:-$HOME/Documents/kicad-boards}
    set -- "$root/Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler.kicad_pcb" \
        "$root/usb-test-board/usb-test-board.kicad_pcb" \
        "$root/MVAVE_FM1/boards/fm1_main/fm1_main.kicad_pcb"
    # Allegro imports can contain invalid pad dimensions and missing PTH drills.
    demos=${KICAD_DEMOS:-.ref/Backplane_KiCad/demos}
    vcu="$demos/../qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb"
    if [[ -f "$vcu" ]]; then set -- "$@" "$vcu"; fi
    # The 2016 file stores /Power/~INT on VRM901-A47 without braces.
    legacy="$demos/../qa/data/pcbnew/c4_motherboard.kicad_pcb"
    if [[ -f "$legacy" ]]; then set -- "$@" "$legacy"; fi
    # Negative fractional pad angles, stale NPTH numbers and asymmetric via lands.
    for name in issue24597/issue24597 issue24875/issue24875 issue6879 issue6039 issue24758/issue24758; do
        fixture="$demos/../qa/data/pcbnew/$name.kicad_pcb"
        if [[ -f "$fixture" ]]; then set -- "$@" "$fixture"; fi
    done
fi
for board in "$@"; do
    rm -f "$work/oracle.d356" "$work/native.d356"
    "$oracle" pcb export ipcd356 -o "$work/oracle.d356" "$board"
    "$work/cli" pcb export ipcd356 -o "$work/native.d356" "$board"
    test -s "$work/native.d356"
    cmp "$work/oracle.d356" "$work/native.d356"
    printf '%s  %s records identical\n' "${board##*/}" "$(wc -l < "$work/native.d356")"
done
