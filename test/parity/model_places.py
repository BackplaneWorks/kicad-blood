#!/usr/bin/env python3
"""Where the models of a board are looked for, ours beside KiCad's: the reports of `pcb export step --model-report`.

usage: model_places.py OURS      (KICAD_CLI names KiCad's, KICAD10_3DMODEL_DIR its models)
"""
import json, os, re, shutil, subprocess, sys, tempfile
from pathlib import Path

PART = "Resistor_SMD.3dshapes/R_0603_1608Metric.step"
NAMES = ["${KICAD10_3DMODEL_DIR}/" + PART, "$(KICAD10_3DMODEL_DIR)/" + PART, "${KICAD6_3DMODEL_DIR}/" + PART, "${KISYS3DMOD}/" + PART, PART, "KICAD10_3DMODEL_DIR:" + PART,
         ":KICAD10_3DMODEL_DIR:" + PART, "${KIPRJMOD}/in_project.step", "in_project.step", "./in_project.step", "sub/deep.step", "in_library.step", "../beside_library.step", "in_cwd.step", "everywhere.step",
         "${MINE}/mine.step", "MINE:mine.step", ":MINE:mine.step", "${FROM_ENV}/env.step", "FROM_ENV:env.step", "${NOWHERE}/x.step", "NOWHERE:x.step", "nowhere.step", "${KIPRJMOD}/nowhere.step", "", "${WORD}/env.step", "${BOTH}/env.step", "${MINE}/../env/./env.step", "sub/../in_project.step"]


def main():
    ours = str(Path(sys.argv[1]).resolve())
    stock = Path(os.environ["KICAD10_3DMODEL_DIR"])
    with tempfile.TemporaryDirectory(prefix="model-places-") as tmp:
        root = Path(tmp).resolve()
        for d in ("p/sub", "lib/L.pretty", "cwd", "own", "env", "config/10.99"): (root / d).mkdir(parents=True)
        for f in ("p/in_project.step", "p/sub/deep.step", "lib/L.pretty/in_library.step", "lib/beside_library.step", "cwd/in_cwd.step", "own/mine.step", "env/env.step",
                  "p/everywhere.step", "lib/L.pretty/everywhere.step", "cwd/everywhere.step"): shutil.copy(stock / PART, root / f)
        for f in Path(os.environ["KICAD_CONFIG_HOME"]).glob("10.99/*"):
            if f.is_file(): shutil.copy(f, root / "config/10.99")
        common = root / "config/10.99/kicad_common.json"
        have = json.loads(common.read_text()) if common.exists() else {}
        have.setdefault("environment", {})["vars"] = {"MINE": str(root / "own")}
        common.write_text(json.dumps(have))
        (root / "p/b.kicad_pro").write_text('{"board": {}, "text_variables": {"WORD": "' + str(root / 'env') + '", "BOTH": "' + str(root / 'env') + '"}, "meta": {"filename": "b.kicad_pro", "version": 3}}')
        (root / "p/fp-lib-table").write_text(f'(fp_lib_table (version 7) (lib (name "L")(type "KiCad")(uri "{root}/lib/L.pretty")(options "")(descr "")))')
        parts = "".join(f'(footprint "L:x{k}" (layer "F.Cu") (uuid "00000000-0000-0000-0000-0000000000{k:02d}") (at {5 + k % 6 * 5} {5 + k // 6 * 5}) (property "Reference" "R{k}" (at 0 0 0) (layer "F.SilkS")) (attr smd)'
                        f' (model "{name}" (offset (xyz 0 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 0))))\n' for k, name in enumerate(NAMES))
        (root / "p/b.kicad_pcb").write_text('(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.99") (general (thickness 1.6)) (paper "A4")\n'
            '(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (25 "Edge.Cuts" user))\n' + parts +
            '(gr_rect (start 0 0) (end 40 40) (stroke (width 0.1) (type solid)) (fill none) (layer "Edge.Cuts")))\n')
        env = {k: v for k, v in os.environ.items() if k != "KICAD_CLI"} | {"KICAD_CONFIG_HOME": str(root / "config"), "FROM_ENV": str(root / "env"), "BOTH": str(root / "own")}
        got = []
        for cli in (ours, os.environ["KICAD_CLI"]):
            out = root / "out"
            out.mkdir(exist_ok=True)
            done = subprocess.run([cli, "pcb", "export", "step", "-f", "--model-report", out / "r.json", "-o", out / "b.step", root / "p/b.kicad_pcb"], cwd=root / "cwd", env=env, capture_output=True, text=True, timeout=100)
            if not (out / "r.json").exists(): sys.exit(f"no report: {done.stdout}{done.stderr}")
            rows = {m["ref"]: m for m in json.loads((out / "r.json").read_text())["models"]}
            said = sorted(l for l in done.stdout.splitlines() if "3D model" in l or "File not found" in l)
            got.append((rows, said, done.returncode))
            shutil.rmtree(out)
        wrong = 0
        for k, name in enumerate(NAMES):
            a, b = (g[0].get(f"R{k}") for g in got)
            wrong += a != b
            print("same" if a == b else "DIFF", repr(name), (b or {}).get("status"), "" if a == b else f"\n   ours  {a}\n   KiCad {b}")
        for what, k in (("messages", 1), ("exit code", 2)):
            if got[0][k] != got[1][k]: wrong += 1; print("DIFF", what, "\n   ours  ", got[0][k], "\n   KiCad ", got[1][k])
    print(f"{wrong} differences")
    return wrong > 0


if __name__ == "__main__": sys.exit(main())
