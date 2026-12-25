#!/usr/bin/env bash
# kicad-cli multiboard, pcb assembly and extruded bodies against KiCad: scripts/test-multiboard.sh BLOOD_CLI
# BACKPLANE_STEP2GLB names the mesher that the solid check of export-step needs.
set -euo pipefail
cd "$(dirname "$0")/.."
bad=0
python3 test/parity/multiboard_diff.py "$1" || bad=1
python3 test/parity/multiboard_step.py "$1" || bad=1
python3 test/parity/assembly_diff.py "$1" || bad=1
# Bodies drawn from footprints' outlines, in STEP, GLB and IDF files.
python3 test/parity/extruded_diff.py "$1" || bad=1
exit $bad
