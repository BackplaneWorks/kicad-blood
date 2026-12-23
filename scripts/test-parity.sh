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

mkdir -p "$DB" "$ISO"
cp -r "$ROOT/pkg/kicad_cli/package.blood" "$ROOT/pkg/kicad_cli/src" "$ISO/"

echo "==> Running pkg/kicad_cli unit tests..."
(cd "$ISO" && blood --db "$DB" test --show-output)

echo "==> Building release blood-kicad-cli..."
(cd "$ISO" && blood --db "$DB" build kicad_cli.main.main --release -o "$BIN")

echo "==> Running differential parity & benchmark suite against kicad-cli 10.99.0-bp.17.4..."
python3 "$ROOT/test/parity/compare_parity.py" "$BIN"
