#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
export PATH="$HOME/.blood/bin:$PATH"

if [ -f /home/user/Documents/Backplane/Backplane/scripts/lib-bptmp.sh ]; then
    # shellcheck disable=SC1091
    . /home/user/Documents/Backplane/Backplane/scripts/lib-bptmp.sh
else
    BP_TMP="${BP_TMP:-$HOME/.cache/bp-tmp}"
    mkdir -p "$BP_TMP"
fi

DB="$BP_TMP/blood-db-parity-$$"
ISO="$BP_TMP/iso-kicad-cli-$$"
BIN="$BP_TMP/blood-kicad-cli-$$"
trap 'rm -rf "$DB" "$ISO" "$BIN"' EXIT

mkdir -p "$DB" "$ISO/pkg"
printf 'Workspace { members: ["pkg/*"] }\n' > "$ISO/workspace.blood"
# Copy kicad_cli and every workspace package it depends on, directly or not.
todo=(kicad_cli)
while [ "${#todo[@]}" -gt 0 ]; do
    pkg="${todo[0]}"; todo=("${todo[@]:1}")
    [ ! -d "$ISO/pkg/$pkg" ] || continue
    cp -r "$ROOT/pkg/$pkg" "$ISO/pkg/"
    while read -r dep; do todo+=("$dep"); done \
        < <(grep -o 'Dep { name: "[^"]*"' "$ROOT/pkg/$pkg/package.blood" | cut -d'"' -f2)
done

echo "==> Running pkg/kicad_cli unit tests..."
(cd "$ISO" && blood --db "$DB" test kicad_cli --show-output)

echo "==> Building release blood-kicad-cli..."
(cd "$ISO" && blood --db "$DB" build kicad_cli.main.main --release -o "$BIN")

# Reject malformed input before opening an output file, and propagate the
# failure to the calling process so automation cannot treat it as a success.
printf '%s' '(kicad_pcb' > "$ISO/incomplete.txt"
status=0
"$BIN" pcb export pos -o "$ISO/invalid.csv" "$ISO/incomplete.txt" 2>"$ISO/error" || status=$?
test "$status" = 1
grep -q 'invalid board' "$ISO/error"
test ! -e "$ISO/invalid.csv"

echo "==> Running differential parity & benchmark suite against kicad-cli 10.99.0-bp.17.4..."
python3 "$ROOT/test/parity/compare_parity.py" "$BIN"

echo "==> Comparing file format upgrades with kicad-cli..."
BP_TMP="$BP_TMP" python3 "$ROOT/test/parity/upgrade_diff.py" "$BIN"
