"""Compare folded and flat flex boards in an assembly with KiCad's api-server.

usage: flex_assembly.py SERVER READER BOARD.kicad_pcb...

READER is a build of `test/step/verify.cpp`. KiCad leaves slivers out of bent strips, so each
board's volume is held to 0.2 percent and its box to 0.1 micrometres. Models are taken out of
the boards first, since our server does not place them in assemblies yet."""
import json
import math
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

from assembly import BP, call
from oracle_diff import C, RUNTIME, Side, ld, one


def varint(n):
    out = b""
    while n > 127:
        out += bytes([n & 127 | 128])
        n >>= 7
    return out + bytes([n])


def solids(reader, path):
    text = subprocess.run([reader, "--solids", str(path)], capture_output=True, text=True, check=True).stdout
    return [[float(x) for x in line.split()[1:]] for line in text.splitlines() if line.startswith("SOLID")]


def whole(rows):
    return (sum(abs(r[0]) for r in rows),
            [min(r[1 + j] for r in rows) for j in range(3)] + [max(r[4 + j] for r in rows) for j in range(3)])


def run(server, reader, *boards):
    with tempfile.TemporaryDirectory() as root:
        copies = []
        for board in map(Path, boards):
            to = Path(root) / board.name
            to.write_text(re.sub(r'\(model "[^"]*"', '(model "none.step"', board.read_text()))
            shutil.copy(f"{board}.backplane.json", f"{to}.backplane.json")
            copies.append(str(to))
        oracle = Side("oracle", [RUNTIME + "/bin/kicad-cli", "api-server"], root, copies[0])
        native = Side("native", [server], root, copies[0])
        try:
            for side in (oracle, native):
                shutil.copy(f"{copies[0]}.backplane.json", f"{side.path}.backplane.json")
                assert side.ask(C + "OpenDocument", b"\x08\x03" + ld(2, side.path))[0] == "AS_OK"
            turned = {"translation": [70, -15, 12], "rotation": [30, 20, 90]}
            cases = [[(b, f, {})] for b in copies for f in (True, False)]
            cases += [[(b, True, turned)] for b in copies]
            cases += [[(a, True, {}), (b, False, turned)] for a, b in zip(copies, copies[1:])]
            for case in cases:
                model = {"schema": 1, "instances": [
                    {"id": f"i{n}", "source": b, "folded": f, "transform": t} for n, (b, f, t) in enumerate(case)]}
                got = []
                for side in (oracle, native):
                    out = Path(root) / f"{side is native}.step"
                    result = call(side, "ExportAssemblyStep", model, ld(3, str(out)))
                    assert one(result, 1) == 1, (case, side is native, result[:300])
                    got.append(whole(solids(reader, out)))
                (v, b), (w, c) = got
                far = max(abs(x - y) for x, y in zip(b, c))
                name = " + ".join(f"{Path(b).stem}{' folded' if f else ''}{' turned' if t else ''}" for b, f, t in case)
                print(f"{name}: KiCad {v:.6f} mm3, ours {w:.6f}, box off by {far:.2e} mm")
                assert math.isclose(v, w, rel_tol=2e-3) and far < 1e-4, (b, c)
            # The same board through the 3D job, which our server folds without parts only.
            for folded in (True, False):
                got = []
                for side in (oracle, native):
                    out = Path(root) / f"job{side is native}{folded}.step"
                    settings = ld(1, b"\x08\x03" + ld(4, side.file)) + ld(2, str(out))
                    flags = b"".join(varint(n << 3) + b"\x01" for n in (3, 8, 17, 19))
                    reply = side.ask(BP + "RunBoardStructureExport3D", ld(1, ld(1, settings) + flags) + (b"\x10\x01" if folded else b""))
                    assert reply[0] == "AS_OK" and out.exists(), (side is native, reply)
                    got.append(whole(solids(reader, out)))
                (v, b), (w, c) = got
                far = max(abs(x - y) for x, y in zip(b, c))
                print(f"3D job{' folded' if folded else ''}: KiCad {v:.6f} mm3, ours {w:.6f}, box off by {far:.2e} mm")
                assert math.isclose(v, w, rel_tol=2e-3) and far < 1e-4, (b, c)
            plain = Path(root) / "plain.kicad_pcb"
            shutil.copy(copies[0], plain)
            for side in (oracle, native):
                failure = call(side, "ExportAssemblyStep", {"schema": 1, "instances": [{"id": "p", "source": str(plain), "folded": True}]},
                               ld(3, str(Path(root) / "no.step")))
                print("not foldable:", one(failure, 1), one(failure, 5))
                assert one(failure, 1) == 2
            print(f"{len(cases)} assemblies match")
        finally:
            native.close()
            oracle.close()


if __name__ == "__main__":
    run(*sys.argv[1:])
