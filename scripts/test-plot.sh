#!/usr/bin/env bash
# Compares the natively plotted SVG and PDF files with kicad-cli's, shape by shape.
#   test-plot.sh [BLOOD_CLI]   builds the CLI when none is given
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
CASES=(pcb-svg pcb-svg-back pcb-svg-clear pcb-pdf pcb-pdf-clear pcb-pdf-pages pcb-pdf-menus pcb-svg-fit pcb-svg-fab sch-svg sch-svg-bare sch-pdf sch-pdf-bare sch-pdf-menus)
bin=${1:-}
if [ -z "$bin" ]; then
    tmp=$(mktemp -d "${BP_TMP:-${TMPDIR:-$HOME/.cache}}/plot.XXXXXXXX")
    trap 'rm -rf "$tmp"' EXIT
    bin=$tmp/cli
    (cd "$ROOT" && blood --db "$tmp/db" build kicad_cli.main.main --release -o "$bin")
fi
python3 "$ROOT/test/parity/plot_diff.py" "$bin" "${CASES[@]}"
# Every byte of a picture of nine layers, on KiCad's demos and boards of our own.
python3 "$ROOT/test/parity/svg_bytes.py" "$bin"
python3 "$ROOT/test/parity/board_pdfs.py" "$bin"
# Hatched shapes, cut by texts and shapes that lie on them, on silkscreen, copper and mask.
hatches=$ROOT/test/parity/hatches/hatches.kicad_pcb
python3 "$ROOT/test/parity/svg_bytes.py" "$bin" "$hatches"
python3 "$ROOT/test/parity/board_pdfs.py" "$bin" "$hatches"
python3 "$ROOT/test/parity/gerber_bytes.py" "$bin" "$hatches"
# The assembly drawings: sketched pads, crossed-out parts, fitted to the page and mirrored.
python3 "$ROOT/test/parity/plot_diff.py" "$bin" pcb-pdf-top pcb-pdf-bottom pcb-pdf-numbers
# KiCad's own boards: fully round boxes, an empty board, and parts to cross out that have no courtyard.
ref=$(dirname "$(git -C "$ROOT" rev-parse --path-format=absolute --git-common-dir)")/.ref/Backplane_KiCad
if [ -d "$ref" ]; then
    # A drill chart with its marks, and drill maps.
    for how in svg_bytes board_pdfs gerber_bytes; do
        python3 "$ROOT/test/parity/$how.py" "$bin" "$ref/qa/data/pcbnew/api_kitchen_sink.kicad_pcb"
    done
    python3 "$ROOT/test/parity/plot_diff.py" "$bin" pcb-svg pcb-pdf pcb-pdf-bottom "$ref/qa/data/pcbnew/issue24875_fullround/issue24875_fullround"
    python3 "$ROOT/test/parity/plot_diff.py" "$bin" pcb-pdf-top pcb-pdf-bottom "$ref/qa/data/eeschema/spice_netlists/cmos_not/cmos_not" "$ref/demos/openair-max/One-Air-Max"
    # Text in outline fonts, read from the fonts themselves, and the room it takes on a fitted page.
    python3 "$ROOT/test/parity/plot_diff.py" "$bin" pcb-svg-back pcb-pdf-top pcb-pdf-bottom pcb-svg-fit "$ref/demos/jetson-agx-thor-baseboard/jetson-agx-thor-baseboard" &
    fonts=$!
    python3 "$ROOT/test/parity/plot_diff.py" "$bin" pcb-pdf-pages pcb-pdf-top pcb-pdf-clear "$ref/demos/tiny_tapeout/tinytapeout-demo"
    wait $fonts
    # Gerbers with such text, two boards whose fonts are not installed everywhere, and arcs too short to be one.
    python3 "$ROOT/test/parity/gerber_bytes.py" "$bin" "$ref/demos/tiny_tapeout/tinytapeout-demo.kicad_pcb" \
        "$ref/qa/data/pcbnew/issue14549.kicad_pcb" "$ref/qa/data/pcbnew/issue22475/issue22475.kicad_pcb"
    # Schematics: net class flags, global labels, bus patterns, several root sheets, and old files
    # with hidden power pins, half-turn arcs and overlapping symbols. Then text boxes, wire hops,
    # rule areas and net chains that set classes, label texts that differ from page to page,
    # pictures, free lines that were dashed by default, and a project file KiCad does not read.
    sch=()
    for f in pcbnew/issue23389 pcbnew/issue24286 pcbnew/issue24597 eeschema/issue23719 eeschema/issue18119 eeschema/issue23403 eeschema/issue9673 \
        eeschema/netlists/issue16915 eeschema/netlists/legacy_power eeschema/spice_netlists/sources \
        cli/basic_test pcbnew/issue25065 eeschema/issue23962 eeschema/issue24044 eeschema/spice_netlists/potentiometers eeschema/spice_netlists/switches \
        eeschema/netlists/test_multiunit_reannotate_4 eeschema/issue25869 eeschema/issue1768; do
        sch+=("$ref/qa/data/$f/$(basename "$f")")
    done
    sch+=("$ref/qa/data/pcbnew/drc_net_chain_tuning_profiles/test_drc_net_chain_tuning_profiles" "$ref/demos/kit-dev-coldfire-xilinx_5213/kit-dev-coldfire-xilinx_5213" "$ref/demos/interf_u/interf_u" "$ref/demos/tiny_tapeout/tinytapeout-demo")
    # Labels aligned otherwise than their angle says.
    sch+=("$ref/qa/data/eeschema/ground_pin_test_mixed" "$ref/qa/data/downgrade/golden/current/body_styles")
    # Text in outline fonts, whose files a PDF holds.
    sch+=("$ref/demos/cm5_minima/CM5_MINIMA_3")
    # References between pages, variables in symbol texts and in the title block, tables, sheets that
    # are not populated, old headers, pages without numbers, and projects KiCad reads in part.
    for f in issue16836/issue16836 issue18299/issue18299 issue18606/issue18606 issue22286/bugtest issue23840/BusAndVectors \
        netlists/bus_junctions/bus_junctions netlists/complex_hierarchy/complex_hierarchy netlists/issue24220/issue24220 \
        netlists/test_global_promotion/test_global_promotion netlists/test_global_promotion_2/test_global_promotion_2 \
        netlists/video/video test_issue24663_sheet_dnp; do
        sch+=("$ref/qa/data/eeschema/$f")
    done
    sch+=("$ref/demos/simulation/sallen_key/sallen_key" "$ref/demos/simulation/power_supplies/buck_conv/buck_conv")
    python3 "$ROOT/test/parity/plot_diff.py" "$bin" sch-svg sch-pdf "${sch[@]}"
    # The same, and three large designs, in the order KiCad draws them: symbols of several units, sheets used
    # sixteen times, hidden texts in symbols, dashed lines and large pictures.
    python3 "$ROOT/test/parity/sch_pages.py" "$bin" "${sch[@]}" "$ref/demos/vme-wren/vme-wren" \
        "$ref/demos/jetson-agx-thor-baseboard/jetson-agx-thor-baseboard" "$ref/demos/openair-max/One-Air-Max"
