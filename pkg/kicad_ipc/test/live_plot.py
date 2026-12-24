"""Compare board plots through the live IPC socket with native CLI exports.
Usage: live_plot.py SERVER CLI BOARD.kicad_pcb ...
"""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import zlib

from kipc import ld, one
from zone_test import session


def streams(pdf, armored):
    assert pdf.startswith(b"%PDF-")
    xref = int(pdf.rsplit(b"startxref", 1)[1].split()[0])
    assert pdf[xref:].startswith(b"xref")
    lines = pdf[xref:].splitlines()
    for i, line in enumerate(lines[3:2 + int(lines[1].split()[1])], 1):
        assert pdf[int(line[:10]):].startswith(f"{i} 0 obj".encode())
    result = []
    for block in re.findall(rb"\nstream\n(.*?)\nendstream", pdf, re.S):
        if armored:
            assert block.endswith(b">")
            block = bytes.fromhex(block[:-1].decode())
        result.append(zlib.decompress(block))
    assert result
    return result


def compare(server, cli, board):
    layers = ["F.Mask", "F.Paste"]
    with session([server], board) as (client, _, path):
        for fmt, flags in (("svg", ["--exclude-drawing-sheet"]), ("pdf", ["--mode-single", "--no-property-popups"])):
            req = json.dumps(dict(format=fmt, layers=layers))
            status, msg, _, data = client.send("kiapi.backplane.v2.Export", ld(1, req))
            assert status == "AS_OK", msg
            file, = json.loads(one(data, 1))["files"]
            actual = file["contents"].encode()
            out = Path(path).with_suffix("." + fmt)
            assert file["name"] == out.name
            subprocess.run([cli, "pcb", "export", fmt, *flags, "-l", ",".join(layers), "-o", out, path],
                           env={k: v for k, v in os.environ.items() if k != "BLOOD_KICAD_BRIDGE"}, check=True)
            expected = out.read_bytes()
            if fmt == "pdf":
                assert b"/ASCIIHexDecode" in actual and b"/ASCIIHexDecode" not in expected
                assert streams(actual, True) == streams(expected, False)
            else:
                assert re.sub(rb" date [^ ]+ ", b" ", actual) == re.sub(rb" date [^ ]+ ", b" ", expected)
            print(out.name, len(actual), "bytes, matches")


if __name__ == "__main__":
    for fixture in sys.argv[3:]:
        compare(sys.argv[1], sys.argv[2], fixture)
