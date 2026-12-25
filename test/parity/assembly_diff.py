#!/usr/bin/env python3
"""`kicad-cli pcb assembly` against KiCad: its demo manifests and others made here.

    assembly_diff.py BLOOD_CLI [NAME ...]

Boards, a STEP part, nested manifests, mates of both kinds, clearances and manifests that are refused. What is printed, the
exit codes and every solid of the STEP files are compared. Needs what multiboard_step.py needs.
"""
import concurrent.futures as cf, json, os, re, shutil, subprocess, sys, tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parents[1] / "pkg/pcbnew")]
from multiboard_diff import ENV, ORACLE, ROOT
from multiboard_step import BRIDGE, solids_differ
from step_assembly import measure

UP, SIDE = [0, 0, 1], [1, 0, 0]


def part(id, source, kind="board", at=(0, 0, 0), turn=(0, 0, 0), **more):
    return {"id": id, "source": source, "kind": kind, "transform": {"translation": list(at), "rotation": list(turn)}, **more}


def mate(id, first, second, a=(0, 0, 0), b=(0, 0, 0), **more):
    return {"id": id, "first_instance": first, "second_instance": second, "first": list(a), "second": list(b), **more}


def whole(*instances, mates=(), **more):
    return {"schema": 1, "name": "made", "instances": list(instances), "mates": list(mates), **more}


def manifests():
    """name: manifest. Those that others use come with a name that starts with `in-`."""
    p, s, b = "power/power_io_board.kicad_pcb", "sensor/sensor_mezzanine.kicad_pcb", "block.step"
    two = lambda gap, **more: whole(part("a", p), part("b", s, at=(0, 0, 40)), mates=[mate("m", "a", "b", b=(0, 0, -30), clearance_mm=gap, **more)])
    out = {
        "in-pair": whole(part("low", p), part("high", s, at=(5, 5, 30), turn=(0, 0, 30))),
        "in-deep": whole(part("pair", "in-pair.json", "assembly", (1, 2, 3), (10, 20, 30)), part("block", b, "part", (0, 0, 80))),
        "in-loop": whole(part("again", "in-loop.json", "assembly")), "in-loop-b": whole(part("a", "in-loop-c.json", "assembly")), "in-loop-c": whole(part("b", "in-loop-b.json", "assembly")),
        "in-bad": whole(part("a", p), part("a", s)),
        "one": whole(part("a", p)), "one-part": whole(part("a", b, "part")), "apart": whole(part("a", p), part("b", s, at=(0, 0, 30))), "inside": whole(part("a", p), part("b", s, at=(3, 3, 1))),
        "turned": whole(part("a", p, turn=(90, 0, 0)), part("b", s, at=(100, 0, 0), turn=(30, 40, 50)), part("c", b, "part", (0, 100, 0), (0, 90, 0))),
        "nested": whole(part("x", "in-deep.json", "assembly", (0, 0, 10), (0, 0, 90)), part("y", "in-deep.json", "assembly", (300, 0, 0))),
        "point": two(0), "clear": two(1), "axis": whole(part("a", p), part("b", s), mates=[mate("m", "a", "b", (0, 0, 60), type="axis", first_axis=UP, second_axis=SIDE)]),
        "opposing": whole(part("a", p), part("b", s), mates=[mate("m", "a", "b", (0, 0, 60), type="axis", opposing=True)]),
        "chain": whole(part("a", p), part("b", s), part("c", b, "part"), mates=[mate("n", "b", "c", (0, 0, 40), type="axis", first_axis=SIDE), mate("m", "a", "b", (0, 0, 60), turn=1)]),
        "nested-clear": whole(part("x", "in-pair.json", "assembly"), part("y", b, "part"), mates=[mate("m", "x", "y", (0, 0, 80), clearance_mm=2)]),
        "loop": whole(part("x", "in-loop.json", "assembly")), "loop-two": whole(part("x", "in-loop-b.json", "assembly")), "nested-bad": whole(part("x", "in-bad.json", "assembly")),
        "gone": whole(part("a", p), part("b", "gone.kicad_pcb")), "gone-nested": whole(part("a", "gone.json", "assembly")), "gone-two": whole(part("b", "gone.step", "part"), part("c", "sub/../gone.kicad_pcb")),
        "empty": whole(), "no-lists": {"schema": 1}, "nothing": {}, "schema": {"schema": 2}, "a-list": [], "anchor": whole(part("a", p), anchor="z"), "anchored": whole(part("a", p), part("b", s), anchor="b", mates=[mate("m", "a", "b")]),
        "same-id": whole(part("a", p), part("a", s)), "no-id": whole(part("", p)), "no-source": whole(part("a", "")), "kind": whole(part("a", p, "board2")), "two-mates": whole(part("a", p), part("b", s), mates=[mate("m", "a", "b"), mate("n", "a", "b")]),
        "ring": whole(part("a", p), part("b", s), mates=[mate("m", "a", "b"), mate("n", "b", "a")]), "self": whole(part("a", p), mates=[mate("m", "a", "a")]), "stranger": whole(part("a", p), mates=[mate("m", "a", "q")]),
        "mate-type": whole(part("a", p), part("b", s), mates=[mate("m", "a", "b", type="glue")]), "zero-axis": whole(part("a", p), part("b", s), mates=[mate("m", "a", "b", type="axis", first_axis=[0, 0, 0])]),
        "minus": two(-1), "pins": whole(part("a", p, connector_pins={"1": ""})), "bounds": whole(part("a", p, bounds={"minimum": [5, 0, 0], "maximum": [1, 1, 1]})), "short": whole({**part("a", p), "transform": {"translation": [1, 2]}}),
    }
    for i in range(1, 36):
        out[f"in-far-{i}"] = whole(part("n", f"in-far-{i + 1}.json", "assembly")) if i < 35 else whole(part("n", p))
    return {**out, "deep-32": whole(part("n", "in-far-4.json", "assembly")), "too-deep": whole(part("n", "in-far-1.json", "assembly"))}