fi
# Hatches, round corners, ellipses, line endings, texts, stacked pins and pictures on a sheet and in symbols, and KiCad's own sheet of everything.
shapes=("$ROOT"/test/parity/sch_shapes/*/*.kicad_sch)
[ -e "$ref/qa/data/eeschema/api_kitchen_sink.kicad_sch" ] && shapes+=("$ref/qa/data/eeschema/api_kitchen_sink.kicad_sch")
python3 "$ROOT/test/parity/plot_diff.py" "$bin" sch-svg sch-pdf "${shapes[@]}"
python3 "$ROOT/test/parity/sch_dxf_diff.py" "$bin" "${shapes[@]}"
python3 "$ROOT/test/parity/plot_diff.py" "$bin" sch-svg-variant sch-pdf-variant "$ROOT/test/parity/sch_shapes/variants/variants.kicad_sch"
python3 "$ROOT/test/parity/png_diff.py" "$bin" sch sch-mono "$ROOT"/test/parity/sch_shapes/{images/images,texts/texts,pins/pins,flags/flags,photos/photos}
# Arrows, dots and squares at the ends of lines on a board, and the variables of its texts and parts.
boards=("$ROOT"/test/parity/pcb_shapes/*/*.kicad_pcb)
python3 "$ROOT/test/parity/plot_diff.py" "$bin" pcb-svg pcb-svg-clear pcb-svg-fit pcb-pdf pcb-pdf-pages pcb-pdf-top pcb-pdf-menus "${boards[@]}"
python3 "$ROOT/test/parity/gerber_bytes.py" "$bin" "${boards[@]}"
python3 "$ROOT/test/parity/board_dxf_diff.py" "$bin" "${boards[@]}"
python3 "$ROOT/test/parity/png_diff.py" "$bin" pcb "${boards[@]%.kicad_pcb}"
python3 "$ROOT/test/parity/plot_diff.py" "$bin" pcb-svg-fab "$ROOT/test/parity/pcb_shapes/answers/answers.kicad_pcb"
python3 "$ROOT/test/parity/plot_diff.py" "$bin" pcb-svg-variant pcb-pdf-variant "$ROOT/test/parity/pcb_shapes/choices/choices.kicad_pcb"
if [ -d "$ref" ]; then
    python3 "$ROOT/test/parity/plot_diff.py" "$bin" pcb-svg pcb-pdf pcb-pdf-menus "$ref"/qa/data/pcbnew/{issue24442,issue4257,odbpp/variant_field_textvar}.kicad_pcb
