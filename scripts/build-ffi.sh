#!/bin/sh
# Build native shared + static FFI libraries and regenerate ffi/kicad_blood.h.
# Supports Linux (.so/.a), macOS (.dylib/.a), and Windows (.dll/.lib), plus
# optional cross-compilation via TARGET=<triple>.
set -eu
cd "$(dirname "$0")/.."
BLOOD=${BLOOD:-$HOME/.blood/bin/blood}
TARGET=${TARGET:-}
mkdir -p build ffi

OS_NAME=$(uname -s 2>/dev/null || echo Linux)
if [ -n "$TARGET" ]; then
    case "$TARGET" in
        *darwin*|*apple*)   CDYLIB="build/libkicad_blood.dylib"; STATICLIB="build/libkicad_blood.a" ;;
        *windows*|*msvc*|*mingw*) CDYLIB="build/kicad_blood.dll"; STATICLIB="build/kicad_blood.lib" ;;
        *)                  CDYLIB="build/libkicad_blood.so"; STATICLIB="build/libkicad_blood.a" ;;
    esac
    "$BLOOD" build kicad_ffi --target "$TARGET" --emit cdylib --emit-header build/kicad_blood.h -o "$CDYLIB"
    "$BLOOD" build kicad_ffi --target "$TARGET" --emit staticlib -o "$STATICLIB"
else
    case "$OS_NAME" in
        Darwin)
            CDYLIB="build/libkicad_blood.dylib"
            STATICLIB="build/libkicad_blood.a"
            ;;
        MINGW*|MSYS*|CYGWIN*|Windows_NT)
            CDYLIB="build/kicad_blood.dll"
            STATICLIB="build/kicad_blood.lib"
            ;;
        *)
            CDYLIB="build/libkicad_blood.so"
            STATICLIB="build/libkicad_blood.a"
            ;;
    esac
    "$BLOOD" build kicad_ffi --emit cdylib --emit-header build/kicad_blood.h -o "$CDYLIB"
    "$BLOOD" build kicad_ffi --emit staticlib -o "$STATICLIB"
fi

# Only touch the committed header when the ABI really changed.
cmp -s build/kicad_blood.h ffi/kicad_blood.h || cp build/kicad_blood.h ffi/kicad_blood.h
