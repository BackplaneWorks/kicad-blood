"""Check GLB assembly overlays on a populated board with copper, mask, silk and vias.

Usage: python3 test/parity/glb_overlays.py CLI BOARD [--coverage]
--coverage also requires the symmetric difference of occupied faces at each
elevation to be below 1% of the corresponding KiCad union area.
KICAD_CLI selects the reference exporter. Requires numpy, shapely 2 and backplane-step2glb.
"""
import argparse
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


PRODUCTS = tuple("_" + s for s in ("PCB", "copper", "pad", "via", "silkscreen", "soldermask"))


def board_nodes(doc, own):
    """The products of the board itself, or everything else that has a mesh."""
    return [n for n in doc["nodes"] if "mesh" in n and n.get("name", "").endswith(PRODUCTS) == own]


def layers(path, native, surfaces=None):
    doc, array = read(path)
    if native:
        meshes = [dict(doc["meshes"][n["mesh"]], name=n["name"]) for n in board_nodes(doc, True)]
    else:
        meshes = doc["meshes"]  # reference is board-only
    area = defaultdict(float)
    pads = defaultdict(list)
    for mesh in meshes:
        name = mesh.get("name", "")
        if name.endswith("_PCB"):
            continue
        for p in mesh["primitives"]:
            if p.get("mode", 4) != 4:
                continue
            v = array(p["attributes"]["POSITION"]).astype(float)*1000
            assert np.isfinite(v).all()
            # Identify the outer face of each layer by its actual elevation. Ours has a product in one piece, KiCad's in faces.
            low, high = v[:, 1].min(), v[:, 1].max()
            if not native and low < -0.0001 and high > 0.0001:
                continue  # plated barrels
            corners = v[array(p["indices"]).reshape(-1, 3)].transpose(1, 0, 2)
            for top in (True, False):
                h = high if top else low
                if not (h > 0.0001 if top else h < -0.0001) or not native and top != (high > 0.0001):
                    continue
                a, b, c = corners
                keep = np.maximum.reduce([abs(w[:, 1]-h) for w in (a,b,c)]) < 0.00001
                # OCCT also includes inner caps and reversed faces on plated pads.
                signed = np.cross(b-a, c-a)[:, 1]
                keep &= signed > 0 if top else signed < 0
                if not keep.any():
                    continue
                value = abs(signed[keep]).sum()/2
                if surfaces is not None:
                    surfaces[round(h, 5)].append(np.stack((a[keep], b[keep], c[keep]), axis=1)[:, :, [0, 2]])
                if name.endswith("_pad"):
                    # Some exposed pad faces overlap other pads or their plating.
                    pads[round(h, 5)].extend(np.stack((a,b,c), axis=1)[keep][:,:,[0,2]])
                    continue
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


def compare_coverage(ref, got):
    """Union first so overlapping plating and alternative triangulations cancel."""
    print("height_mm missing_mm2 extra_mm2 symmetric_difference")
    good = bool(ref) and ref.keys() == got.keys()
    for y in sorted(ref.keys() & got.keys()):
        a, b = (shapely.union_all(shapely.polygons(np.concatenate(side[y])))
                for side in (ref, got))
        missing, extra = (a - b).area, (b - a).area
        error = (missing + extra) / max(a.area, 1e-10)
        print(f"{y:.5f} {missing:.5f} {extra:.5f} {error:.3%}")
        good &= error < 0.01
    return good


def run(cli, board, coverage=False):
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
        def placed(doc):
            return [(n["name"], n.get("matrix"), len(doc["meshes"][n["mesh"]]["primitives"])) for n in board_nodes(doc, False)]
        assert placed(plain) and placed(plain) == placed(scene), "component placement changed"
        assert len(scene["meshes"]) > 1, "fixture must contain resolved parts"
        assert not layers(parts, True)
        # The substrate itself must change when the vias are cut.
        def body(doc, accessor):
            node = next(n for n in board_nodes(doc, True) if n["name"].endswith("_PCB"))
            return accessor(doc["meshes"][node["mesh"]]["primitives"][0]["attributes"]["POSITION"])
        assert not np.array_equal(body(plain, pos), body(scene, get)), "no via cuts"
        for flag in FLAGS:
            single = export(cli, "only" + flag, [flag])
            doc, data = read(single)
            assert placed(doc) == placed(plain), flag
            cut = flag == "--cut-vias-in-body"
            assert np.array_equal(body(plain, pos), body(doc, data)) != cut, flag
            areas = layers(single, True)
            assert bool(areas) != cut, flag
        # The openings of pads are only cut where pads are asked for, in KiCad as well.
        mask = layers(export(cli, "coating", ["--include-soldermask", "--include-pads"]), True)
        mask = {y: v for y, v in mask.items() if y in (max(mask), min(mask))}
        ref = export(oracle, "reference", ["--board-only", *FLAGS])
        expected, actual = (defaultdict(list), defaultdict(list)) if coverage else (None, None)
        full_area = layers(full, True, actual)
        # A body drill must not remove the coating over a tented via.
        for y, area in mask.items():
            assert np.isclose(full_area[y], area, rtol=1e-8), (y, full_area[y], area)
        good = compare(layers(ref, False, expected), full_area)
        if coverage:
            good &= compare_coverage(expected, actual)
        return good


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli")
    parser.add_argument("board")
    parser.add_argument("--coverage", action="store_true")
    sys.exit(0 if run(**vars(parser.parse_args())) else 1)
