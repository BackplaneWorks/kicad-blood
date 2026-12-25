#!/usr/bin/env python3
"""Check ordered OrCAD PCB II output against KiCad, ignoring the creation date."""
from pathlib import Path
import os
import re
import subprocess
import sys
import tempfile

ROOT = Path(os.getenv("KICAD_BOARDS", Path.home() / "Documents/kicad-boards"))
ORACLE = os.getenv("KICAD_CLI", Path.home() / ".backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli")
PROJECTS = (
    "usb-test-board/usb-test-board",
    "MVAVE_FM1/boards/fm1_main/fm1_main",
    "Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler",
)


def run(exe, schematic, cwd, mode):
    cwd.mkdir()
    output = cwd / (schematic.stem + ".net")
    args = []
    if mode == "file":
        output = cwd / "explicit.net"
        args = ["-o", output]
    elif mode == "dir":
        output = cwd / "nested" / output.name
        args = ["-o", "nested/"]
    env = dict(os.environ)
    env.pop("BLOOD_KICAD_BRIDGE", None)
    subprocess.run([exe, "sch", "export", "netlist", "--format", "orcadpcb2",
                    *args, schematic], check=True, env=env, cwd=cwd)
    lines = output.read_bytes().splitlines(keepends=True)
    assert re.fullmatch(rb"\( \{ EESchema Netlist Version 1\.1 created  \d{4}-\d\d-\d\dT\d\d:\d\d:\d\d \}\n", lines[0])
    return lines[1:]


def compare(cli, schematic, mode):
    with tempfile.TemporaryDirectory() as tmp:
        a = run(ORACLE, schematic, Path(tmp) / "oracle", mode)
        b = run(cli, schematic, Path(tmp) / "native", mode)
    print(schematic.stem, mode, len(a), len(b), "lines,", sum(x.startswith(b"  ( ") for x in a), "pins")
    if a != b:
        for n, (left, right) in enumerate(zip(a, b), 2):
            if left != right:
                print(n, left, right)
                break
        return False
    return True


if __name__ == "__main__":
    checks = [compare(Path(sys.argv[1]).resolve(), (ROOT / (p + ".kicad_sch")).resolve(), mode)
              for p in PROJECTS for mode in ("file", "dir", "default")]
    sys.exit(0 if all(checks) else 1)
