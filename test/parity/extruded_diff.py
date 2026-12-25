"""Footprints' extruded bodies in STEP, GLB and IDF files against KiCad's: extruded_diff.py BLOOD_CLI

KiCad's own server gives the footprints of its demo boards bodies of every kind and saves the boards; both programs
then export them. The volume and box of every solid have to agree, and in GLB files those of every body and of the
pins, with their colours and finish.
"""
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import re
import struct
import subprocess
import sys
import tempfile
import time

import numpy as np

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parents[1] / "pkg/kicad_ipc/test")]
from component_glb_diff import appearance, transform  # noqa: E402
from idf_diff import records  # noqa: E402
from kipc import RUNTIME, encode, fields, ld, one, varint  # noqa: E402
from oracle_diff import C, Side  # noqa: E402

REF = Path(os.environ.get("KICAD_REF", HERE.parents[1] / ".ref/Backplane_KiCad"))
ORACLE = RUNTIME + "/bin/kicad-cli"
FOOTPRINT, BODY = "kiapi.board.types.FootprintInstance", "kiapi.board.types.Body3D"
LAYERS = ["BL_UNDEFINED", "BL_UNSELECTED", "BL_F_CrtYd", "BL_F_Fab", "BL_F_SilkS", "BL_B_CrtYd"]
MATERIALS = ["EM_PLASTIC", "EM_MATTE", "EM_METAL", "EM_COPPER"]
# scale, turn, offset: in millimetres, though KiCad's message calls them nm
MOVES = [((1, 1, 1), 0, (0, 0, 0)), ((1, 1, 1), 0, (1.5, -0.7, 0.25)), ((0.8, 0.8, 1.5), 30, (0, 0, 0)),
         ((1.2, 0.6, 1), -45, (0.3, 0.2, 0)), ((1, 1, 0.5), 90, (0, 0, -0.3))]


def body(k):
    scale, turn, off = MOVES[k % len(MOVES)]
    color = "color { r: 0.1 g: 0.5 b: 0.9 a: 1 }" if k % 4 == 1 else ""
    return encode(BODY, f"""id {{ value: "00000000-0000-4000-8000-{k:012d}" }} kind: BDK_EXTRUDED visible: {'false' if k % 13 == 12 else 'true'}
        scale {{ x_nm: {scale[0]} y_nm: {scale[1]} z_nm: {scale[2]} }} rotation {{ z_nm: {turn} }}
        offset {{ x_nm: {off[0]} y_nm: {off[1]} z_nm: {off[2]} }}
        extruded {{ height {{ value_nm: {2000000 + 100000 * (k % 7)} }} standoff {{ value_nm: {[0, 200000, 500000][k % 3]} }}
        outline_layer: {LAYERS[k % len(LAYERS)]} material: {MATERIALS[k % 4]} {color} }}""")


def with_bodies(source, root, shift):
    """The board as KiCad saves it once its footprints have bodies."""
    s = Side("k", [ORACLE, "api-server"], str(root), str(source))
    try:
        doc = b"\x08\x03" + ld(4, s.file)
        head = ld(1, ld(1, doc))
        s.file_ids = set()
        for _ in range(100):  # KiCad answers before it is ready
            r = s.ask(C + "OpenDocument", b"\x08\x03" + ld(2, s.path))
            if r[0] != "AS_NOT_READY":
                break
            time.sleep(0.1)
        assert r[0] == "AS_OK", r[:2]
        got = s.ask(C + "GetItems", head + ld(2, varint(1)))[3]
        prints = [one(v, 2) for n, _, v in fields(got) if n == 3]
        assert prints
        changed = [ld(2, ld(1, "type.googleapis.com/" + FOOTPRINT)
                      + ld(2, p + ld(6, ld(11, ld(1, "type.googleapis.com/" + BODY) + ld(2, body(k + shift))))))
                   for k, p in enumerate(prints)]
        r = s.ask(C + "UpdateItems", head + b"".join(changed))
        assert r[0] == "AS_OK", r[:2]
        text = one(s.ask(C + "SaveDocumentToString", ld(1, doc))[3], 2)
        assert text.count(b"(type extruded)") >= len(prints) * 0.9, (text.count(b"(type extruded)"), len(prints))
        s.ask(C + "RevertDocument", ld(1, doc))
    finally:
        s.close()
    out = root / source.name
    out.write_bytes(text)
    return out


