#!/usr/bin/env python3
"""Compare positive Gerber plots from the two CLIs in integer nanometres.

This checks primitive equivalence, stricter than raster equivalence. A custom
aperture replaced by several overlapping flashes is reported as a difference.
Track active X2 object attributes on each primitive, including regions.
Compare file function, polarity, project ID and coordinate origin separately.
"""
import argparse
import json
from collections import Counter
from decimal import Decimal
import os
from pathlib import Path
import re
import subprocess
import tempfile

from compare_parity import BOARDS, ORACLE_CLI

COORD = re.compile(r'X(-?\d+)Y(-?\d+)(?:I(-?\d+)J(-?\d+))?D0([123])\*')
ADD = re.compile(r'%ADD(\d+)(\w+)(?:,(.+))?\*%')


def aperture(kind, params, macros):
    values = tuple(Decimal(v) for v in (params or "").split("X") if v)
    if kind == "RoundRect":
        if len(values) != 10 or values[-1] != 0 or kind not in macros:
            raise ValueError("unexpected rounded aperture")
        return kind, values[0], tuple(sorted(zip(values[1:9:2], values[2:9:2])))
    if kind in ("C", "O", "R", "P"):
        return kind, values
    if kind.startswith("FreePoly"):
        fields = macros[kind].split(",")
        assert fields[:2] == ["4", "1"]
        data = [int(Decimal(x)*1000000) for x in fields[3:-1]]
        points = list(zip(data[::2], data[1::2], strict=True))
        assert len(points) == int(fields[2]) + 1 and points[0] == points[-1]
        # Only orthogonal rotations occur in this corpus.
        angle = values[0] if fields[-1] == "$1" else Decimal(fields[-1])
        assert angle % 90 == 0
        for _ in range(int(angle / 90) % 4):
            points = [(-y, x) for x, y in points]
        edges = [tuple(sorted((a,b))) for a,b in zip(points,points[1:]) if a != b]
        return "polygon", tuple(sorted(edges))
    return "macro", macros[kind], values


def parse(path):
    text = path.read_text()
    assert ("%FSLAX46Y46*%" in text or "%FSLAX45Y45*%" in text) and "%MOMM*%" in text
    assert text.strip().endswith("M02*")
    macros = {}
    def collect(m):
        macros[m[1]] = m[2].replace("\n", "")
        return ""
    text = re.sub(r'%AM(\w+)\*(.*?)\*%', collect, text, flags=re.S)
    result = {name: Counter() for name in ("attributes", "flashes", "strokes", "regions")}
    definitions = {}
    objects = {}
    tool = point = region = function = None
    mode = "G01*"
    for line in text.splitlines():
        if line.startswith(("%TF.FileFunction,", "%TF.FilePolarity,", "%TF.ProjectId,", "%TF.SameCoordinates,")):
            result["attributes"][line] += 1
        elif m := ADD.fullmatch(line):
            definitions[m[1]] = (function, aperture(m[2], m[3], macros))
        elif line.startswith("%TA.AperFunction,"):
            function = line
        elif line.startswith("%TO."):
            key, value = line[4:-2].split(",", 1)
            objects[key] = value
        elif line.startswith("%TD.") and line != "%TD.AperFunction*%":
            objects.pop(line[4:-2], None)
        elif line in ("%TD*%", "%TD.AperFunction*%"):
            if line == "%TD*%":
                objects.clear()
            function = None
        elif line.startswith("D") and line.endswith("*"):
            tool = definitions[line[1:-1]]
        elif line in ("G01*", "G02*", "G03*"):
            mode = line
        elif line == "G36*":
            assert region is None
            region = []
        elif line == "G37*":
            assert region and len(region) >= 3
            result["regions"][tuple(sorted(objects.items())), function, tuple(sorted(region))] += 1
            region = None
        elif m := COORD.fullmatch(line):
            dest = int(m[1]), int(m[2])
            if m[5] == "3":
                assert region is None and tool
                result["flashes"][tuple(sorted(objects.items())), dest, tool] += 1
            elif m[5] == "1":
                assert point is not None
                if mode == "G01*":
                    assert m[3] is None
                    edge = ("line", min(point, dest), max(point, dest))
                else:
                    center = point[0] + int(m[3]), point[1] + int(m[4])
                    a, b = (point, dest) if mode == "G03*" else (dest, point)
                    edge = ("arc", a, b, center)
                if region is None:
                    assert tool
                    result["strokes"][tuple(sorted(objects.items())), edge, tool] += 1
                elif point != dest or mode != "G01*":
                    region.append(edge)
            point = dest
        elif line not in ("", "G75*", "M02*", "%LPD*%", "%MOMM*%", "%FSLAX46Y46*%", "%FSLAX45Y45*%") and not line.startswith(
                ("G04 ", "%TF.", "%TA.", "%TO.", "%TD")):
            raise ValueError(f"{path}: unhandled command {line[:100]}")
    assert region is None and result["attributes"]
    return result


