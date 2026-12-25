"""Compare STEP solids and check that every model point shifts by the drill origin."""
from decimal import Decimal
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

from compare_parity import BOARDS, ORACLE_CLI


def points(path):
    rows = re.findall(r"CARTESIAN_POINT\('',\(([^)]+)\)\)", path.read_text())
    return [tuple(map(Decimal, row.split(","))) for row in rows]


def check(cli, board, tmp):
    aux = re.search(r"\(aux_axis_origin\s+([-\d.]+)\s+([-\d.]+)", board.read_text())
    x, y = map(Decimal, aux.groups()) if aux else (0, 0)
    env = os.environ.copy()
    env.pop("BLOOD_KICAD_BRIDGE", None)
    for exe, name, flags in [(cli, "original", []), (cli, "shifted", ["--drill-origin"]),
                             (ORACLE_CLI, "oracle", ["--drill-origin"])]:
        subprocess.run([exe, "pcb", "export", "step", "--board-only", "--force", *flags,
                        "-o", tmp/f"{name}.step", board], env=env, check=True, stdout=subprocess.DEVNULL)
    original = points(tmp/"original.step")
    shifted = points(tmp/"shifted.step")
    assert len(original) > 1 and original[0] == shifted[0] == (0, 0, 0)
    # Where products are put stays at the origin, everything that is drawn moves. Middles of arcs have more digits than a nanometre.
    a, b = ([p for p in all if p != (0, 0, 0)] for all in (original, shifted))
    assert len(a) == len(b) and all(abs(q[0]-p[0]+x) < Decimal("1e-9") and abs(q[1]-p[1]-y) < Decimal("1e-9") and q[2] == p[2] for p, q in zip(a, b))
    out = subprocess.check_output([tmp/"verify", tmp/"shifted.step", tmp/"oracle.step"], text=True)
    volume = float(re.search(r"oracle.step volume_mm3=(\S+)", out)[1])
    delta = float(re.search(r"volume_delta_mm3=(\S+)", out)[1])
    assert abs(delta) <= 1e-5*volume
    print(board.stem, len(shifted)-1, "points checked, volume delta", delta, "mm³")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("assertions required")
    with tempfile.TemporaryDirectory(dir=os.getenv("BP_TMP", Path.home()/".cache/bp-tmp")) as scratch:
        tmp = Path(scratch)
        subprocess.run([os.getenv("CXX", "c++"), "-std=c++17", "-isystem",
                        os.getenv("OCCT_INCLUDE", "/usr/include/opencascade"),
                        Path(__file__).resolve().parents[1]/"step/verify.cpp", "-o", tmp/"verify",
                        "-lTKDESTEP", "-lTKXSBase", "-lTKTopAlgo", "-lTKBRep", "-lTKG3d",
                        "-lTKMath", "-lTKernel"], check=True)
        for _, pcb, _ in BOARDS:
            check(sys.argv[1], Path(pcb), tmp)