def solids(cli, reader, board, out, flags):
    # KiCad writes under one fixed name in the folder first.
    cwd = out.with_suffix(".d")
    cwd.mkdir()
    out = cwd / out.name
    env = dict(os.environ, BLOOD_KICAD_BRIDGE="/nonexistent")
    r = subprocess.run([cli, "pcb", "export", "step", *flags, "-f", "-o", out, board], env=env, cwd=cwd,
                       capture_output=True, text=True)
    if not out.is_file():
        return r.returncode, None, (r.stdout + r.stderr)[-300:]
    text = subprocess.check_output([reader, "--solids", out], text=True)
    return r.returncode, np.array([list(map(float, x.split()[1:])) for x in text.splitlines() if x.startswith("SOLID ")]), ""


def compare(cli, reader, board, tag, flags, root):
    name = f"{board.stem} {tag} {' '.join(flags)}"
    stem = f"{tag}-{abs(hash(tuple(flags)))}"
    a_code, a, a_said = solids(ORACLE, reader, board, root / f"k-{stem}.step", flags)
    b_code, b, b_said = solids(cli, reader, board, root / f"b-{stem}.step", flags)
    if a is None or b is None or a_code != b_code:
        same = a is None and b is None and a_code == b_code
        return same, f"{'same' if same else 'DIFF'} {name}: exits {a_code} {b_code} {a_said} | {b_said}"
    left, worst = list(range(len(b))), []
    for row in a:
        # KiCad draws curves through corners: 5 um each way.
        size = row[4:] - row[1:4]
        room = 0.007 * 2 * (size[0] * size[1] + size[1] * size[2] + size[0] * size[2])
        tol = np.array([max(1e-6, room)] + [0.007] * 6)
        err = [np.max(abs(b[j] - row) / tol) for j in left]
        if err and min(err) <= 1:
            left.pop(int(np.argmin(err)))
        else:
            worst.append((row.round(4).tolist(), b[left[int(np.argmin(err))]].round(4).tolist() if left else None))
    good = not worst and not left
    return good, f"{'same' if good else 'DIFF'} {name}: {len(a)} and {len(b)} solids" + ("" if good else f", {len(worst)} without a match, {len(left)} over: {worst[:3]}")


MIDDLE = np.array([100, 0, 100])  # volumes add up better about a point nearby


def meshes(cli, board, out, flags, names):
    """{(footprint, colour and finish): [volume, box]} of a GLB file. KiCad has a mesh for every face."""
    cwd = out.with_suffix(".d")
    cwd.mkdir()
    out = cwd / out.name
    env = dict(os.environ, BLOOD_KICAD_BRIDGE="/nonexistent")
    r = subprocess.run([cli, "pcb", "export", "glb", *flags, "-f", "-o", out, board], env=env, cwd=cwd, capture_output=True, text=True)
    if not out.is_file():
        return r.returncode, None, (r.stdout + r.stderr)[-300:]
    raw = out.read_bytes()
    size = struct.unpack("<I", raw[12:16])[0]
    doc, blob = json.loads(raw[20:20 + size]), raw[28 + size:]

    def read(k):
        a = doc["accessors"][k]
        v = doc["bufferViews"][a["bufferView"]]
        kind = {5126: "<f4", 5125: "<u4", 5123: "<u2", 5121: "u1"}[a["componentType"]]
        return np.frombuffer(blob, kind, a["count"] * (3 if a["type"] == "VEC3" else 1), v.get("byteOffset", 0) + a.get("byteOffset", 0))
    found = {}

    def walk(k, m, refs=()):
        node = doc["nodes"][k]
        refs += (node.get("name", ""),)
        m = m @ transform(node)
        for p in doc["meshes"][node["mesh"]]["primitives"] if "mesh" in node else []:
            if p.get("mode", 4) != 4:
                continue
            pts = read(p["attributes"]["POSITION"]).reshape(-1, 3).astype(float) @ m[:3, :3].T + m[:3, 3]
            t = pts[read(p["indices"])].reshape(-1, 3, 3) * 1000 - MIDDLE
            volume = np.einsum("ij,ij->i", t[:, 0], np.cross(t[:, 1], t[:, 2])).sum() / 6
            ref = next((r for r in refs if r in names), refs[-1])
            key = (ref, *(round(x, 3) for x in appearance(doc["materials"][p["material"]])[:6]))
            found.setdefault(key, []).append([volume, *t.reshape(-1, 3).min(0), *t.reshape(-1, 3).max(0)])
        for c in node.get("children", []):
            walk(c, m, refs)
    for k in doc["scenes"][0]["nodes"]:
        walk(k, np.eye(4))
    return r.returncode, {k: np.array([x[:, 0].sum(), *x[:, 1:4].min(0), *x[:, 4:].max(0)]) for k, v in found.items() for x in [np.array(v)]}, ""


