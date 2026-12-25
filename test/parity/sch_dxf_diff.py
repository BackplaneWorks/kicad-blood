#!/usr/bin/env python3
"""Compare schematic DXF filenames, layers and geometry with a companion-free CLI.

Usage: sch_dxf_diff.py BLOOD_CLI [FCC|FM1|QPP ...]
       sch_dxf_diff.py BLOOD_CLI SCHEMATIC.kicad_sch ...
       sch_dxf_diff.py BLOOD_CLI --all [-b ...]     every root schematic of KiCad's demos and tests, one line for each that differs
"""
from collections import Counter
from pathlib import Path
import os
import subprocess
import sys
import tempfile

ORACLE = os.environ.get("KICAD_CLI") or str(
    Path.home() / ".backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli")
ROOT = Path(os.environ.get("KICAD_BOARDS") or Path.home() / "Documents/kicad-boards")
BOARDS = {
    "FCC": "usb-test-board/usb-test-board",
    "FM1": "MVAVE_FM1/boards/fm1_main/fm1_main",
    "QPP": "Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler",
}


def records(path):
    with path.open() as f:
        item = []
        for key in f:
            code = int(key)
            val = next(f).strip()
            if code == 0 and item:
                yield item
                item = []
            item.append((code, val))
        if item:
            yield item


def drawing(path):
    result = Counter()
    handles = set()
    section = ""
    poly = None
    for rec in records(path):
        attrs = dict(rec)
        kind = attrs[0]
        if kind == "SECTION":
            section = attrs[2]
            if section == "HEADER":
                assert rec[rec.index((9, "$INSUNITS")) + 1] == (70, "4")
        elif kind == "ENDSEC":
            section = ""
        elif kind == "LAYER":
            result[("LAYER", attrs[2], attrs[62], attrs[6])] += 1
        elif section == "ENTITIES":
            assert attrs[5] not in handles
            handles.add(attrs[5])
            # Keep every DXF subclass marker, dash type, layer, width, bulge and
            # coordinate. Handles are local, drawing order follows the R-tree.
            key = tuple((k, round(float(v), 7) if 10 <= k <= 59 else v)
                        for k, v in rec if k not in (5, 330))
            if kind == "POLYLINE":
                assert poly is None
                poly = [attrs[5], key]
            elif poly:
                assert attrs[330] == poly[0]
                poly.append(key)
                if kind == "SEQEND":
                    result[tuple(poly[1:])] += 1
                    poly = None
            else:
                result[key] += 1
    assert poly is None
    return result


def compare(cli, board, flags):
    env = dict(os.environ)
    env.pop("BLOOD_KICAD_UNVERIFIED", None)
    env.pop("BLOOD_KICAD_BRIDGE", None)
    with tempfile.TemporaryDirectory() as root:
        dirs = [Path(root) / name for name in ("oracle", "blood")]
        for exe, out in zip((ORACLE, cli), dirs):
            subprocess.run([exe, "sch", "export", "dxf", *flags, "-o", str(out),
                            str(ROOT / (BOARDS[board] + ".kicad_sch"))],
                           check=True, env=env, stdout=subprocess.DEVNULL)
        expected, actual = [{f.name for f in out.glob("*.dxf")} for out in dirs]
        assert expected and expected == actual, (expected, actual)
        total = missed = extra = 0
        for name in sorted(expected):
            ref, got = (drawing(out / name) for out in dirs)
            total += ref.total()
            if got != ref and not (missed or extra):
                print(name, "missing", (ref-got).most_common(1), "extra", (got-ref).most_common(1))
            missed += (ref-got).total()
            extra += (got-ref).total()
        print(board, *flags, len(expected), "pages", total, "records", missed, "missing", extra, "extra")
        return not (missed or extra)


def one(cli, path, flags):
    env = {k: v for k, v in os.environ.items() if k != "BLOOD_KICAD_BRIDGE"}
    with tempfile.TemporaryDirectory() as root:
        dirs = [Path(root) / name for name in ("oracle", "blood")]
        ran = [subprocess.run([exe, "sch", "export", "dxf", *flags, "-o", str(out), str(path)], env=env, capture_output=True, text=True, timeout=300)
               for exe, out in zip((ORACLE, cli), dirs)]
        if ran[0].returncode != ran[1].returncode:
            return f"exit {ran[0].returncode} / {ran[1].returncode} {ran[1].stderr.strip()[:120]}"
        names = [{f.name for f in out.glob("*.dxf")} for out in dirs]
        if names[0] != names[1]:
            return f"files {sorted(names[0] ^ names[1])[:3]}"
        missed = extra = 0
        first = ""
        for name in sorted(names[0]):
            ref, got = (drawing(out / name) for out in dirs)
            missed += (ref - got).total()
            extra += (got - ref).total()
            if ref != got and not first:
                first = f"{name} {(ref - got).most_common(1)} / {(got - ref).most_common(1)}"
        return f"{missed} missing, {extra} extra: {first[:500]}" if first else ""


def everything(cli, flags):
    from concurrent.futures import ThreadPoolExecutor
    top = Path(subprocess.run(["git", "rev-parse", "--path-format=absolute", "--git-common-dir"], capture_output=True, text=True,
                              cwd=Path(__file__).parent).stdout.strip()).parent / ".ref/Backplane_KiCad"
    all_ = sorted(p.with_suffix(".kicad_sch") for d in ("demos", "qa/data") for p in (top / d).rglob("*.kicad_pro") if p.with_suffix(".kicad_sch").exists())
    bad = 0
    with ThreadPoolExecutor(int(os.environ.get("P", "3"))) as pool:
        for path, said in zip(all_, pool.map(lambda p: one(cli, p, flags), all_)):
            if said:
                bad += 1
                print(f"DIFF {path.relative_to(top)} {said}", flush=True)
    print(f"{'FAIL' if bad else 'PASS'}: {len(all_) - bad} of {len(all_)} schematics alike")
    return not bad


if __name__ == "__main__":
    if sys.argv[2:3] == ["--all"]:
        sys.exit(0 if everything(sys.argv[1], sys.argv[3:]) else 1)
    if sys.argv[2:] and all(a.endswith(".kicad_sch") for a in sys.argv[2:]):
        said = {(a, *f): one(sys.argv[1], a, f) for a in sys.argv[2:] for f in ([], ["--black-and-white"])}
        for path, why in said.items():
            print("DIFF" if why else "PASS", *path, why)
        sys.exit(1 if any(said.values()) else 0)
    results = [compare(sys.argv[1], board, flags)
               for board in sys.argv[2:] or BOARDS
               for flags in ([], ["-b", "-e", "--pages", "1"],
                             ["--pages", "1,3", "--exclude-drawing-sheet"],
                             ["--black-and-white"])]
    sys.exit(0 if all(results) else 1)
