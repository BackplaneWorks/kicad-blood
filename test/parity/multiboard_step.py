#!/usr/bin/env python3
"""`kicad-cli multiboard export-step` against KiCad: boards mated, moved, turned and in each other.

    multiboard_step.py BLOOD_CLI [NAME ...]

KiCad's own server makes the assemblies from its demo multiboard-mezzanine. What is printed and the exit code have to be the
same, and every solid of the STEP files is measured with OpenCASCADE. Needs numpy, a C++ compiler, OCCT's headers and
BACKPLANE_STEP2GLB. "left to KiCad" counts the assemblies whose solids are too near each other for our meshes.
"""
import concurrent.futures as cf, os, re, shutil, subprocess, sys, tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parents[1] / "pkg/pcbnew")]
import numpy as np
from mb_oracle import Server, ld, varint, wire
from multiboard_diff import DEMO, ENV, ORACLE, ROOT
from step_assembly import measure

BRIDGE = 127


def mate(standoff=10, offset="0 0", flip="no", rotate=0):
    return ("mate", "MATE_MEZZ_J1", f'(connector_mate "MATE_MEZZ_J1" (from "motherboard" "J1") (to "sensor_mezzanine" "J1") (standoff {standoff}) (offset {offset}) (flip {flip}) (rotate {rotate}))')


def board(name, at, turn="0 0 0", fixed="yes"):
    return ("instance", name, f'(board_instance "{name}" (module "{name}") (pcb "{name}/{name}.kicad_pcb") (fixed {fixed}) (translation {at}) (rotation {turn}))')


GONE = ("mate", "MATE_MEZZ_J1", None)
ASSEMBLIES = {
    "demo": [], "high": [mate(20)], "higher": [mate(40)], "close": [mate(9)], "pins": [mate(12)], "shifted": [mate(10, "1.27 0")], "turned": [mate(10, rotate=90)],
    "flipped": [mate(10, flip="yes")], "overlap": [board("power_io_board", "40 -8 0")], "abut": [board("power_io_board", "85 -8 0")], "gap": [board("power_io_board", "85.2 -8 0")],
    "above": [board("power_io_board", "20 -8 30")], "tilted": [board("power_io_board", "96 -8 0", "10 20 30")], "tilted-in": [board("power_io_board", "60 -8 -5", "10 20 30")],
    "loose": [GONE], "loose-in": [GONE, board("sensor_mezzanine", "36 -5 1", fixed="no")], "loose-far": [GONE, board("sensor_mezzanine", "36 -5 60", fixed="no")],
    "all-apart": [mate(40), board("power_io_board", "120 -8 0", "0 0 90")], "base-turned": [mate(20), board("motherboard", "5 6 7", "0 0 45"), board("power_io_board", "300 0 0")],
}


def make(project, root):
    """A folder for each assembly, edited and saved by KiCad."""
    first = root / "first"
    shutil.copytree(project, first)
    with Server(first / "motherboard/motherboard.kicad_pcb") as server:
        for name, edits in ASSEMBLIES.items():
            shutil.copytree(project, root / name)
            if edits:
                body = ld(2, str(root / name / "system.kicad_mbasm")) + b"".join(
                    ld(4, wire({"action": "update" if record else "delete", "kind": kind, "id": id, "record": record or ""})) for kind, id, record in edits)
                out = server.ask("EditMultiBoard", body + varint(5 << 3) + varint(1))
                assert "error" not in out, (name, out)


def run(cli, folder, args, out=None):
    r = subprocess.run([cli, "multiboard", "export-step", *args, *(["-o", out] if out else []), "system.kicad_mbasm"], cwd=folder, capture_output=True, text=True, env=ENV, timeout=100)
    return settled(r.stdout), r.stderr, r.returncode


def settled(text):
    """An error of the pins below 1e-9 mm is only how sine and cosine round: 7.9e-15 and 1.6e-14 are both none."""
    return re.sub(r"max lateral error=([^ ]+) mm", lambda m: m[0] if float(m[1]) > 1e-9 else "max lateral error=0 mm", text)


