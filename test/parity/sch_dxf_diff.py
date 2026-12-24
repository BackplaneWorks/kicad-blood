#!/usr/bin/env python3
"""Compare schematic DXF filenames, layers and geometry with a companion-free CLI.

Usage: sch_dxf_diff.py BLOOD_CLI [FCC|FM1|QPP ...]
"""
from collections import Counter
from pathlib import Path
import os
import subprocess
import sys
import tempfile

ORACLE = os.environ.get("KICAD_CLI") or str(
    Path.home() / ".backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli")
ROOT = Path(os.environ.get("KICAD_BOARDS") or Path.home() / "Documents/i2cjak")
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
    assert poly is None and handles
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


if __name__ == "__main__":
    results = [compare(sys.argv[1], board, flags)
               for board in sys.argv[2:] or BOARDS
               for flags in ([], ["-b", "-e", "--pages", "1"],
                             ["--pages", "1,3", "--exclude-drawing-sheet"],
                             ["--black-and-white"])]
    sys.exit(0 if all(results) else 1)
