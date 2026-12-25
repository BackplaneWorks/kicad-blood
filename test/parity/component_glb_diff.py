#!/usr/bin/env python3
"""Compare components in GLBs by reference, placement, world bounds and triangle count.
With --surfaces, check oriented triangles and coplanar retriangulation within 0.1 µm (SciPy).

With --materials, group by material, allowing one float32 ULP per PBR channel.
With --combined, also compare the substrate bounds and signed volume in world space.
Usage: component_glb_diff.py BLOOD_CLI [--combined] [--drill-origin] [--surfaces|--materials] [FCC|FM1|QPP ...]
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
ROOT = Path(os.environ.get("KICAD_BOARDS", Path.home() / "Documents/kicad-boards"))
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
    surface: dict | None
    other_vertices: int
    lines: dict | None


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


def appearance(material):
    pbr = material.get("pbrMetallicRoughness", {})
    return (*pbr.get("baseColorFactor", [1]*4), pbr.get("metallicFactor", 1),
            pbr.get("roughnessFactor", 1), *material.get("emissiveFactor", [0]*3),
            material.get("alphaMode", "OPAQUE"), material.get("doubleSided", False))


def board_label(name):
    # OCCT emits an unnamed assembly label, Blood emits a named mesh.
    return name == "PCB" or name.startswith("=>[")


def parts(path, surfaces=False, materials=False, combined=False):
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
                key = ()
                if materials:
                    mat = doc["materials"][primitive["material"]] if "material" in primitive else {}
                    key = appearance(mat)
                yield points, len(ids)//3 if mode == 4 else 0, box, mode, key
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
            points = np.concatenate([p for p, _, _, _, _ in primitives]) * 1000
            bounds = np.stack([points.min(axis=0), points.max(axis=0)])
            other = sum(len(p) for p, n, _, _, _ in primitives if not n)
            surface = lines = None
            if surfaces or (combined and board_label(node["name"])):
                groups = defaultdict(list)
                for p, _, _, mode, key in primitives:
                    groups[mode, key].append(p)
                surface, lines = {}, {}
                for (mode, key), pieces in groups.items():
                    if mode == 4:
                        surface[key] = np.concatenate(pieces).reshape(-1, 3, 3)*1000
                    elif mode == 1:
                        lines[key] = np.concatenate(pieces).reshape(-1, 2, 3)*1000
            result[node["name"]].append(Part(origin, bounds, sum(t for _, t, _, _, _ in primitives),
                                             len(primitives) == 1 and primitives[0][2], surface, other, lines))
    assert result, "no component geometry"
    return result


def surface_match(a, b, tolerance=0.0001):
    """Count duplicates and preserve winding. Cyclic vertex order may differ."""
    from scipy.spatial import cKDTree
    from scipy.sparse import csr_matrix
    from scipy.sparse.csgraph import maximum_bipartite_matching

    if not len(a) or a.shape != b.shape:
        return "different"
    # Matched centroids cannot be further apart than the worst vertex.
    left, right = cKDTree(a.mean(axis=1)), cKDTree(b.mean(axis=1))
    pairs = left.sparse_distance_matrix(right, tolerance + 1e-12, output_type="coo_matrix")
    x, y = a[pairs.row], b[pairs.col]
    valid = np.zeros(len(x), dtype=bool)
    for shift in range(3):
        delta = x - np.roll(y, shift, axis=1)
        valid |= (np.sum(delta * delta, axis=2) <= tolerance**2).all(axis=1)
    edges = csr_matrix((np.ones(valid.sum()), (pairs.row[valid], pairs.col[valid])), shape=pairs.shape)
    match = maximum_bipartite_matching(edges, perm_type="column")
    if (match >= 0).all():
        return "identical"
    # Subtract the matched triangles, then reverse the candidate winding.
    # A diagonal flip on a flat face leaves no oriented boundary in that
    # plane. A change across a crease leaves edges that cannot cancel.
    remaining = np.ones(len(b), dtype=bool)
    remaining[match[match >= 0]] = False
    residual = np.concatenate((a[match < 0], b[remaining, ::-1]))
    triangles = np.concatenate([np.roll(residual, i, axis=1) for i in range(3)])
    normals = np.cross(triangles[:, 1]-triangles[:, 0], triangles[:, 2]-triangles[:, 0])
    length = np.linalg.norm(normals, axis=1)
    if (length == 0).any():
        return "different"
    normals /= length[:, None]
    starts = cKDTree(triangles[:, :2].reshape(-1, 6))
    ends = cKDTree(triangles[:, 1::-1].reshape(-1, 6))
    pairs = starts.sparse_distance_matrix(ends, 2**0.5*tolerance, output_type="coo_matrix")
    i, j = pairs.row, pairs.col
    delta = triangles[i, :2] - triangles[j, 1::-1]
    valid = (np.sum(delta * delta, axis=2) <= tolerance**2).all(axis=1)
    for u, v in ((i, j), (j, i)):
        height = np.sum(normals[u] * (triangles[v, 2]-triangles[u, 0]), axis=1)
        valid &= abs(height) <= tolerance
    edges = csr_matrix((np.ones(valid.sum()), (i[valid], j[valid])), shape=pairs.shape)
    return "coplanar" if (maximum_bipartite_matching(edges) >= 0).all() else "different"


def same_lines(a, b, tolerance=0.0001):
    """Ignore direction and order but preserve endpoint pairs and duplicates."""
    if a.shape != b.shape:
        return False
    if not len(a):
        return True
    from scipy.spatial import cKDTree
    from scipy.sparse import csr_matrix
    from scipy.sparse.csgraph import maximum_bipartite_matching

    left, right = cKDTree(a.mean(axis=1)), cKDTree(b.mean(axis=1))
    pairs = left.sparse_distance_matrix(right, tolerance+1e-12, output_type="coo_matrix")
    x, y = a[pairs.row], b[pairs.col]
    valid = np.zeros(len(x), dtype=bool)
    for candidate in (y, y[:, ::-1]):
        valid |= (np.linalg.norm(x-candidate, axis=2) <= tolerance).all(axis=1)
    edges = csr_matrix((np.ones(valid.sum()), (pairs.row[valid], pairs.col[valid])), shape=pairs.shape)
    return bool((maximum_bipartite_matching(edges) >= 0).all())


def check_surface_match():
    # Two diagonals of the same square, then a raised corner. The latter
    # has the same vertices and bounds but the diagonals no longer agree.
    points = np.array([[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]])
    a, b = [[0, 1, 2], [0, 2, 3]], [[0, 1, 3], [1, 2, 3]]
    lines = points.reshape(2, 2, 3)
    assert same_lines(lines, lines[::-1, ::-1])
    assert not same_lines(lines, lines[[0, 0]])
    assert not same_lines(lines, lines.transpose(1, 0, 2))
    mesh = points[a]
    assert surface_match(mesh, np.roll(mesh[::-1], 1, axis=1)) == "identical"
    assert surface_match(mesh, points[b]) == "coplanar"
    assert surface_match(mesh, mesh[:, ::-1]) == "different"
    assert surface_match(mesh, mesh[[0, 0]]) == "different"
    points[2, 2] = 0.1
    assert surface_match(points[a], points[b]) == "different"


def align_materials(ref, got):
    # OCCT can round the same colour one float32 step differently when
    # importing a part on its own versus in the full assembly. Require a
    # unique corresponding material and preserve exact discrete settings.
    if ref is None or ref.keys() == got.keys():
        return got
    aligned = {}
    for key, geometry in got.items():
        candidates = []
        for other in ref:
            if key[-2:] != other[-2:]:
                continue
            a = np.array(key[:-2], dtype=np.float32).view(np.uint32).astype(np.int64)
            b = np.array(other[:-2], dtype=np.float32).view(np.uint32).astype(np.int64)
            if np.max(abs(a-b)) <= 1:
                candidates.append(other)
        if len(candidates) != 1 or candidates[0] in aligned:
            return got
        aligned[candidates[0]] = geometry
    return aligned


def check_materials():
    default = appearance({})
    step = np.float32(1.0)
    adjacent = np.nextafter(step, np.float32(0.0))
    expected = {default: None}
    for red, valid in [(adjacent, True), (np.nextafter(adjacent, np.float32(0.0)), False)]:
        candidate = {(red, *default[1:]): None}
        assert (align_materials(expected, candidate) == expected) == valid
    for material in ({"doubleSided": True}, {"pbrMetallicRoughness": {"metallicFactor": 0}}):
        assert align_materials(expected, {appearance(material): None}) != expected


def compare(board, ref, got):
    total = sum(map(len, ref.values()))
    actual = sum(map(len, got.values()))
    shared = placed = bounded = counts = matched = 0
    coplanar = 0
    differences = []
    other = []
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
            surface = True
            if a.surface is not None:
                candidate = align_materials(a.surface, b.surface)
                statuses = [surface_match(a.surface[k], candidate[k]) for k in a.surface.keys() & candidate.keys()]
                surface = a.surface.keys() == candidate.keys() and "different" not in statuses
                coplanar += int(surface and "coplanar" in statuses)
            if not surface:
                if len(differences) < 2 and a.surface.keys() != b.surface.keys():
                    print(name, "expected materials", a.surface.keys()-b.surface.keys(),
                          "extra", b.surface.keys()-a.surface.keys())
                differences.append(name)
            lines = a.other_vertices == b.other_vertices
            if a.lines is not None:
                candidate = align_materials(a.lines, b.lines)
                lines &= a.lines.keys() == candidate.keys() and all(same_lines(v, candidate[k]) for k, v in a.lines.items())
            if not lines:
                other.append(name)
            matched += int(pos and bbox and faces and surface and lines)
    print(board, f"expected={total} actual={actual} matched_refs={shared} origins_1um={placed}",
          f"bounds_10um={bounded} triangle_counts={counts} box_layout={boxes} all={matched}")
    for label, names in (("missing", ref.keys()-got.keys()), ("extra", got.keys()-ref.keys())):
        if names:
            print(label, sorted(names)[:12])
    if coplanar:
        print("coplanar retriangulation", coplanar)
    if differences:
        print("different oriented triangles", len(differences), differences[:12])
    if other:
        print("line geometry or non-triangle counts differ", len(other), other[:12])
    return total == actual == matched


def substrate(scene):
    keys = [key for key in scene if board_label(key)]
    assert len(keys) == 1, ("expected one substrate", keys)
    body, = scene.pop(keys[0])
    faces = np.concatenate(list(body.surface.values()))
    a, b, c = faces.transpose(1, 0, 2)
    volume = np.einsum("ij,ij->", a, np.cross(b-a, c-a)) / 6
    assert volume > 0 and np.isfinite(volume)
    return body.bounds, volume


def run(board, cli, surfaces=False, materials=False, combined=False, drill_origin=False):
    env = dict(os.environ)
    env.pop("BLOOD_KICAD_BRIDGE", None)
    env.pop("BLOOD_KICAD_UNVERIFIED", None)
    env.setdefault("KICAD10_3DMODEL_DIR", str(ORACLE.parent.parent / "share/kicad/3dmodels"))
    with tempfile.TemporaryDirectory() as tmp:
        files = []
        bodies = []
        options = [] if combined else ["--no-board-body"]
        if drill_origin:
            options.append("--drill-origin")
        for tool, name in ((ORACLE, "oracle"), (cli, "native")):
            path = Path(tmp) / (name + ".glb")
            args = [tool, "pcb", "export", "glb", "--subst-models", *options,
                    "--force", "--no-dnp", "-o", path, ROOT / (BOARDS[board] + ".kicad_pcb")]
            p = subprocess.run(args, env=env, capture_output=True)
            if p.returncode:
                raise RuntimeError((tool, p.returncode, p.stderr[-500:]))
            scene = parts(path, surfaces, materials, combined)
            if combined:
                bodies.append(substrate(scene))
            files.append(scene)
        if combined:
            (bounds, volume), (actual, measured) = bodies
            error = np.max(abs(bounds-actual))
            print(board, f"substrate bounds delta {error:.6f} mm, volume {measured:.6f} vs {volume:.6f} mm³")
            assert error < 0.01 and abs(measured-volume) <= volume * 0.001
        return compare(board, *files)


if __name__ == "__main__":
    args = sys.argv[2:]
    materials = "--materials" in args
    surfaces = materials or "--surfaces" in args
    if surfaces:
        check_surface_match()
    if materials:
        check_materials()
    boards = [arg for arg in args if arg not in ("--surfaces", "--materials", "--combined", "--drill-origin")]
    results = [run(b, sys.argv[1], surfaces, materials, "--combined" in args, "--drill-origin" in args)
               for b in boards or BOARDS]
    sys.exit(0 if all(results) else 1)
