"""Check GLB assembly overlays on a populated board with copper, mask, silk and vias.

Usage: python3 test/parity/glb_overlays.py CLI BOARD
KICAD_CLI selects the reference exporter. Requires numpy, shapely 2 and backplane-step2glb.
"""
from collections import defaultdict
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile

import numpy as np
import shapely

FLAGS = ["--include-" + s for s in ("pads", "tracks", "zones", "silkscreen", "soldermask")] + ["--cut-vias-in-body"]


def read(path):
    raw = path.read_bytes()
    magic, version, length, n, tag = struct.unpack_from("<4sIII4s", raw)
    assert (magic, version, length, tag) == (b"glTF", 2, len(raw), b"JSON")
    doc = json.loads(raw[20:20+n])
    data = memoryview(raw)[28+n:]

    def array(i):
        a = doc["accessors"][i]
        view = doc["bufferViews"][a["bufferView"]]
        dtype = np.dtype({5121: "u1", 5123: "<u2", 5125: "<u4", 5126: "<f4"}[a["componentType"]])
        width = {"VEC3": 3, "SCALAR": 1}[a["type"]]
        return np.ndarray((a["count"], width), dtype=dtype, buffer=data,
                          offset=view.get("byteOffset", 0) + a.get("byteOffset", 0),
                          strides=(view.get("byteStride", width*dtype.itemsize), dtype.itemsize))

    return doc, array


def layers(path, native):
    doc, array = read(path)
    if native:
        meshes = [doc["meshes"][n["mesh"]] for n in doc["nodes"] if n.get("name") == "PCB"]
    else:
        meshes = doc["meshes"]  # reference is board-only
    area = defaultdict(float)
    pads = defaultdict(list)
    for mesh in meshes:
        name = mesh.get("name", "")
        if not native and name.endswith("_PCB"):
            continue
        for j, p in enumerate(mesh["primitives"]):
            if native and j == 0:
                continue
            if p.get("mode", 4) != 4:
                continue
            v = array(p["attributes"]["POSITION"]).astype(float)*1000
            assert np.isfinite(v).all()
            # Identify the outer face of each layer by its actual elevation.
            if v[:, 1].min() < -0.0001 and v[:, 1].max() > 0.0001:
                continue  # plated barrels
            top = v[:, 1].max() > 0.0001
            h = v[:, 1].max() if top else v[:, 1].min()
            a, b, c = v[array(p["indices"]).reshape(-1, 3)].transpose(1, 0, 2)
            keep = np.maximum.reduce([abs(w[:, 1]-h) for w in (a,b,c)]) < 0.00001
            if not keep.any():
                continue
            # OCCT also includes inner caps and reversed faces on plated pads.
            signed = np.cross(b-a, c-a)[:, 1]
            keep &= signed > 0 if top else signed < 0
            if not keep.any():
                continue
            value = abs(signed[keep]).sum()/2
            color = doc["materials"][p["material"]]["pbrMetallicRoughness"]["baseColorFactor"]
            if name.endswith("_pad") or native and color[:3] == [0.5]*3:
                # Some exposed pad faces overlap other pads or their plating.
                pads[round(h, 5)].extend(np.stack((a,b,c), axis=1)[keep][:,:,[0,2]])
                continue
            if value > 0:
                area[round(h, 5)] += value
    for h, triangles in pads.items():
        area[h] += shapely.union_all(shapely.polygons(np.array(triangles))).area
    return dict(area)


def compare(ref, got):
    print("height_mm KiCad_mm2 Blood_mm2 relative_error")
    good = True
    for y in sorted(set(ref) | set(got)):
        a, b = ref.get(y, 0), got.get(y, 0)
        delta = abs(a-b)/max(a, 1e-10)
        print(f"{y:.5f} {a:.5f} {b:.5f} {delta:.3%}")
        good &= delta < 0.01
    return good and len(ref) >= 4


def run(cli, board):
    oracle = os.environ.get("KICAD_CLI", "kicad-cli")
    env = dict(os.environ, BLOOD_KICAD_NO_BRIDGE="1")
    with tempfile.TemporaryDirectory() as root:
        def export(tool, name, flags):
            path = Path(root) / (name + ".glb")
            proc = subprocess.run([tool, "pcb", "export", "glb", "--subst-models", *flags,
                                   "-f", "-o", path, board], env=env, check=True,
                                  stdout=subprocess.PIPE, text=True)
            assert "was ignored" not in proc.stdout, proc.stdout
            return path

        parts = export(cli, "parts", [])
        full = export(cli, "full", FLAGS)
        assert full.read_bytes() != parts.read_bytes()
        plain, pos = read(parts)
        scene, get = read(full)
        assert plain["nodes"] == scene["nodes"], "component placement changed"
        assert len(scene["meshes"]) > 1, "fixture must contain resolved parts"
        assert not layers(parts, True)
        # The substrate itself must change when the vias are cut.
        def body(doc, accessor):
            return accessor(doc["meshes"][0]["primitives"][0]["attributes"]["POSITION"])
        assert not np.array_equal(body(plain, pos), body(scene, get)), "no via cuts"
        for flag in FLAGS:
            single = export(cli, "only" + flag, [flag])
            doc, data = read(single)
            assert doc["nodes"] == plain["nodes"], flag
            cut = flag == "--cut-vias-in-body"
            assert np.array_equal(body(plain, pos), body(doc, data)) != cut, flag
            assert bool(layers(single, True)) != cut, flag
        ref = export(oracle, "reference", ["--board-only", *FLAGS])
        return compare(layers(ref, False), layers(full, True))


if __name__ == "__main__":
    sys.exit(0 if run(*sys.argv[1:]) else 1)
