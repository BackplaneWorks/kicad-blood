#!/bin/sh
# Build the C ABI, then drive the shared and static library from C on real
# KiCad files. The edited save must differ from the original in KiCad only by
# the two items that were moved. Pass files, or it uses the default set below.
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
    "$P"/MVAVE_FM1/boards/fm1_main/*.kicad_sch \
    "$P"/private_ring/boards/private_ring/private.pretty/*.kicad_mod
[ -d "$P/MVAVE_FM1" ] && python3 ffi/tests/definitions.py build/libkicad_blood.so \
    "${KICAD_CLI:-$HOME/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli}" "$P/MVAVE_FM1/boards/fm1_main" power.kicad_sch
for b in usb-test-board/usb-test-board MVAVE_FM1/boards/fm1_main/fm1_main; do
    [ ! -f "$P/$b.kicad_pcb" ] || python3 ffi/tests/ipc.py build/libkicad_blood.so \
        "${KICAD_CLI:-$HOME/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli}" "$P/$b.kicad_pcb"
done
# Live-document operations, judged by kicad-cli; one process per board.
for b in Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler usb-test-board/usb-test-board MVAVE_FM1/boards/fm1_main/fm1_main; do
    [ ! -f "$P/$b.kicad_pcb" ] || printf '%s\0' "$P/$b.kicad_pcb"
done | KICAD_CLI="${KICAD_CLI:-$HOME/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli}" \
    xargs -0 -r -n 1 -P 3 python3 -u ffi/tests/live.py build/libkicad_blood.so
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
*.kicad_mod)
    [ -f "$T/out.kicad_mod" ] || { echo "nothing to edit"; exit 0; }
    # KiCad rewrites the edited file; the added line must still be in the footprint.
    mkdir "$T/a.pretty" "$T/b.pretty"
    cp "$f" "$T/a.pretty/"; cp "$T/out.kicad_mod" "$T/b.pretty/$(basename "$f")"
    for s in a b; do "$CLI" fp upgrade --force -o "$T/$s-out.pretty" "$T/$s.pretty" > /dev/null; done
    ids() { grep -o '(uuid "[^"]*")' "$1"/*.kicad_mod | sort; }
    ids "$T/a-out.pretty" > "$T/ia"; ids "$T/b-out.pretty" > "$T/ib"
    [ "$(diff "$T/ia" "$T/ib" | grep '^[<>]')" = '> (uuid "00000000-0000-4000-8000-00000000adde")' ]
    echo "KiCad reads the edited footprint, only the added line is new" ;;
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
