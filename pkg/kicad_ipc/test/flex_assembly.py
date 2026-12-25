"""Compare folded and flat flex boards in an assembly with KiCad's api-server.

usage: flex_assembly.py SERVER READER BOARD.kicad_pcb...

READER is a build of `test/step/verify.cpp`. KiCad leaves slivers out of bent strips, so each
board's volume is held to 0.2 percent and its box to 0.1 micrometres. The boards' own models give
way to a part of KiCad's library beyond the last bend, another on the back and one that is missing."""
import json
import math
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "test/parity"))
import flex_formats as formats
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


MODEL = RUNTIME + "/share/kicad/3dmodels/Resistor_SMD.3dshapes/R_0603_1608Metric.step"


def part(n, x, y, side, model=MODEL):
    return (f'(footprint "x:part" (layer "{side}.Cu") (uuid "00000000-0000-4000-8000-0000000001{n:02d}") (at {x} {y} 30)'
            f'(property "Reference" "P{n}" (at 0 0 0) (layer "{side}.SilkS") (uuid "00000000-0000-4000-8000-0000000002{n:02d}")) (attr smd)'
            f'(model "{model}" (offset (xyz 0 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 0))))\n')


def with_parts(board, model=MODEL):
    text = re.sub(r'\(model "[^"]*"', '(model "none.step"', board.read_text()).rstrip()
    meta = json.loads(Path(f"{board}.backplane.json").read_text())
    regions = (meta.get("items") or meta["extensions"])["root"]["board_structure"]["regions"]
    outer = [r["shape"]["outline"] for r in regions]
    middles = sorted((sum(p[0] for p in o) / len(o) / 1e6, sum(p[1] for p in o) / len(o) / 1e6) for o in outer)
    (x, y), (u, v) = middles[0], middles[-1]
    return text[:-1] + part(1, x, y, "F") + part(2, u, v, "B", model) + part(3, x, y, "F", "gone.step") + ")\n"


def run(server, reader, *boards):
    with tempfile.TemporaryDirectory() as root:
        copies = []
        for board in map(Path, boards):
            to = Path(root) / board.name
            to.write_text(with_parts(board))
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
            # The same board through the 3D job, with its parts and without.
            for folded, bare in ((True, True), (False, True), (True, False), (False, False)):
                got = []
                for side in (oracle, native):
                    out = Path(root) / f"job{side is native}{folded}{bare}.step"
                    settings = ld(1, b"\x08\x03" + ld(4, side.file)) + ld(2, str(out))
                    flags = b"".join(varint(n << 3) + b"\x01" for n in ((3, 8, 17, 19) if bare else (3, 8, 15, 19, 20)))
                    reply = side.ask(BP + "RunBoardStructureExport3D", ld(1, ld(1, settings) + flags) + (b"\x10\x01" if folded else b""))
                    assert reply[0] == "AS_OK" and out.exists(), (side is native, reply)
                    got.append(whole(solids(reader, out)))
                (v, b), (w, c) = got
                far = max(abs(x - y) for x, y in zip(b, c))
                print(f"3D job{' folded' if folded else ''}{'' if bare else ' with parts'}: KiCad {v:.6f} mm3, ours {w:.6f}, box off by {far:.2e} mm")
                assert math.isclose(v, w, rel_tol=2e-3) and far < 1e-4, (b, c)
            # Only some parts, and another origin.
            on = b"".join(varint(n << 3) + b"\x01" for n in (3, 8, 13, 14, 15, 19, 20))
            far_off = b"\x30\x01" + ld(7, b"\x08" + varint(3250000) + b"\x10" + varint(1500000))
            for name, more in (("filter", ld(5, "P1")), ("origin", far_off), ("grid", b"\x48\x01"), ("both", ld(5, "P?") + far_off), ("nobody", ld(5, "X*") + b"\x98\x01\x00")):
                got = []
                for side in (oracle, native):
                    out = Path(root) / f"some{side is native}{name}.step"
                    reply = side.ask(BP + "RunBoardStructureExport3D", ld(1, ld(1, ld(1, b"\x08\x03" + ld(4, side.file)) + ld(2, str(out))) + on + more))
                    got.append((reply[0], out.exists() and [len(solids(reader, out)), *whole(solids(reader, out))]))
                print(f"3D job {name}: KiCad {got[0]}, ours {got[1]}")
                assert bool(got[0][1]) == bool(got[1][1])
                if got[0][1]:
                    assert got[0][1][0] == got[1][1][0] and max(abs(x - y) for x, y in zip(got[0][1][2], got[1][1][2])) < 1e-4
            # In other formats too: BREP, XAO, GLB, PLY and STL, as the job numbers them.
            formats.build(Path(root) / "verify")
            for number, form in ((3, "brep"), (4, "xao"), (5, "glb"), (7, "ply"), (8, "stl")):
                for folded, bare in ((True, True), (False, True), (True, False), (False, False)):
                    if form in ("brep", "xao") and not bare:
                        continue
                    seen = []
                    for side in (oracle, native):
                        out = Path(root) / f"job{side is native}{folded}{bare}.{form}"
                        settings = ld(1, b"\x08\x03" + ld(4, side.file)) + ld(2, str(out))
                        flags = b"\x18" + bytes([number]) + b"".join(varint(n << 3) + b"\x01" for n in ((8, 17, 19) if bare else (8, 15, 19, 20)))
                        reply = side.ask(BP + "RunBoardStructureExport3D", ld(1, ld(1, settings) + flags) + (b"\x10\x01" if folded else b""))
                        assert reply[0] == "AS_OK" and out.exists(), (form, side is native, reply)
                        seen.append(formats.solids(str(Path(root) / "verify"), out)[0] if form in ("brep", "xao") else formats.meas(getattr(formats, form)(out), True))
                    wrong = formats.apart(*seen)
                    print(f"3D job {form}{' folded' if folded else ''}{'' if bare else ' with parts'}: {wrong or 'same'}")
                    assert not wrong
            # A board with a part that cannot be used gives nothing. KiCad's server also refuses all later assemblies then.
            wrl = Path(root) / "part.wrl"
            wrl.write_text("#VRML V2.0 utf8\nShape { geometry Box { size 1 1 1 } }\n")
            odd = Path(root) / "odd.kicad_pcb"
            odd.write_text(with_parts(Path(boards[0]), str(wrl)))
            shutil.copy(f"{boards[0]}.backplane.json", f"{odd}.backplane.json")
            for folded in (True, False):
                got = [one(call(side, "ExportAssemblyStep", {"schema": 1, "instances": [{"id": "p", "source": str(odd), "folded": folded}]},
                                ld(3, str(Path(root) / f"odd{side is native}.step"))), 1) for side in (oracle, native)]
                print(f"unusable part{' folded' if folded else ''}: KiCad {got[0]}, ours {got[1]}")
                assert got[0] == got[1]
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
