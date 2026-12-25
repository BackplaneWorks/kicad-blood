#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BLOOD_CLI="${1:-$ROOT/target/blood-kicad-cli}"
BOARD_ROOT="${BOARD_ROOT:-$(dirname "$(dirname "$ROOT")")}"

if [ ! -x "$BLOOD_CLI" ]; then
  (cd "$ROOT" && ~/.blood/bin/blood build kicad_cli.main.main -o "$BLOOD_CLI")
fi

TMP_BASE="${BP_TMP:-$HOME/.cache/bp-tmp}"
mkdir -p "$TMP_BASE"
TMP="$(mktemp -d "$TMP_BASE/cli-jobset-XXXXXX")"
trap 'rm -rf "$TMP"' EXIT

python3 - "$BLOOD_CLI" "$TMP" "$BOARD_ROOT" <<'PY'
import json, os, shutil, subprocess, sys

blood_cli, tmp, board_root = sys.argv[1:4]
fcc_dir = os.path.join(board_root, "usb-test-board")
assert os.path.exists(os.path.join(fcc_dir, "usb-test-board.kicad_pro")), f"FCC not found under {board_root}"

proj = os.path.join(tmp, "fcc")
shutil.copytree(fcc_dir, proj, ignore=shutil.ignore_patterns(".git", "mfg", "out"))
pro_file = os.path.join(proj, "usb-test-board.kicad_pro")

# 1. Valid multi-job jobset: gerbers + drill + netlist + ipcd356 (NO bridge!)
js_path = os.path.join(proj, "fab.kicad_jobset")
with open(js_path, "w") as f:
    json.dump({
        "meta": {"version": 1},
        "jobs": [
            {"id": "j1", "type": "pcb_export_gerbers", "settings": {"plot_drawing_sheet": False}},
            {"id": "j2", "type": "pcb_export_drill", "settings": {}},
            {"id": "j3", "type": "sch_export_netlist", "settings": {"format": "kicad", "output_filename": "fcc.net"}},
            {"id": "j4", "type": "pcb_export_ipcd356", "settings": {"output_filename": "fcc.d356"}},
        ],
        "outputs": [
            {"id": "o1", "description": "Fab", "type": "folder", "settings": {"output_path": "fab_out/"}}
        ],
    }, f)

env = {k: v for k, v in os.environ.items() if k != "BLOOD_KICAD_BRIDGE"}
res = subprocess.run([blood_cli, "jobset", "run", "-f", js_path, pro_file], env=env, capture_output=True, text=True)
assert res.returncode == 0, f"jobset run failed: rc={res.returncode} stderr={res.stderr}"

out_dir = os.path.join(proj, "fab_out")
files = os.listdir(out_dir)
assert any(f.endswith((".gbr", ".gtl", ".gbl", ".gm1")) for f in files), f"no gerbers in {files}"
assert any(f.endswith(".drl") for f in files), f"no drills in {files}"
assert "fcc.net" in files and os.path.getsize(os.path.join(out_dir, "fcc.net")) > 1000
assert "fcc.d356" in files and os.path.getsize(os.path.join(out_dir, "fcc.d356")) > 1000

# 2. An unknown job type fails the run and delivers nothing, as in KiCad.
bad_js = os.path.join(proj, "bad.kicad_jobset")
with open(bad_js, "w") as f:
    json.dump({
        "meta": {"version": 1},
        "jobs": [{"id": "j1", "type": "special_from_the_future", "settings": {}}],
        "outputs": [{"id": "o1", "type": "folder", "settings": {"output_path": "bad_out/"}}],
    }, f)
res_bad = subprocess.run([blood_cli, "jobset", "run", "-f", bad_js, pro_file], env=env, capture_output=True, text=True)
assert res_bad.returncode == 6, f"unknown job type: exit {res_bad.returncode}, not 6"
assert not os.path.exists(os.path.join(proj, "bad_out")), "unknown job type: files delivered"

print(f"PASS: native jobset run generated {len(files)} fab files (gerbers+drill+netlist+ipcd356) and rejected unknown job type")
PY

# Every setting of every job, against KiCad where it is installed.
KICAD_SRC="${KICAD_SRC:-$ROOT/.ref/Backplane_KiCad}"
KICAD_CLI="${KICAD_CLI:-$HOME/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli}"
if [ -x "$KICAD_CLI" ] && [ -d "$KICAD_SRC/qa/data/pcbnew/variant_test" ]; then
  KICAD_CLI="$KICAD_CLI" python3 "$ROOT/test/parity/jobset_settings.py" "$BLOOD_CLI" "$KICAD_SRC/qa/data/pcbnew/variant_test/variant_test.kicad_pro"
  # Whole jobsets: destinations, names, failures, files copied and commands run.
  BP_TMP="$TMP_BASE" KICAD_CLI="$KICAD_CLI" python3 "$ROOT/test/parity/jobset_runs.py" "$BLOOD_CLI"
  # Board DXF jobs drawn as outlines, or with texts that stay texts, on boards with every kind of graphic.
  BP_TMP="$TMP_BASE" KICAD_CLI="$KICAD_CLI" python3 "$ROOT/test/parity/jobset_dxf.py" "$BLOOD_CLI" "$ROOT"/test/parity/hatches/hatches.kicad_pcb "$ROOT"/test/parity/pcb_shapes/*/*.kicad_pcb
  # VRML with its models in a folder, from the command and from a job. Models in STEP need the mesher.
  if [ -x "${BACKPLANE_STEP2GLB:-}" ]; then
    BP_TMP="$TMP_BASE" KICAD_CLI="$KICAD_CLI" KICAD10_3DMODEL_DIR="${KICAD10_3DMODEL_DIR:-$(dirname "$(dirname "$KICAD_CLI")")/share/kicad/3dmodels}" \
      python3 "$ROOT/test/parity/vrml_models.py" "$BLOOD_CLI" "$KICAD_SRC/demos/pic_programmer/pic_programmer.kicad_pcb" "$KICAD_SRC/demos/complex_hierarchy/complex_hierarchy.kicad_pcb"
  else
    echo "SKIP: VRML models, needs BACKPLANE_STEP2GLB"
  fi
else
  echo "SKIP: jobset settings, needs kicad-cli and KiCad's test boards"
fi
