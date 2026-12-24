#!/usr/bin/env python3
"""Compare component-only GLBs by reference, placement, world bounds and triangle count.

Usage: component_glb_diff.py BLOOD_CLI [FCC|FM1|QPP ...]
The KiCad bridge is disabled. A match is necessary but insufficient for surface
parity. Box detection recognizes the current Blood fallback vertex layout.
"""
from collections import defaultdict
from dataclasses import dataclass
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile

import numpy as np

ORACLE = Path(os.environ.get("KICAD_CLI", Path.home() / ".backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli"))
ROOT = Path(os.environ.get("KICAD_BOARDS", Path.home() / "Documents/i2cjak"))
BOARDS = {
    "FCC": "usb-test-board/usb-test-board",
    "FM1": "MVAVE_FM1/boards/fm1_main/fm1_main",
    "QPP": "Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler",
}


@dataclass
class Part:
    origin: np.ndarray
    bounds: np.ndarray
    triangles: int
    box: bool


def transform(node):
    if "matrix" in node:
        return np.array(node["matrix"]).reshape(4, 4).T
    x, y, z, w = node.get("rotation", [0, 0, 0, 1])
    matrix = np.eye(4)
    matrix[:3, :3] = np.array([
        [1-2*(y*y+z*z), 2*(x*y-z*w), 2*(x*z+y*w)],
        [2*(x*y+z*w), 1-2*(x*x+z*z), 2*(y*z-x*w)],
        [2*(x*z-y*w), 2*(y*z+x*w), 1-2*(x*x+y*y)],
    ]) @ np.diag(node.get("scale", [1, 1, 1]))
    matrix[:3, 3] = node.get("translation", [0, 0, 0])
    return matrix


def parts(path):
    data = path.read_bytes()
    magic, version, size, n, kind = struct.unpack_from("<4sIII4s", data)
    assert (magic, version, size, kind) == (b"glTF", 2, len(data), b"JSON")
    doc = json.loads(data[20:20+n])
    length, kind = struct.unpack_from("<I4s", data, 20+n)
    buf = memoryview(data)[28+n:]
    assert kind == b"BIN\0" and len(buf) == length

    def read(idx):
        a = doc["accessors"][idx]
        view = doc["bufferViews"][a["bufferView"]]
        dtype = np.dtype({5121: "u1", 5123: "<u2", 5125: "<u4", 5126: "<f4"}[a["componentType"]])
        cols = {"VEC3": 3, "SCALAR": 1}[a["type"]]
        width = cols * dtype.itemsize
        stride = view.get("byteStride", width)
        start = a.get("byteOffset", 0)
        assert start + (a["count"]-1)*stride + width <= view["byteLength"]
        return np.ndarray((a["count"], cols), dtype, buf, view.get("byteOffset", 0)+start,
                          strides=(stride, dtype.itemsize))

    def visit(index, parent):
        node = doc["nodes"][index]
        world = parent @ transform(node)
        if "mesh" in node:
            for primitive in doc["meshes"][node["mesh"]]["primitives"]:
                mode = primitive.get("mode", 4)
                assert mode in (0, 1, 2, 3, 4)
                xyz = read(primitive["attributes"]["POSITION"])
                ids = read(primitive["indices"]).ravel() if "indices" in primitive else np.arange(len(xyz))
                assert ids.max() < len(xyz) and (mode != 4 or len(ids) % 3 == 0)
                box = (len(xyz) == 24 and len(ids) == 36 and
                       all(len(np.unique(axis)) == 2 for axis in xyz.T) and
                       np.array_equal(ids.reshape(6, 6), np.arange(6)[:, None]*4 + [0, 1, 2, 0, 2, 3]))
                points = xyz[ids] @ world[:3, :3].T + world[:3, 3]
                assert np.isfinite(points).all()
                yield points, len(ids)//3 if mode == 4 else 0, box
        for child in node.get("children", []):
            yield from visit(child, world)

    result = defaultdict(list)
    for root in doc["scenes"][doc.get("scene", 0)]["nodes"]:
        top = doc["nodes"][root]
        parent = transform(top)
        for index in top["children"]:
            node = doc["nodes"][index]
            origin = (parent @ transform(node))[:3, 3] * 1000
            primitives = list(visit(index, parent))
            points = np.concatenate([p for p, _, _ in primitives]) * 1000
            bounds = np.stack([points.min(axis=0), points.max(axis=0)])
            result[node["name"]].append(Part(origin, bounds, sum(t for _, t, _ in primitives),
                                             len(primitives) == 1 and primitives[0][2]))
    assert result, "no component geometry"
    return result


def compare(board, ref, got):
    total = sum(map(len, ref.values()))
    actual = sum(map(len, got.values()))
    shared = placed = bounded = counts = matched = 0
    boxes = sum(p.box for group in got.values() for p in group)
    for name in sorted(ref.keys() & got.keys()):
        order = lambda p: tuple(p.origin.round(6)) + tuple(p.bounds.flatten())
        for a, b in zip(sorted(ref[name], key=order), sorted(got[name], key=order)):
            shared += 1
            pos = np.max(abs(a.origin-b.origin)) <= 0.001
            bbox = np.max(abs(a.bounds-b.bounds)) <= 0.01
            faces = a.triangles == b.triangles
            placed += int(pos)
            bounded += int(bbox)
            counts += int(faces)
            matched += int(pos and bbox and faces)
    print(board, f"expected={total} actual={actual} matched_refs={shared} origins_1um={placed}",
          f"bounds_10um={bounded} triangle_counts={counts} box_layout={boxes} all={matched}")
    for label, names in (("missing", ref.keys()-got.keys()), ("extra", got.keys()-ref.keys())):
        if names:
            print(label, sorted(names)[:12])
    return total == actual == matched


def run(board, cli):
    env = dict(os.environ)
    env.pop("BLOOD_KICAD_BRIDGE", None)
    env.pop("BLOOD_KICAD_UNVERIFIED", None)
    env.setdefault("KICAD10_3DMODEL_DIR", str(ORACLE.parent.parent / "share/kicad/3dmodels"))
    with tempfile.TemporaryDirectory() as tmp:
        files = []
        for tool, name in ((ORACLE, "oracle"), (cli, "native")):
            path = Path(tmp) / (name + ".glb")
            args = [tool, "pcb", "export", "glb", "--subst-models", "--no-board-body",
                    "--force", "--no-dnp", "-o", path, ROOT / (BOARDS[board] + ".kicad_pcb")]
            p = subprocess.run(args, env=env, capture_output=True)
            if p.returncode:
                raise RuntimeError((tool, p.returncode, p.stderr[-500:]))
            files.append(parts(path))
        return compare(board, *files)


if __name__ == "__main__":
    results = [run(b, sys.argv[1]) for b in sys.argv[2:] or BOARDS]
    sys.exit(0 if all(results) else 1)