fi
# A board whose font is not installed: drawn in the font KiCad takes for it, with a warning. Only
# the font is hidden, from both programs; the colours still come from the person's KiCad settings.
seen=$(mktemp -d "${BP_TMP:-${TMPDIR:-$HOME/.cache}}/font.XXXXXXXX")
board=$(python3 -c "import sys; sys.path.insert(0, '$ROOT/test/parity'); import plot_diff; print(plot_diff.BOARDS['FCC'])")
oracle=$(python3 -c "import sys; sys.path.insert(0, '$ROOT/test/parity'); import plot_diff; print(plot_diff.ORACLE)")
hidden=(env -u BLOOD_KICAD_BRIDGE HOME="$seen" XDG_DATA_HOME="$seen" KICAD_CLI="$oracle" KICAD_CONFIG_HOME="${KICAD_CONFIG_HOME:-$HOME/.config/kicad}" PYTHONPATH="$(python3 -m site --user-site)")
"${hidden[@]}" "$bin" pcb export svg --mode-single -l F.SilkS -o "$seen/without.svg" "$board.kicad_pcb" > /dev/null 2> "$seen/said"
grep -q "warning: font .* is not installed: drawn in" "$seen/said"
"${hidden[@]}" python3 "$ROOT/test/parity/plot_diff.py" "$bin" pcb-svg-back pcb-svg-clear pcb-pdf-top "$board"
echo "PASS missing font: drawn in the font KiCad takes for it"
# A computer without font rules, as Windows is: KiCad brings a small file of its own there.
rules=$ref/qa/resources/windows/fonts/fonts.conf
if [ -f "$rules" ] && command -v bwrap > /dev/null; then
    sed "s#<dir>WINDOWSFONTDIR</dir>#<dir>/usr/share/fonts</dir><dir>/usr/local/share/fonts</dir>#; s#<dir>WINDOWSUSERFONTDIR</dir>##; s#LOCAL_APPDATA_FONTCONFIG_CACHE#$seen/cache#" "$rules" > "$seen/fonts.conf"
    FONTCONFIG_FILE="$seen/fonts.conf" bwrap --dev-bind / / --tmpfs /etc/fonts python3 "$ROOT/test/parity/plot_diff.py" "$bin" sch-svg sch-pdf "$ref/demos/cm5_minima/CM5_MINIMA_3"
