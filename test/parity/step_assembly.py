"""Compare STEP assembly solids with KiCad via OpenCascade.

Usage: step_assembly.py CLI [FCC|FM1|QPP ...] [--allow-source-volume]
Strict by default. The flag accepts only the verified FM1 J101 source volume
when KiCad's STEP rewrite changes it. Bounding boxes must still match.
"""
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
    return measure(output.parent/"verify", output)


def measure(reader, path):
    result = subprocess.check_output([reader, "--solids", path], text=True)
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
    source_checked = False
    for i, row in enumerate(want):
        # The substrate approximates arcs. Components keep their original surfaces.
        substrate = "--no-board-body" not in flags and i == np.argmax(want[:, 0])
        tol = np.array([max(abs(row[0])*1e-5, 1e-6)] + [0.01 if substrate else 0.0001]*6)
        err = np.max(abs(got-row)/tol, axis=1)
        j = np.argmin(np.where(available, err, np.inf))
        if (err[j] > 1 and tag == "FM1" and not source_checked
                and abs(row[0] - 126.47950) < 0.0001 and "--allow-source-volume" in sys.argv):
            source = measure(tmp/"verify", board.parent/"3d/TYPE-C-31-M-12.step")
            part = source[np.argmax(source[:, 0])]
            mask = available & (np.abs(got[:, 0]-part[0]) < 1e-7)
            candidates = np.flatnonzero(mask & np.all(abs(got[:, 1:]-row[1:]) < 0.0001, axis=1))
            assert len(candidates) == 1
            j = candidates[0]
            assert np.all(abs((got[j, 4:]-got[j, 1:4]) - (part[4:]-part[1:4])) < 1e-7)
            print(f"FM1 J101 volume differs: KiCad {row[0]}, native {got[j,0]}, source {part[0]}", flush=True)
            source_checked = True
            available[j] = False
        elif err[j] > 1:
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
        for key in [a for a in sys.argv[2:] if a != "--allow-source-volume"] or BOARDS:
            for options in [["--subst-models", "-f"], [], ["--no-board-body", "--no-dnp", "--subst-models", "--drill-origin", "-f"]]:
                compare(sys.argv[1], key, tmp, options)
