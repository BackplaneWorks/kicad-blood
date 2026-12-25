"""Compare IGES board models via both STEP IPC paths. Requires Open CASCADE.
Usage: python3 iges_assembly.py SERVER KICAD_DEMOS
"""
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
from unittest.mock import patch

from assembly import BP, call
from flex_assembly import solids, varint, whole
from oracle_diff import C, RUNTIME, Side, ld, one
from iges_models import reader_in, writer_in


def export(side, assembly, folded):
    out = Path(side.dir) / f"{assembly}-{folded}.step"
    if assembly:
        model = {"schema": 1, "instances": [{"id": "demo", "source": side.path, "folded": folded}]}
        data = call(side, "ExportAssemblyStep", model, ld(3, str(out)))
        assert one(data, 1) == 1, (side.tag, data[:300])
    else:
        settings = ld(1, b"\x08\x03" + ld(4, side.file)) + ld(2, str(out))
        flags = b"".join(varint(n << 3) + b"\x01" for n in (3, 8, 13, 14, 15, 19, 20))
        reply = side.ask(BP + "RunBoardStructureExport3D",
                         ld(1, ld(1, settings) + flags) + (b"\x10\x01" if folded else b""))
        assert reply[0] == "AS_OK" and out.exists(), (side.tag, reply)
    return out


def run(server, demos, root):
    board = demos / "backplane-structure/two-bend-u-fold.kicad_pcb"
    block = demos / "backplane-assembly/mechanical-block.step"
    reader = reader_in(root)
    iges = root / "block.igs"
    subprocess.run([writer_in(root), block, iges, "1"], check=True, capture_output=True)
    # Keep the original PCB. Readers identify the IGES data by its header.
    names = re.findall(r'\(model "\$\{KICAD10_3DMODEL_DIR\}/([^"]+)"', board.read_text())
    assert len(names) == 10
    for name in set(names):
        target = root / "models" / name
        assert target.resolve().is_relative_to(root / "models")
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy(iges, target)
    expected = whole(solids(reader, block))[0]
    results = {}
    for tag, argv in [("ref", [RUNTIME + "/bin/kicad-cli", "api-server"]), ("ours", [server])]:
        with patch.dict(os.environ, KICAD10_3DMODEL_DIR=str(root / "models")):
            side = Side(tag, argv, str(root), str(board))
        try:
            shutil.copy(f"{board}.backplane.json", f"{side.path}.backplane.json")
            assert side.ask(C + "OpenDocument", b"\x08\x03" + ld(2, side.path))[0] == "AS_OK"
            for assembly in (False, True):
                for folded in (False, True):
                    rows = solids(reader, export(side, assembly, folded))
                    boxes = sorted(r[1:] for r in rows if abs(abs(r[0]) - expected) < 1e-4)
                    assert len(boxes) == len(names), (tag, assembly, folded, [r[0] for r in rows])
                    results[tag, assembly, folded] = boxes
        finally:
            side.close()
    for assembly in (False, True):
        for folded in (False, True):
            left = results["ref", assembly, folded]
            right = results["ours", assembly, folded].copy()
            for box in left:
                def distance(other):
                    return max(abs(a - b) for a, b in zip(box, other))
                closest = min(right, key=distance)
                assert distance(closest) < 1e-4, (assembly, folded, box, closest)
                right.remove(closest)
            print("assembly" if assembly else "job", "folded" if folded else "flat", len(left), "IGES solids match")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder:
        run(sys.argv[1], Path(sys.argv[2]), Path(folder))
