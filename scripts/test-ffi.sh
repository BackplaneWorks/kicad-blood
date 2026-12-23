#!/bin/sh
# Build the C ABI, then drive the shared and static library from C on real
# KiCad files. The edited save must differ from the original in KiCad only by
# the two items that were moved. Pass files, or it uses the three test boards.
set -eu
if [ "${1:-}" != --one ]; then
cd "$(dirname "$0")/.."
scripts/build-ffi.sh
CC=${CC:-clang}
$CC -std=c11 -Wall -Wextra -Werror ffi/tests/smoke.c -o build/smoke -Lbuild -lkicad_blood -Wl,-rpath,"$PWD/build"
$CC -std=c11 -Wall -Wextra -Werror ffi/tests/smoke.c build/libkicad_blood.a -lm -lpthread -ldl -o build/smoke-static
P=${KICAD_TEST_PROJECTS:-$HOME/Documents/i2cjak}
[ $# -gt 0 ] || set -- "$P"/Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler.kicad_pcb \
    "$P"/usb-test-board/usb-test-board.kicad_pcb "$P"/MVAVE_FM1/boards/fm1_main/fm1_main.kicad_pcb \
    "$P"/MVAVE_FM1/boards/fm1_main/*.kicad_sch
# Files are independent: four at a time, each report printed whole.
printf '%s\0' "$@" | xargs -0 -n 1 -P 4 scripts/test-ffi.sh --one
exit
fi

# One file, from the repository root.
f=$2
CLI=${KICAD_CLI:-$HOME/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli}
T=$(mktemp -d)
trap 'rm -rf "$T"' EXIT
check() {
echo "== $(basename "$f")"
build/smoke "$f" "$T/out.${f##*.}"
build/smoke-static "$f" > /dev/null
case $f in *.kicad_pcb)
    "$CLI" pcb export pos --units mm -o "$T/a" "$f" > /dev/null
    "$CLI" pcb export pos --units mm -o "$T/b" "$T/out.kicad_pcb" > /dev/null
    changed=$(diff "$T/a" "$T/b" | grep -c '^> [^#]' || true)
    echo "KiCad reads the edited file, $changed placements moved"
    [ "$changed" -le 2 ] ;;
*.kicad_sch)
    # Sheets load only through their root, so swap this one into a copy.
    d=$(dirname "$f"); root=$(basename "$d")
    [ -f "$d/$root.kicad_sch" ] || exit 0
    rm -rf "$T/p"; mkdir "$T/p"
    cp "$d"/*.kicad_sch "$d"/*.kicad_pro "$T/p/"
    "$CLI" sch export netlist --format kicadsexpr -o "$T/a" "$T/p/$root.kicad_sch" > /dev/null
    cp "$T/out.kicad_sch" "$T/p/$(basename "$f")"
    "$CLI" sch export netlist --format kicadsexpr -o "$T/b" "$T/p/$root.kicad_sch" > /dev/null
    [ "$(grep -c '(comp ' "$T/a")" = "$(grep -c '(comp ' "$T/b")" ]
    echo "KiCad reads the edited sheet, same component count" ;;
esac
}
# Not `if check`: that would switch off set -e inside it.
set +e
(set -e; check) > "$T/log" 2>&1
code=$?
cat "$T/log"
exit $code