fi
# The third font of a collection, beside a font of pictures alone and two broken files, and a computer
# that speaks German.
if python3 -c 'import fontTools' 2> /dev/null && [ -f /usr/share/fonts/truetype/lato/Lato-Black.ttf ]; then
    mkdir -p "$seen/some"
    cp /usr/share/fonts/truetype/lato/Lato-Regular.ttf "$seen/some"
    printf '<?xml version="1.0"?><fontconfig><dir>%s/some</dir><cachedir>%s/cache2</cachedir></fontconfig>' "$seen" "$seen" > "$seen/some.conf"
    for tongue in en_US de_DE; do
        # The German one has fonts that may not be put into a PDF: KiCad draws shapes and hides the words.
        python3 "$ROOT/test/parity/font_folder.py" "$seen/some" "$([ $tongue = de_DE ] && echo 4 || echo 0)"
        FONTCONFIG_FILE="$seen/some.conf" LC_ALL=$tongue.UTF-8 python3 "$ROOT/test/parity/plot_diff.py" "$bin" sch-svg sch-pdf "$ref/demos/cm5_minima/CM5_MINIMA_3"
    done
    # Fonts without programs of their own, which FreeType fits by itself.
    python3 "$ROOT/test/parity/font_folder.py" "$seen/some" bare
    FONTCONFIG_FILE="$seen/some.conf" python3 "$ROOT/test/parity/plot_diff.py" "$bin" sch-svg sch-pdf "$ref/demos/cm5_minima/CM5_MINIMA_3"
fi
# Shapes of a variable font: the only one installed, so that bold text takes its bold shape.
vary='/usr/share/fonts/truetype/ubuntu/UbuntuSans[wdth,wght].ttf'
if [ -f "$vary" ]; then
    mkdir -p "$seen/vary"
    cp "$vary" "$seen/vary"
    printf '<?xml version="1.0"?><fontconfig><dir>%s/vary</dir><cachedir>%s/cache3</cachedir></fontconfig>' "$seen" "$seen" > "$seen/vary.conf"
    FONTCONFIG_FILE="$seen/vary.conf" python3 "$ROOT/test/parity/plot_diff.py" "$bin" sch-svg sch-pdf "$ref/demos/cm5_minima/CM5_MINIMA_3"
fi
# PostScript outlines: a plain font, a collection of large ones whose letters are in groups, one in the
# old Type 1 format, and a variable one, if any is installed.
mixed=$(fc-list ':variable=true:fontformat=CFF' file 2> /dev/null | sed 's/: *$//' | sort | sed -n 1p)
[ -n "$mixed" ] || echo "SKIP variable PostScript font: none is installed"
for post in /usr/share/fonts/opentype/urw-base35/URWGothic-Book.otf /usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc /usr/share/fonts/type1/urw-base35/C059-BdIta.t1 "$mixed"; do
    [ -f "$post" ] || continue
    rm -rf "$seen/post" "$seen/cache4"
    mkdir "$seen/post"
    cp "$post" "$seen/post"
    printf '<?xml version="1.0"?><fontconfig><dir>%s/post</dir><cachedir>%s/cache4</cachedir></fontconfig>' "$seen" "$seen" > "$seen/post.conf"
    FONTCONFIG_FILE="$seen/post.conf" python3 "$ROOT/test/parity/plot_diff.py" "$bin" sch-svg sch-pdf "$ref/demos/cm5_minima/CM5_MINIMA_3"
done
