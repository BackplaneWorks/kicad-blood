#!/usr/bin/env bash
# Compare real KiCad exports before and after Blood serialization. Preserve
# sibling names for hierarchical sheets and project resolution. All serializer
# output is temporary binary data; the source project is read-only.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.blood/bin:$PATH"
cli="${KICAD_CLI:-$HOME/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli}"
base="$HOME/Documents/kicad-boards"
scratch="${BP_TMP:-$HOME/.cache/bp-tmp}"
mkdir -p "$scratch" .blood
tmp=$(mktemp -d "$scratch/format-oracle.XXXXXXXX")
cleanup_dir=$tmp
trap 'rm -rf "$cleanup_dir"' EXIT
export KICAD_CONFIG_HOME="$tmp/config"
"$cli" version
blood build kicad_roundtrip.main -o .blood/roundtrip

stage() {
    local src="$1" name="${1##*/}"
    .blood/roundtrip --emit "$src" >"$tmp/$name.bin"
    cmp "$src" "$tmp/$name.bin"
    ln -s "$src" "$tmp/original/$name"
    ln -s "$tmp/$name.bin" "$tmp/replayed/$name"
}

for stem in "$base/Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler" \
            "$base/MVAVE_FM1/boards/fm1_main/fm1_main" \
            "$base/usb-test-board/usb-test-board"; do
    name=${stem##*/}
    tmp_root=$tmp
    tmp="$tmp_root/$name"
    mkdir -p "$tmp/original" "$tmp/replayed"
    stage "$stem.kicad_pcb"
    for f in "$stem".{kicad_pro,kicad_dru} "${stem%/*}"/{fp,sym}-lib-table; do
        if [[ -f "$f" ]]; then stage "$f"; fi
    done
    if [[ -f "$stem.kicad_sch" ]]; then
        for f in "${stem%/*}"/*.kicad_sch; do stage "$f"; done
    fi
    for dir in original replayed; do
        "$cli" pcb export pos --format csv --units mm -o "$tmp/$dir.csv" "$tmp/$dir/$name.kicad_pcb"
        test -s "$tmp/$dir.csv"
        if [[ -f "$stem.kicad_sch" ]]; then
            "$cli" sch export bom -o "$tmp/$dir.bom" "$tmp/$dir/$name.kicad_sch"
            test -s "$tmp/$dir.bom"
        fi
    done
    cmp "$tmp/original.csv" "$tmp/replayed.csv"
    if [[ -f "$stem.kicad_sch" ]]; then cmp "$tmp/original.bom" "$tmp/replayed.bom"; fi
    echo "PASS $name"
    tmp=$tmp_root
done

tmp="$cleanup_dir/libraries"
mkdir -p "$tmp/original" "$tmp/replayed"
stage "$HOME/Documents/KiCad/kicad-symbols/Device.kicad_symdir/R.kicad_sym"
stage "$HOME/Documents/KiCad/kicad-footprints/Resistor_SMD.pretty/R_0603_1608Metric.kicad_mod"
stage "$(realpath "${KICAD_REF:-.ref/Backplane_KiCad}/qa/data/cli/basic_test/custom_ds.kicad_wks")"
for dir in original replayed; do
    root="$tmp/$dir"
    mkdir -p "$root/Device.kicad_symdir" "$root/Resistor_SMD.pretty" "$root/svg"
    mv "$root/R.kicad_sym" "$root/Device.kicad_symdir/"
    mv "$root/R_0603_1608Metric.kicad_mod" "$root/Resistor_SMD.pretty/"
    "$cli" sym export svg -o "$root/svg" "$root/Device.kicad_symdir"
    "$cli" fp export svg --layers F.Cu,F.Fab -o "$root/svg" "$root/Resistor_SMD.pretty"
    "$cli" pcb export svg --layers Edge.Cuts --mode-single --drawing-sheet "$root/custom_ds.kicad_wks" \
        -o "$root/svg/worksheet.svg" "$cleanup_dir/fm1_main/$dir/fm1_main.kicad_pcb"
    for file in "$root/svg"/*.svg; do
        test -s "$file"
        sed -i '/^<title>.* date .*<\/title>$/d' "$file"
    done
    test "$(find "$root/svg" -name '*.svg' | wc -l)" -ge 3
done
diff -ru "$tmp/original/svg" "$tmp/replayed/svg"
echo 'PASS symbol, footprint and worksheet SVGs'