def compare_mesh(cli, board, tag, flags, root):
    name = f"{board.stem} {tag} glb {' '.join(flags)}"
    names = set(re.findall(r'\(property "Reference" "([^"]+)"', board.read_text()))
    a_code, a, a_said = meshes(ORACLE, board, root / f"k-{tag}-{len(flags)}.glb", flags, names)
    b_code, b, b_said = meshes(cli, board, root / f"b-{tag}-{len(flags)}.glb", flags, names)
    if a is None or b is None or a_code != b_code:
        same = a is None and b is None and a_code == b_code
        return same, f"{'same' if same else 'DIFF'} {name}: exits {a_code} {b_code} {a_said} | {b_said}"
    wrong = []
    for key in sorted(a.keys() | b.keys()):
        if key not in a or key not in b:
            wrong.append((key, "KiCad's only" if key in a else "ours only"))
            continue
        # KiCad's facets may lie 0.14 mm inside a curve; the solids above are held to 7 um.
        err = abs(a[key] - b[key]) / np.array([max(0.01, 0.04 * abs(a[key][0]))] + [0.08] * 6)
        if err.max() > 1:
            wrong.append((key, a[key].round(3).tolist(), b[key].round(3).tolist()))
    return not wrong, f"{'DIFF' if wrong else 'same'} {name}: {len(a)} and {len(b)} meshes" + (f", {len(wrong)} wrong: {wrong[:3]}" if wrong else "")


def compare_idf(cli, board, tag, units, root):
    out = []
    for who, exe in (("k", ORACLE), ("b", cli)):
        base = root / f"{who}-{tag}-{units}.d" / "idf"
        base.parent.mkdir()
        r = subprocess.run([exe, "pcb", "export", "idf", "--units", units, "-o", base.with_suffix(".out"), board], cwd=base.parent,
                           env=dict(os.environ, BLOOD_KICAD_BRIDGE="/nonexistent"), capture_output=True, text=True)
        if r.returncode:
            return False, f"DIFF {board.stem} {tag} idf {units}: {who} exit {r.returncode} {(r.stdout + r.stderr)[-200:]}"
        out.append(records(base))
    over, short = out[1] - out[0], out[0] - out[1]
    good = not over and not short
    return good, f"{'same' if good else 'DIFF'} {board.stem} {tag} idf {units}: {out[0].total()} records" + (
        "" if good else f", {short.total()} missing {list(short)[:3]}, {over.total()} over {list(over)[:3]}")


def main():
    cli = str(Path(sys.argv[1]).resolve())
    sources = [REF / "demos/pic_programmer/pic_programmer.kicad_pcb", REF / "demos/stickhub/StickHub.kicad_pcb",
               REF / "demos/ecc83/ecc83-pp.kicad_pcb", REF / "qa/data/pcbnew/api_kitchen_sink.kicad_pcb"]
    with tempfile.TemporaryDirectory() as scratch, ThreadPoolExecutor(int(os.environ.get("P", "3"))) as pool:
        root = Path(scratch)
        reader = root / "verify"
        subprocess.run([os.getenv("CXX", "c++"), "-std=c++17", "-isystem", os.getenv("OCCT_INCLUDE", "/usr/include/opencascade"),
                        HERE.parent / "step/verify.cpp", "-o", reader, "-lTKDESTEP", "-lTKXSBase", "-lTKTopAlgo", "-lTKBRep",
                        "-lTKG3d", "-lTKMath", "-lTKernel"], check=True)
        jobs = []
        for n, source in enumerate(sources):
            for shift in ([0, 1, 2, 3] if n < 3 else [0]):
                here = root / f"{n}-{shift}"
                here.mkdir()
                board = with_bodies(source, here, shift) if n < 3 else source
                for flags in [["--no-board-body"], ["--no-board-body", "--drill-origin", "--no-dnp"]] if shift < 2 else [["--no-board-body"]]:
                    jobs.append(pool.submit(compare, cli, reader, board, f"{shift}", flags, here))
                jobs.append(pool.submit(compare_mesh, cli, board, f"{shift}", ["--no-board-body"] + ["--drill-origin"] * (shift % 2), here))
                jobs.append(pool.submit(compare_idf, cli, board, f"{shift}", ["mm", "mils"][shift % 2], here))
        results = [j.result() for j in jobs]
    for _, line in results:
        print(line[:900])
    good = sum(ok for ok, _ in results)
    print(good, "of", len(results), "exports with extruded bodies the same")
    return good != len(results)


if __name__ == "__main__":
    sys.exit(main())
