#!/bin/sh
# Build build/libkicad_blood.{so,a} and regenerate ffi/kicad_blood.h.
set -eu
cd "$(dirname "$0")/.."
BLOOD=${BLOOD:-$HOME/.blood/bin/blood}
mkdir -p build ffi
"$BLOOD" build kicad_ffi --emit cdylib --emit-header build/kicad_blood.h -o build/libkicad_blood.so
"$BLOOD" build kicad_ffi --emit staticlib -o build/libkicad_blood.a
# Only touch the committed header when the ABI really changed.
cmp -s build/kicad_blood.h ffi/kicad_blood.h || cp build/kicad_blood.h ffi/kicad_blood.h
