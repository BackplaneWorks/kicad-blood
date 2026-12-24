#!/usr/bin/env bash
# Compares the natively plotted SVG and PDF files with kicad-cli's, shape by shape.
#   test-plot.sh [BLOOD_CLI]   builds the CLI when none is given
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
CASES=(pcb-svg pcb-svg-back pcb-svg-clear pcb-pdf pcb-pdf-clear pcb-pdf-pages pcb-pdf-menus sch-svg sch-svg-bare sch-pdf sch-pdf-bare sch-pdf-menus)
bin=${1:-}
if [ -z "$bin" ]; then
    tmp=$(mktemp -d "${BP_TMP:-${TMPDIR:-$HOME/.cache}}/plot.XXXXXXXX")
    trap 'rm -rf "$tmp"' EXIT
    bin=$tmp/cli
    (cd "$ROOT" && blood --db "$tmp/db" build kicad_cli.main.main --release -o "$bin")
fi
python3 "$ROOT/test/parity/plot_diff.py" "$bin" "${CASES[@]}"
# The area of text in an outline font is not known yet, which leaves FCC to the companion CLI.
python3 "$ROOT/test/parity/plot_diff.py" "$bin" pcb-svg-fit QPP FM1