def run(cli, folder, args):
    r = subprocess.run([cli, "pcb", "assembly", *args], cwd=folder, capture_output=True, text=True, env=ENV, timeout=100)
    # OpenCASCADE prints its own statistics, in green, when no board was loaded before it writes. They are not KiCad's.
    return re.sub(r"\x1b\[32;1m.*?\x1b\[0m\n", "", r.stdout, flags=re.S), r.stderr, r.returncode


def compare(mine, reader, folder, name, path):
    wrong, left = [], []
    k, b = folder / f"{name}-k.step", folder / f"{name}-b.step"
    for args in (["--check", path], [path], ["-o", None, path]):
        theirs, ours = (run(cli, folder, [out if a is None else a for a in args]) for cli, out in ((ORACLE, str(k)), (mine, str(b))))
        if ours[2] == BRIDGE and not ours[0]:
            left.append("check" if "--check" in args else "export")
            continue
        wrong += [f"{w} of {args[0]}: KiCad {x!r} | ours {y!r}" for w, x, y in zip(("stdout", "stderr", "exit"), theirs, ours) if x != y]
    if "export" not in left:
        if k.exists() != b.exists():
            wrong.append("only one wrote a file")
        elif k.exists():
            d = solids_differ(measure(reader, b), measure(reader, k))
            wrong += [d] if d else []
    return wrong, left, theirs[2]


def main():
    ref = next(p for p in (ROOT / ".ref/Backplane_KiCad", ROOT.parents[1] / ".ref/Backplane_KiCad", Path(os.environ.get("KICAD_REF", "/nonexistent"))) if (p / "demos").is_dir())
    mine = str(Path(sys.argv[1]).resolve())
    with tempfile.TemporaryDirectory(prefix="asm-") as scratch:
        root = Path(scratch)
        reader = root / "verify"
        subprocess.run([os.getenv("CXX", "c++"), "-std=c++17", "-isystem", os.getenv("OCCT_INCLUDE", "/usr/include/opencascade"), HERE.parent / "step/verify.cpp", "-o", reader,
                        "-lTKDESTEP", "-lTKXSBase", "-lTKTopAlgo", "-lTKBRep", "-lTKG3d", "-lTKMath", "-lTKernel"], check=True)
        made = root / "made"
        shutil.copytree(ref / "demos/multiboard-mezzanine/power_io_board", made / "power")
        shutil.copytree(ref / "demos/multiboard-mezzanine/sensor_mezzanine", made / "sensor")
        shutil.copy(ref / "demos/backplane-assembly/mechanical-block.step", made / "block.step")
        todo = {}
        for name, m in manifests().items():
            (made / f"{name}.json").write_text(json.dumps(m))
            if not name.startswith("in-"):
                todo[name] = f"{name}.json"
        (made / "broken.json").write_text("{")
        todo |= {"broken": "broken.json", "no-file": "nowhere.json", "a-folder": "power"}
        todo |= {"demo " + f.name.split(".")[0]: str(f) for f in sorted((ref / "demos/backplane-assembly").glob("*.json"))}
        names = sys.argv[2:] or list(todo)
        bad = uncertain = 0
        with cf.ThreadPoolExecutor(int(os.environ.get("P", 4))) as pool:
            for name, (wrong, left, code) in zip(names, pool.map(lambda n: compare(mine, reader, made, n, todo[n]), names)):
                bad += bool(wrong)
                uncertain += len(left)
                print("DIFF" if wrong else "same", name, "exit", code, f"(left to KiCad: {', '.join(left)})" if left else "", flush=True)
                for w in wrong:
                    print("   ", w[:700])
    print(f"{len(names) - bad} of {len(names)} manifests the same, {uncertain} runs left to KiCad")
    return bool(bad)


if __name__ == "__main__":
    sys.exit(main())
