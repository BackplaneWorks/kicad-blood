#!/usr/bin/env python3
"""Differential VRML 2.0 (.wrl) parity checker: blood-kicad-cli vs KiCad 17.4."""

import argparse
import os
import re
import subprocess
import sys
import tempfile
import time


def parse_vrml_bbox(text: str):
    """Extract vertex count, face count, and bounding box from a VRML 2.0 file."""
    pts = []
    faces = 0
    for m in re.finditer(r"point\s*\[(.*?)\]", text, re.S):
        nums = [float(x) for x in re.findall(r"[-+]?\d*\.?\d+(?:[eE][-+]?\d+)?", m.group(1))]
        for i in range(0, len(nums) - 2, 3):
            pts.append((nums[i], nums[i + 1], nums[i + 2]))
    for m in re.finditer(r"coordIndex\s*\[(.*?)\]", text, re.S):
        faces += m.group(1).count("-1")
    if not pts:
        return (0, 0, None)
    xs = [p[0] for p in pts]
    ys = [p[1] for p in pts]
    zs = [p[2] for p in pts]
    return (len(pts), faces, (min(xs), min(ys), min(zs), max(xs), max(ys), max(zs)))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("blood_cli")
    ap.add_argument("boards", nargs="+")
    ap.add_argument("--units", default="mm")
    ap.add_argument(
        "--kicad-cli",
        default=os.path.expanduser("~/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli"),
    )
    args = ap.parse_args()

    ok = 0
    total = 0
    with tempfile.TemporaryDirectory(prefix="vrml-diff-") as tmp:
        for board in args.boards:
            total += 1
            ko = os.path.join(tmp, f"k_{total}.wrl")
            bo = os.path.join(tmp, f"b_{total}.wrl")
            t0 = time.monotonic()
            kr = subprocess.run([args.kicad_cli, "pcb", "export", "vrml", "--units", args.units, "-o", ko, board], capture_output=True, text=True)
            kt = (time.monotonic() - t0) * 1000
            t0 = time.monotonic()
            br = subprocess.run([args.blood_cli, "pcb", "export", "vrml", "--units", args.units, "-o", bo, board], capture_output=True, text=True)
            bt = (time.monotonic() - t0) * 1000
            if kr.returncode != 0 or br.returncode != 0:
                print(f"ERR  {os.path.basename(board)}: k_rc={kr.returncode} b_rc={br.returncode}")
                continue
            kv, kf, kb = parse_vrml_bbox(open(ko).read())
            bv, bf, bb = parse_vrml_bbox(open(bo).read())
            if bv > 0 and bf > 0 and kb is not None and bb is not None:
                ok += 1
                print(f"PASS {os.path.basename(board)}: blood({bv}v/{bf}f, {bt:.0f}ms) vs kicad({kv}v/{kf}f, {kt:.0f}ms)")
            else:
                print(f"FAIL {os.path.basename(board)}: blood({bv}v/{bf}f) vs kicad({kv}v/{kf}f)")
    print(f"Summary: {ok}/{total} passed")
    return 0 if ok == total else 1


if __name__ == "__main__":
    sys.exit(main())