def compare(expected, actual, verbose):
    ref, got = parse(expected), parse(actual)
    ok = True
    for key, items in ref.items():
        missing = items - got[key]
        extra = got[key] - items
        print(f"{expected.name:42} {key:12} {sum(items.values()):6} reference  "
              f"{sum(missing.values()):5} missing  {sum(extra.values()):5} extra")
        if missing or extra:
            ok = False
            if verbose:
                for diff in (missing, extra):
                    for item in list(diff)[:2]:
                        print("   ", str(item)[:140])
    return ok


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("cli", type=Path)
    ap.add_argument("--oracle", default=ORACLE_CLI)
    ap.add_argument("--layers", help="default: all copper, mask, paste, silkscreen and Edge.Cuts")
    ap.add_argument("--board", type=Path, action="append")
    ap.add_argument("--precision", choices=["5", "6"])
    ap.add_argument("--use-drill-file-origin", action="store_true")
    ap.add_argument("--common-layers")
    ap.add_argument("--board-plot-params", action="store_true")
    ap.add_argument("--verbose", action="store_true")
    args = ap.parse_args()
    env = os.environ.copy()
    env.pop("BLOOD_KICAD_BRIDGE", None)
    flags = ["--precision", args.precision] if args.precision else []
    if args.common_layers:
        flags.extend(["--common-layers", args.common_layers])
    if args.use_drill_file_origin:
        flags.append("--use-drill-file-origin")
    ok = True
    for board in args.board or [Path(p) for _, p, _ in BOARDS]:
        inner = sorted(set(re.findall(r'\(\d+\s+"(In\d+\.Cu)"', board.read_text())))
        layers = args.layers or ",".join(["F.Cu", *inner, "B.Cu", "F.Mask", "B.Mask",
                                          "F.Paste", "B.Paste", "F.Silkscreen", "B.Silkscreen", "Edge.Cuts"])
        scratch = Path(os.getenv("BP_TMP", Path.home()/".cache/bp-tmp"))
        scratch.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=scratch) as tmp:
            ref, got = Path(tmp)/"ref", Path(tmp)/"got"
            for exe, out in ((args.oracle, ref), (args.cli.resolve(), got)):
                out.mkdir()
                selection = ["--board-plot-params"] if args.board_plot_params else ["--no-protel-ext", "-l", layers]
                subprocess.run([exe, "pcb", "export", "gerbers", *selection, *flags,
                                "-o", str(out), board],
                               env=env, check=True, stdout=subprocess.DEVNULL)
            job = board.stem + "-job.gbrjob"
            # Creation time and generator identity are producer-specific.
            # FilesAttributes is a manifest indexed by output path. In contrast,
            # MaterialStackup order is physical and must be preserved.
            jobs = [json.loads((out/job).read_text()) for out in (ref, got)]
            for data in jobs:
                del data["Header"]
                data["FilesAttributes"].sort(key=lambda row: row["Path"])
            for key in jobs[0].keys() | jobs[1].keys():
                if jobs[0].get(key) != jobs[1].get(key):
                    print(f"{job}: {key} mismatch")
                    if args.verbose:
                        print("  expected", jobs[0].get(key))
                        print("  actual  ", jobs[1].get(key))
                    ok = False
            plots = sorted(p.name for p in ref.iterdir() if p.name != job)
            actual = sorted(p.name for p in got.iterdir() if p.name != job)
            assert plots and plots == actual, (plots, actual)
            for name in plots:
                digits = args.precision or "6"
                if args.board_plot_params:
                    digits = re.search(r"%FSLAX4([56])Y4", (ref/name).read_text())[1]
                for plot in [ref/name, got/name]:
                    assert f"%FSLAX4{digits}Y4{digits}*%" in plot.read_text(), plot
                ok &= compare(ref/name, got/name, args.verbose)
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
