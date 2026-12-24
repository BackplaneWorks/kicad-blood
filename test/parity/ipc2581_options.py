#!/usr/bin/env python3
"""Compare compressed IPC-2581C exports. Pass BLOOD_CLI followed by optional board paths."""
import os
import re
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile

from interchange_diff import BOARDS, ORACLE, ipc2581, leftovers


def archive(cli, folder, board, precision, units, names="include", refs="include"):
    folder.mkdir()
    dest = folder / "package.rev.B.zip"
    args = [cli, "pcb", "export", "ipc2581", "--compress", "--version", "C",
            "--data-set", "userdef", "--net-names", names, "--ref-des", refs,
            "--units", units, "--precision", str(precision), "--bom-rev", "A&B",
            "-o", dest, board]
    env = {k: v for k, v in os.environ.items() if not k.startswith("BLOOD_KICAD")}
    if cli != ORACLE:
        env["BLOOD_KICAD_UNVERIFIED"] = "1"
    subprocess.run(args, check=True, env=env)
    with zipfile.ZipFile(dest) as z:
        assert z.namelist() == ["package.rev.B.xml"], z.namelist()
        member, = z.infolist()
        assert member.compress_type == zipfile.ZIP_DEFLATED
        with z.open(member) as data:
            content = data.read()  # verifies CRC
        assert b'revision="A&amp;B"' in content
        label = b"INCH" if units == "in" else b"MILLIMETER"
        for tag in (b"CadHeader", b"DictionaryLineDesc", b"DictionaryStandard", b"DictionaryUser"):
            assert b'<' + tag + b' units="' + label + b'"' in content, tag
        packages = set(re.findall(rb'<Package name="([^"]*)"', content))
        assert set(re.findall(rb' packageRef="([^"]*)"', content)) <= packages
        if refs == "omit":
            assert b' componentRef="' not in content and b' refDes="' not in content
            aliases = re.findall(rb'<RefDes name="([^"]*)"', content)
            assert len(set(aliases)) == len(aliases)
            assert all(re.fullmatch(rb"CMP_[1-9][0-9]*", alias) for alias in aliases)
        if names == "anonymize":
            for attr in re.findall(rb' net="([^"]*)"', content):
                assert re.fullmatch(rb"NET_[1-9][0-9]*", attr), attr
        xml = folder / member.filename
        xml.write_bytes(content)
    return ipc2581(xml)


def check(cli, board, precision, units, names="include", refs="include"):
    with tempfile.TemporaryDirectory(dir=os.environ.get("BP_TMP")) as tmp:
        want = archive(ORACLE, Path(tmp, "oracle"), board, precision, units, names, refs)
        have = archive(cli, Path(tmp, "native"), board, precision, units, names, refs)
    errors = {}
    for key in sorted(want.keys() | have.keys()):
        missing, extra, *_ = leftovers(want[key], have[key])
        if missing or extra:
            errors[key] = missing, extra
    print(board.stem, units, precision, names, refs, errors or "pass", flush=True)
    return not errors


if __name__ == "__main__":
    boards = list(map(Path, sys.argv[2:])) or BOARDS
    cases = [(n, u, "include") for u in ("mm", "in") for n in (4, 6)]
    cases.append((6, "mm", "anonymize"))
    cases.append((6, "mm", "include", "omit"))
    sys.exit(not all([check(sys.argv[1], b, *case) for b in boards for case in cases]))
