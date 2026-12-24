"""Verify default native IPC-2581C export works without BLOOD_KICAD_UNVERIFIED."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET

from interchange_diff import BOARDS


def check(cli, board):
    with tempfile.TemporaryDirectory(dir=os.getenv("BP_TMP")) as work:
        root = Path(work)
        env = {k: v for k, v in os.environ.items() if not k.startswith("BLOOD_KICAD")}
        out = root / "test.xml"
        subprocess.run([cli, "pcb", "export", "ipc2581", "-o", out, board],
                       env=env, cwd=root, check=True)
        assert ET.parse(out).getroot().tag.split("}")[-1] == "IPC-2581"
        print("default native pcb export ipc2581 produced valid IPC-2581 without opt-in env")


if __name__ == "__main__":
    check(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve() if len(sys.argv) > 2 else BOARDS[1])
