"""Compare every solid of native STEP assemblies with KiCad via OpenCascade."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

import numpy as np
from component_glb_diff import BOARDS, ROOT, ORACLE


def solids(cli, board, output, flags):
    output.unlink(missing_ok=True)
    env = os.environ.copy()
    env["BLOOD_KICAD_BRIDGE"] = "/nonexistent"
    env.setdefault("KICAD10_3DMODEL_DIR", str(ORACLE.parent.parent / "share/kicad/3dmodels"))
    result = subprocess.run([cli, "pcb", "export", "step", *flags, "-o", output, board],
                   env=env, stdout=subprocess.DEVNULL)
    expected = 2 if board.stem == "usb-test-board" and "--subst-models" not in flags else 0
    assert result.returncode == expected and output.is_file(), (cli, board, result.returncode)
    result = subprocess.check_output([output.parent/"verify", "--solids", output], text=True)
    rows = [list(map(float, line.split()[1:])) for line in result.splitlines() if line.startswith("SOLID ")]
    assert rows and np.isfinite(rows).all()
    return np.asarray(rows)


def compare(cli, tag, tmp, flags):
    board = (ROOT/BOARDS[tag]).with_suffix(".kicad_pcb")
    got = solids(cli, board, tmp/"native.step", flags)
    want = solids(ORACLE, board, tmp/"oracle.step", flags)
    print(tag, flags, len(got), "/", len(want), "solids", flush=True)
    assert len(got) == len(want)
    available = np.ones(len(got), dtype=bool)
    failures = []
    for i, row in enumerate(want):
        # The substrate approximates arcs. Components keep their original surfaces.
        substrate = "--no-board-body" not in flags and i == np.argmax(want[:, 0])
        tol = np.array([max(abs(row[0])*1e-5, 1e-6)] + [0.01 if substrate else 0.0001]*6)
        err = np.max(abs(got-row)/tol, axis=1)
        j = np.argmin(np.where(available, err, np.inf))
        if err[j] > 1:
            failures.append((row, got[j]))
        else:
            available[j] = False
    assert not failures, (len(failures), failures[:2])


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("assertions required")
    with tempfile.TemporaryDirectory() as scratch:
        tmp = Path(scratch)
        subprocess.run([os.getenv("CXX", "c++"), "-std=c++17", "-isystem",
                        os.getenv("OCCT_INCLUDE", "/usr/include/opencascade"),
                        Path(__file__).resolve().parents[1]/"step/verify.cpp", "-o", tmp/"verify",
                        "-lTKDESTEP", "-lTKXSBase", "-lTKTopAlgo", "-lTKBRep", "-lTKG3d",
                        "-lTKMath", "-lTKernel"], check=True)
        for key in sys.argv[2:] or BOARDS:
            for options in [["--subst-models", "-f"], [], ["--no-board-body", "--no-dnp", "--subst-models", "--drill-origin", "-f"]]:
                compare(sys.argv[1], key, tmp, options)
