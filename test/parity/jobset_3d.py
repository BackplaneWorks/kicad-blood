#!/usr/bin/env python3
"""3D jobs of a jobset, one for each setting about copper, through KiCad and ours, solid by solid.

usage: jobset_3d.py OURS BOARD.kicad_pcb      with its project beside it (KICAD_CLI names KiCad's; needs what solid_layers.py needs)
"""
import json, os, shutil, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from solid_layers import HERE, paired, solids

COPPER = {"export_tracks": True, "export_pads": True, "export_zones": True}
CASES = [{}, COPPER, {**COPPER, "export_inner_copper": True}, {**COPPER, "fuse_shapes": True}, {**COPPER, "fill_all_vias": True}, {**COPPER, "extra_pad_thickness": False},
         {**COPPER, "net_filter": "GND"}, {**COPPER, "net_filter": "*VCC*,GND", "use_drill_origin": True}, {"export_silkscreen": True, "export_soldermask": True, "export_pads": True},
         {"cut_vias_in_body": True, "model_report": "models.json"}, {**COPPER, "export_board_body": False, "export_components": False}, {**COPPER, "format": "brep"}, {"export_board_body": False},
         {"format": "brep", "board_only": False}, {"format": "xao", "board_only": False, **COPPER}, {"format": "brep", "board_only": False, "export_board_body": False}, {"format": "xao", "board_only": False, "component_filter": "R*"}]


def run(cli, board, k, case, root, who):
    own = root / f"{who}{k}"
    shutil.copytree(board.parent, own)
    pro = own / (board.stem + ".kicad_pro")
    out = "x." + case.get("format", "step")
    job = {"id": "a", "type": "pcb_export_3d", "description": "", "settings": {"description": "", "output_filename": out, "format": "step", "board_only": True, **case}}
    (own / "j.kicad_jobset").write_text(json.dumps({"jobs": [job], "meta": {"version": 1}, "outputs": [{"id": "b", "type": "folder", "only": [], "settings": {"output_path": "out"}, "description": ""}]}))
    env = {k: v for k, v in os.environ.items() if k != "KICAD_CLI"}
    done = subprocess.run([cli, "jobset", "run", "-f", "j.kicad_jobset", pro.name], cwd=own, env=env, capture_output=True, text=True, timeout=300)
    files = sorted(str(f.relative_to(own)) for f in own.rglob("*") if f.name in (out, "models.json"))
    return done, files, own / "out" / out


def main():
    ours, board = str(Path(sys.argv[1]).resolve()), Path(sys.argv[2]).resolve()
    failed = 0
    with tempfile.TemporaryDirectory(prefix="jobset-3d-") as tmp:
        root = Path(tmp)
        reader = root / "verify"
        subprocess.run([os.getenv("CXX", "c++"), "-std=c++17", "-O1", "-isystem", os.getenv("OCCT_INCLUDE", "/usr/include/opencascade"), HERE.parent / "step/verify.cpp", "-o", reader,
                        *["-l" + l for l in ("TKDESTEP", "TKXSBase", "TKTopAlgo", "TKBRep", "TKG3d", "TKMath", "TKernel")]], check=True)

        def one(k):
            (a, af, x), (b, bf, y) = (run(c, board, k, CASES[k], root, w) for c, w in ((ours, "ours"), (os.environ["KICAD_CLI"], "kicad")))
            if a.returncode != b.returncode or af != bf: return f"exit {a.returncode} against {b.returncode}, files {af} against {bf}: {(a.stdout + a.stderr)[-300:]}"
            if not y.exists(): return ""  # both failed the same way
            p, q = solids(reader, x)[0], solids(reader, y)[0]
            for kind in p:
                lone, box, size = paired(p[kind], q[kind])
                if lone or box[0] > 0.001 or size[0] > 0.01: return f"{kind}: {len(lone)} alone, box {box[0]:.1e}, size {size[0]:.1e}"
            return ""
        with ThreadPoolExecutor(4) as pool:
            for case, why in zip(CASES, pool.map(one, range(len(CASES)))):
                failed += bool(why)
                print("DIFF" if why else "same", json.dumps(case), why, flush=True)
    print(f"{len(CASES) - failed} of {len(CASES)} the same")
    return failed > 0


if __name__ == "__main__": sys.exit(main())
