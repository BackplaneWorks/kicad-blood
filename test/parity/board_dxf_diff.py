#!/usr/bin/env python3
"""Compare `pcb export dxf` with kicad-cli: file names, messages and bytes.

Usage: board_dxf_diff.py BLOOD_CLI [BOARD.kicad_pcb ...]

SAME is byte for byte, ORDER has the same drawing items in another order, REFUSED is a board the
CLI says it does not draw. Anything else is a FAIL, with the number of items that differ once
rounded to five decimals. Exits 1 on a FAIL.
"""
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import os
import subprocess
import sys
import tempfile

ORACLE = os.environ.get("KICAD_CLI") or str(
    Path.home() / ".backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli")
ROOT = Path(os.environ.get("KICAD_BOARDS") or Path.home() / "Documents/kicad-boards")
BOARDS = [ROOT / f"{b}.kicad_pcb" for b in (
    "usb-test-board/usb-test-board",
    "MVAVE_FM1/boards/fm1_main/fm1_main",
    "Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler")]
CASES = [
    ["--mode-multi", "-l", "F.Cu,B.Cu,F.Mask,B.Mask,F.Paste,B.Paste,F.SilkS,B.SilkS,F.Fab,Edge.Cuts"],
    ["-l", "F.Cu,F.SilkS", "--cl", "Edge.Cuts", "--ou", "mm", "--drill-shape-opt", "1"],
    ["--mode-multi", "-l", "F.SilkS,Edge.Cuts", "--uc", "--ibt", "--udo"],
    # Pads sketched on both sides, and a common copper layer few boards have.
    ["--mode-multi", "-l", "F.Fab,B.Fab,F.SilkS", "--sp", "--cl", "In8.Cu"],
    ["--mode-single", "-l", "F.Cu,In8.Cu,F.SilkS", "--cl", "Edge.Cuts", "--ibt", "--scale", "2"],
]


def items(path):
    lines = path.read_text(errors="replace").split("\n")
    out, item, on = [], None, False
    for code, val in zip(lines[::2], lines[1::2]):
        code = code.strip()
        if code == "2" and val == "ENTITIES":
            on = True
        elif on and code == "0":
            if item:
                out.append(tuple(item))
            if val == "ENDSEC":
                break
            item = [val]
        elif on and item and code not in ("5", "330"):
            item.append((code, val))
    return out


def rounded(item):
    return tuple((x[0], round(float(x[1]), 5)) if isinstance(x, tuple) and "." in x[1] and x[0] != "8" else x for x in item)


def run(cli, args, out, board):
    env = {**os.environ, "BLOOD_KICAD_NO_BRIDGE": "1"}
    p = subprocess.run([cli, "pcb", "export", "dxf", *args, "-o", f"{out}/{'all.dxf' if '--mode-single' in args else ''}", board], capture_output=True, text=True, timeout=300, env=env)
    return p.returncode, p.stdout.replace(str(out), "OUT"), p.stderr.strip()[-120:]


def compare(job):
    cli, board, args = job
    with tempfile.TemporaryDirectory(prefix="board-dxf-") as tmp:
        a, b = Path(tmp, "kicad"), Path(tmp, "blood")
        a.mkdir()
        b.mkdir()
        want, got = run(ORACLE, args, a, board), run(cli, args, b, board)
        if want[0]:
            return [("SKIP", f"kicad-cli says {want[0]}")]
        if got[0] == 2:
            return [("REFUSED", got[2])]
        if got[0]:
            return [("FAIL", f"exit {got[0]}: {got[2]}")]
        out = []
        names = sorted(p.name for p in a.iterdir())
        if names != sorted(p.name for p in b.iterdir()):
            out.append(("FAIL", "other file names"))
        if want[1] != got[1]:
            out.append(("FAIL", "other messages"))
        for name in names:
            if not (b / name).exists():
                continue
            if (a / name).read_bytes() == (b / name).read_bytes():
                out.append(("SAME", ""))
                continue
            x, y = Counter(items(a / name)), Counter(items(b / name))
            if x == y:
                out.append(("ORDER", ""))
                continue
            x, y = Counter(map(rounded, x.elements())), Counter(map(rounded, y.elements()))
            out.append(("FAIL", f"{name}: {(x - y).total()} missing, {(y - x).total()} extra of {x.total()}"))
        return out


def main():
    cli = str(Path(sys.argv[1]).resolve())
    boards = sys.argv[2:] or [str(b) for b in BOARDS]
    jobs = [(cli, b, c) for b in boards for c in CASES]
    total = Counter()
    with ThreadPoolExecutor(int(os.environ.get("DXF_JOBS", "6"))) as pool:
        for (_, board, args), found in zip(jobs, pool.map(compare, jobs)):
            total.update(k for k, _ in found)
            for kind, why in found:
                if why:
                    print(kind, Path(board).name, "--uc" if "--uc" in args else args[0], why)
    print("board dxf:", ", ".join(f"{k} {n}" for k, n in sorted(total.items())))
    return 1 if total["FAIL"] or not total["SAME"] else 0


if __name__ == "__main__":
    sys.exit(main())
