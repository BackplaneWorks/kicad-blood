#!/usr/bin/env bash
# Compares native Gerber exports with kicad-cli's, byte for byte.
#   test-gerbers.sh [BLOOD_CLI] [BOARD...]   builds the CLI when none is given
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
bin=${1:-}
if [ -z "$bin" ]; then
    tmp=$(mktemp -d "${BP_TMP:-${TMPDIR:-$HOME/.cache}}/gerbers.XXXXXXXX")
    trap 'rm -rf "$tmp"' EXIT
    bin=$tmp/cli
    (cd "$ROOT" && blood --db "$tmp/db" build kicad_cli.main.main --release -o "$bin")
fi
python3 "$ROOT/test/parity/gerber_bytes.py" "$bin" "${@:2}"
