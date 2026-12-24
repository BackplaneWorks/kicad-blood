#!/usr/bin/env python3
"""Compare compressed IPC-2581C exports. Pass BLOOD_CLI followed by optional board paths."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile

from interchange_diff import BOARDS, ORACLE, ipc2581, leftovers


def archive(cli, folder, board, precision):
    folder.mkdir()
    dest = folder / "package.rev.B.zip"
    args = [cli, "pcb", "export", "ipc2581", "--compress", "--version", "C",
            "--data-set", "userdef", "--net-names", "include", "--ref-des", "include",
            "--units", "mm", "--precision", str(precision), "--bom-rev", "A&B",
            "-o", dest, board]
    env = {k: v for k, v in os.environ.items() if not k.startswith("BLOOD_KICAD")}
    subprocess.run(args, check=True, env=env)
    with zipfile.ZipFile(dest) as z:
        assert z.namelist() == ["package.rev.B.xml"], z.namelist()
        member, = z.infolist()
        assert member.compress_type == zipfile.ZIP_DEFLATED
        with z.open(member) as data:
            content = data.read()  # verifies CRC
        assert b'revision="A&amp;B"' in content
        xml = folder / member.filename
        xml.write_bytes(content)
    return ipc2581(xml)


def check(cli, board, precision):
    with tempfile.TemporaryDirectory(dir=os.environ.get("BP_TMP")) as tmp:
        want = archive(ORACLE, Path(tmp, "oracle"), board, precision)
        have = archive(cli, Path(tmp, "native"), board, precision)
    errors = {}
    for key in sorted(want.keys() | have.keys()):
        missing, extra, *_ = leftovers(want[key], have[key])
        if missing or extra:
            errors[key] = missing, extra
    print(board.stem, precision, errors or "pass", flush=True)
    return not errors


if __name__ == "__main__":
    boards = list(map(Path, sys.argv[2:])) or BOARDS
    sys.exit(not all([check(sys.argv[1], b, n) for b in boards for n in (4, 6)]))
