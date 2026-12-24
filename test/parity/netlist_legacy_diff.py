#!/usr/bin/env python3
"""Compare full CADSTAR and PADS output, including whitespace and order."""
from pathlib import Path
import os
import re
import subprocess
import sys
import tempfile

from netlist_orcad_diff import ORACLE, PROJECTS, ROOT


def export(exe, path, fmt, out):
    env = dict(os.environ)
    env.pop("BLOOD_KICAD_BRIDGE", None)
    subprocess.run([exe, "sch", "export", "netlist", "--format", fmt, path],
                   check=True, cwd=out, env=env)
    data = (out / (path.stem + (".asc" if fmt == "pads" else ".frp"))).read_bytes()
    if fmt == "cadstar":
        data, count = re.subn(rb"(?m)^\.TIM \d{4}-\d\d-\d\dT\d\d:\d\d:\d\d$", b".TIM", data)
        assert count == 1
    return data


def check(cli, path, fmt):
    with tempfile.TemporaryDirectory() as a, tempfile.TemporaryDirectory() as b:
        ref = export(ORACLE, path, fmt, Path(a))
        got = export(cli, path, fmt, Path(b))
    print(path.stem, fmt, len(ref), len(got), "bytes", ref == got)
    if got != ref:
        for n, (x, y) in enumerate(zip(ref.splitlines(True), got.splitlines(True)), 1):
            if x != y:
                print(n, x, y)
                break
    return got == ref


if __name__ == "__main__":
    checks = [check(Path(sys.argv[1]).resolve(), (ROOT / (p + ".kicad_sch")).resolve(), fmt)
              for p in PROJECTS for fmt in ("pads", "cadstar")]
    sys.exit(0 if all(checks) else 1)