def solids_differ(got, want):
    if len(got) != len(want):
        return f"{len(got)} solids, KiCad has {len(want)}"
    free = np.ones(len(got), bool)
    for row in want:
        err = np.max(np.abs(got - row) / np.array([max(abs(row[0]) * 1e-4, 1e-6)] + [0.01] * 6), axis=1)
        j = np.argmin(np.where(free, err, np.inf))
        if err[j] > 1 or not free[j]:
            return f"no solid like {row}; nearest {got[j]}"
        free[j] = False


def compare(mine, reader, root, name):
    folder, wrong, left = root / name, [], 0
    theirs, ours = run(ORACLE, folder, ["--check-collisions"], "k.step"), run(mine, folder, ["--check-collisions"], "b.step")
    if ours[2] == BRIDGE:
        left = 1
        if (folder / "b.step").exists() or ours[0]:
            wrong.append(f"{name}: wrote something before leaving it to KiCad")
        # Without the check nothing is uncertain.
        ours = theirs[0], theirs[1], run(mine, folder, [], "b.step")[2] or theirs[2]
    wrong += [f"{name}: {w}: KiCad {a!r} | ours {b!r}" for w, a, b in zip(("stdout", "stderr", "exit"), theirs, ours) if a != b]
    if (folder / "k.step").exists() != (folder / "b.step").exists():
        wrong.append(f"{name}: only one wrote a file")
    elif (folder / "k.step").exists():
        d = solids_differ(measure(reader, folder / "b.step"), measure(reader, folder / "k.step"))
        wrong += [f"{name}: {d}"] if d else []
    return name, wrong, left, theirs


def missing_helper(mine, root):
    """A failed collision check must not publish a STEP file or report success."""
    env = dict(ENV, BACKPLANE_STEP2GLB=str(root / "absent-helper"), BLOOD_KICAD_NO_BRIDGE="1")
    env.pop("BLOOD_KICAD_BRIDGE", None)
    sample = ROOT / "examples/multiboard_sample/system.kicad_mbasm"
    output = root / "unchecked.step"
    for extra in ([], ["-o", str(output)]):
        r = subprocess.run([mine, "multiboard", "export-step", "--check-collisions", *extra, sample],
                           env=env, capture_output=True, text=True, timeout=100)
        assert r.returncode == 2 and "backplane-step2glb" in r.stderr and "BACKPLANE_STEP2GLB" in r.stderr, r
        assert not r.stdout and not output.exists(), r


def main():
    mine = str(Path(sys.argv[1]).resolve())
    project = next(p / DEMO for p in (ROOT / ".ref/Backplane_KiCad", ROOT.parents[1] / ".ref/Backplane_KiCad", Path(os.environ.get("KICAD_REF", "/nonexistent"))) if (p / DEMO).is_dir())
    names = sys.argv[2:] or list(ASSEMBLIES)
    with tempfile.TemporaryDirectory(prefix="mbstep-") as scratch:
        root = Path(scratch)
        missing_helper(mine, root)
        reader = root / "verify"
        subprocess.run([os.getenv("CXX", "c++"), "-std=c++17", "-isystem", os.getenv("OCCT_INCLUDE", "/usr/include/opencascade"), HERE.parent / "step/verify.cpp", "-o", reader,
                        "-lTKDESTEP", "-lTKXSBase", "-lTKTopAlgo", "-lTKBRep", "-lTKG3d", "-lTKMath", "-lTKernel"], check=True)
        make(project, root)
        bad = left = 0
        with cf.ThreadPoolExecutor(int(os.environ.get("P", 4))) as pool:
            for name, wrong, unsure, theirs in pool.map(lambda n: compare(mine, reader, root, n), names):
                bad += bool(wrong)
                left += unsure
                print("DIFF" if wrong else "same", name, "exit", theirs[2], "solid contacts", theirs[1].count("Assembly collision"), "(left to KiCad)" if unsure else "", flush=True)
                for w in wrong:
                    print("   ", w[:900])
    print(f"{len(names) - bad} of {len(names)} assemblies the same, {left} checks left to KiCad")
    return bool(bad)


if __name__ == "__main__":
    sys.exit(main())
