"""Exercise the IPC-2581 export hold separately from opt-in geometry checks."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET

from interchange_diff import BOARDS, ORACLE, export


def check(cli, board):
    with tempfile.TemporaryDirectory(dir=os.getenv("BP_TMP")) as work:
        root = Path(work)
        existing = root / "existing.zip"
        existing.write_bytes(b"keep")
        env = {k: v for k, v in os.environ.items() if not k.startswith("BLOOD_KICAD")}
        count = 0
        for bridge in (None, ORACLE):
            if bridge:
                env["BLOOD_KICAD_BRIDGE"] = bridge
            for value in (None, "", "0", "true", "01"):
                case = env.copy()
                if value is not None:
                    case["BLOOD_KICAD_UNVERIFIED"] = value
                for args in (["-o", "absent.xml"], ["--compress", "-o", existing],
                             ["--version", "B", "--output", "fallback.xml"], []):
                    result = subprocess.run([cli, "pcb", "export", "ipc2581", *args, board],
                                            env=case, cwd=root, capture_output=True)
                    assert result.returncode == 2, (case.get("BLOOD_KICAD_UNVERIFIED"), args, result)
                    assert b"BLOOD_KICAD_UNVERIFIED=1" in result.stderr, result
                    assert list(root.iterdir()) == [existing] and existing.read_bytes() == b"keep"
                    count += 1
        allowed = root / "test.xml"
        export(cli, "ipc2581", board, allowed)
        assert ET.parse(allowed).getroot().tag.split("}")[-1] == "IPC-2581"
        print(f"{count} refusals with no file changes, explicit opt-in produced IPC-2581")


if __name__ == "__main__":
    check(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve() if len(sys.argv) > 2 else BOARDS[1])
