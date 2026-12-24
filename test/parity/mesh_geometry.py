"""Check native board-only STL and GLB geometry against KiCad's exports."""
from collections import Counter
import json
import math
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile

from compare_parity import BOARDS, ORACLE_CLI


def triangles(path):
    data = path.read_bytes()
    if data.startswith(b"solid "):
        pts = [tuple(map(float, line.split()[1:])) for line in data.splitlines()
               if line.strip().startswith(b"vertex ")]
    elif data.startswith(b"glTF"):
        version, size, length = struct.unpack_from("<III", data, 4)
        assert version == 2 and size == len(data)
        meta = json.loads(data[20:20+length])
        assert len(meta["meshes"]) == 1
        assert all(not any(k in node for k in ("matrix","translation","rotation","scale"))
                   for node in meta["nodes"])

        def read(index):
            acc = meta["accessors"][index]
            view = meta["bufferViews"][acc["bufferView"]]
            offset = 28 + length + view.get("byteOffset", 0) + acc.get("byteOffset", 0)
            fmt = {5126: "<fff", 5125: "<I", 5123: "<H", 5121: "<B"}[acc["componentType"]]
            stride = view.get("byteStride", struct.calcsize(fmt))
            return [struct.unpack_from(fmt, data, offset+i*stride) for i in range(acc["count"])]

        pts = []
        for primitive in meta["meshes"][0]["primitives"]:
            assert primitive.get("mode", 4) == 4
            idx = primitive["attributes"]["POSITION"]
            positions = meta["accessors"][idx]
            vertices = read(idx)
            for axis, coords in enumerate(zip(*vertices)):
                for key, fn in [("min", min), ("max", max)]:
                    assert math.isclose(fn(coords), positions[key][axis], abs_tol=1e-7)
            if "indices" in primitive:
                pts.extend(vertices[j] for j, in read(primitive["indices"]))
            else:
                pts.extend(vertices)
        pts = [(x*1000, -z*1000, y*1000) for x, y, z in pts]
    else:
        assert len(data) == 84 + 50*struct.unpack_from("<I", data, 80)[0]
        pts = [struct.unpack_from("<fff", data, i+j)
               for i in range(84, len(data), 50) for j in (12, 24, 36)]
    assert pts and len(pts)%3 == 0
    return list(zip(*[iter(pts)]*3))


def measure(path, native):
    tris = triangles(path)
    bounds = [(min(c), max(c)) for c in zip(*(v for tri in tris for v in tri))]
    if native:
        edges = Counter((a, b) for t in tris for a, b in zip(t, t[1:]+t[:1]))
        broken = [(a, b) for (a, b), n in edges.items() if a == b or n != 1 or edges[b, a] != 1]
        assert not broken, (path.name, len(broken), broken[:2])
    volume = math.fsum((a[2]+b[2]+c[2])*((b[0]-a[0])*(c[1]-a[1])-(c[0]-a[0])*(b[1]-a[1]))/6
                       for a,b,c in tris)
    assert volume > 0
    return bounds, volume


def check(cli, pcb, root, flags):
    env = os.environ.copy()
    env.pop("BLOOD_KICAD_BRIDGE", None)
    for exe, name in [(ORACLE_CLI, "ref.stl"), (cli, "native.stl"),
                      (ORACLE_CLI, "ref.glb"), (cli, "native.glb")]:
        out = root/name
        subprocess.run([exe, "pcb", "export", out.suffix[1:], "--board-only", "--force", *flags,
                        "-o", out, pcb], env=env, check=True, stdout=subprocess.DEVNULL)
        bounds, vol = measure(out, exe == cli)
        print(pcb.stem, name, bounds, round(vol, 4), flush=True)
        if exe == ORACLE_CLI:
            expected, volume = bounds, vol
        else:
            assert all(abs(a-b) < 0.01 for pair, ref in zip(bounds, expected) for a,b in zip(pair, ref))
            assert math.isclose(vol, volume, rel_tol=0.001)


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("assertions required")
    with tempfile.TemporaryDirectory(dir=os.getenv("BP_TMP", Path.home()/".cache/bp-tmp")) as tmp:
        for _, board, _ in BOARDS:
            for flags in ([], ["--drill-origin"]):
                check(sys.argv[1], Path(board), Path(tmp), flags)
