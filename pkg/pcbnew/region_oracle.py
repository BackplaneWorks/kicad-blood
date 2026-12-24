"""Straighten detours round rigid-flex regions and rule areas with KiCad's OptimizeTracks and with ours.

KiCad's router turns the regions into keepouts, so how far each detour can be pulled in shows where it thinks they are.
Every board has a grid of independent cases: a hole in the copper layer (a flex island, a rule area or, for control,
nothing) and a track that goes round it.

usage: region_oracle.py PROBE [--seed N] [--boards N] [--keep DIR] [--blind]     (PROBE is router_probe.selection.main)"""
import argparse, json, random, re, subprocess, sys, tempfile, time
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.dont_write_bytecode = True
pkg = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(pkg / "kicad_ipc/test"))
from oracle_diff import Side, C, RUNTIME, ld, fields, one

CELL, SIDE, WIDE = 8_000_000, 10, 200_000
mm = lambda v: "%d.%06d" % (v // 10**6, v % 10**6)


def island(r, x, y):
    """A closed outline inside the middle of a cell, and its bounds."""
    lo = lambda: r.randrange(2_500_000, 3_500_000)
    a, b = x + lo(), y + lo()
    c, d = x + CELL - lo(), y + CELL - lo()
    k = r.randrange(200_000, 900_000)
    m = r.choice("box box cut tee slant".split())
    if m == "box":
        p = [(a, b), (c, b), (c, d), (a, d)]
    elif m == "cut":
        p = [(a + k, b), (c - k, b), (c, b + k), (c, d), (a, d), (a, b + k)]
    elif m == "tee":
        p = [(a, b + k), (a + k, b + k), (a + k, b), (c - k, b), (c - k, b + k), (c, b + k), (c, d), (a, d)]
    else:
        p = [(a, b + k), (c, b), (c, d), (a, d)]
    return p, (a, b, c, d)


def make(seed):
    r = random.Random(seed)
    items, holes, regions, cases = [], [], [], []
    for n in range(SIDE * SIDE):
        x, y = n % SIDE * CELL, n // SIDE * CELL
        ring, (a, b, c, d) = island(r, x, y)
        kind = r.choice("region region region area area none".split())
        inner = kind == "region" and r.random() < 0.2
        if kind == "region":
            holes.append(ring)
            regions.append({"id": "i%d" % n, "name": "I%d" % n, "stack_id": "f", "shape": {"outline": ring}})
        elif kind == "area":
            pts = " ".join("(xy %s %s)" % (mm(px), mm(py)) for px, py in ring)
            items.append('(zone (net "") (layer "F.Cu") (uuid "%s") (hatch edge 0.5) (keepout (tracks not_allowed) (vias '
                         'not_allowed) (pads allowed) (copperpour allowed) (footprints allowed)) (polygon (pts %s)))'
                         % (uid(9, n), pts))
        # Out past the hole, across above it and back. The gap to it varies by single nanometres at times.
        gap = WIDE // 2 + r.choice([0, 0, 1, 2, 5, 1000, 150_000, r.randrange(600_000)])
        top, left, right = b - gap, a - gap - r.randrange(500_000), c + gap + r.randrange(500_000)
        low = r.randrange(b + 300_000, d)
        low2 = low if r.random() < 0.5 else r.randrange(b + 300_000, d)
        s, e = left - r.randrange(300_000, 900_000), right + r.randrange(300_000, 900_000)
        path = [(s, low), (left, low), (left, top), (right, top), (right, low2), (e, low2)]
        if r.random() < 0.5:   # 45 degree corners
            q = r.randrange(100_000, 250_000)
            path = path[:2] + [(left, top + q), (left + q, top), (right - q, top), (right, top + q)] + path[4:]
        layer = "In1.Cu" if inner else "F.Cu"
        ids = []
        for i, (p, z) in enumerate(zip(path, path[1:])):
            ids.append(uid(n, i))
            items.append('(segment (start %s %s) (end %s %s) (width 0.2) (layer "%s") (net "N%d") (uuid "%s"))'
                         % (*map(mm, p), *map(mm, z), layer, n, ids[-1]))
        cases.append((kind, inner, ids))
    size = CELL * SIDE
    board = ('(kicad_pcb (version 20260206) (generator "t") (generator_version "10.0") (general (thickness 1.6)) (paper "A2")\n'
             '(layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))\n'
             '(setup)\n(gr_rect (start 0 0) (end %s %s) (stroke (width 0.05) (type default)) (fill no) (layer "Edge.Cuts") '
             '(uuid "%s"))\n%s)\n') % (mm(size), mm(size), uid(8, 0), "\n".join(items))
    stack = lambda i, kind, cu: {"id": i, "name": i, "kind": kind, "copper_layers": cu, "continuity_id": "c",
                                 "materials": [{"id": i + "m", "category": "dielectric", "material": "x", "thickness_nm": 100000,
                                                "min_thickness_nm": 0, "max_thickness_nm": 0}], "layers": []}
    base = {"outline": [[0, 0], [size, 0], [size, size], [0, size]], "holes": holes}
    build = {"schema_version": 1, "stacks": [stack("r", "rigid", [0, 4, 6, 2]), stack("f", "flex", [4, 6])],
             "regions": [{"id": "base", "name": "Base", "stack_id": "r", "shape": base}] + regions}
    return board, build, cases


def wrap(build):
    return {"format": "backplane-kicad-metadata", "version": 1, "items": {"root": {"board_structure": build}}}


def uid(a, b):
    return "%08x-0000-4000-8000-%012x" % (a + 1, b + 1)


def kicad(board, build, ids, root):
    server = Side("k", [RUNTIME + "/bin/kicad-cli", "api-server"], str(root), str(board))
    try:
        Path(server.path + ".backplane.json").write_text(json.dumps(wrap(build)))
        for _ in range(100):
            status, msg, _, _ = server.ask(C + "OpenDocument", b"\x08\x03" + ld(2, server.path))
            if status != "AS_NOT_READY":
                break
            time.sleep(0.05)
        assert status == "AS_OK", msg
        doc = b"\x08\x03" + ld(4, server.file)
        status, msg, _, data = server.ask("kiapi.backplane.OptimizeTracks", ld(1, doc) + b"".join(ld(2, ld(1, i)) for i in ids))
        assert status == "AS_OK", msg
        status, msg, _, reply = server.ask(C + "GetItems", ld(1, ld(1, doc)) + ld(2, b"\x0b"))
        assert status == "AS_OK", msg
        out = {}
        for k, _, v in fields(reply):
            if k == 3:
                m = one(v, 2)
                ends = tuple(sorted(tuple(whole(one(one(m, p), a, 0)) for a in (1, 2)) for p in (2, 3)))
                out[one(one(m, 1), 1).decode()] = ends
        return out
    finally:
        server.p.terminate()
        server.p.wait(10)


def whole(v):
    return v - (1 << 64) if v >= 1 << 63 else v


def by_cell(segments):
    out = {}
    for ends in segments:
        out.setdefault((ends[0][0] // CELL, ends[0][1] // CELL), []).append(ends)
    return {k: sorted(v) for k, v in out.items()}


def one_board(a, seed, root):
    board, build, cases = make(seed)
    at = Path(root) / str(seed)
    at.mkdir(parents=True)
    path = at / "b.kicad_pcb"
    path.write_text(board)
    (at / "b.kicad_pro").write_text("{}")
    if not a.blind:
        Path(str(path) + ".backplane.json").write_text(json.dumps(wrap(build)))
    ids = [c[2][0] for c in cases]
    ref = kicad(path, build, ids, at)
    got = json.loads(subprocess.check_output([a.probe, str(at / "b"), *ids]))
    start = {i: v for i, v in kept(board).items()}
    for i in got["removed"]:
        start.pop(i)
    segs = list(start.values()) + [tuple(sorted((s[k]["x"], s[k]["y"]) for k in ("a", "b"))) for s in got["changed"]]
    mine, theirs, before = by_cell(segs), by_cell(ref.values()), by_cell(kept(board).values())
    rows = []
    for n, (kind, inner, _) in enumerate(cases):
        k = (n % SIDE, n // SIDE)
        rows.append((kind + (" inner" if inner else ""), mine.get(k) == theirs.get(k), theirs.get(k) != before.get(k), seed, n,
                     mine.get(k), theirs.get(k)))
    return rows


def kept(board):
    nm = lambda s: int(s.replace(".", ""))
    return {m[5]: tuple(sorted(((nm(m[1]), nm(m[2])), (nm(m[3]), nm(m[4]))))) for m in re.finditer(
        r'\(segment \(start (\S+) (\S+)\) \(end (\S+) (\S+)\).*?\(uuid "([^"]+)"', board)}


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("probe")
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--boards", type=int, default=4)
    p.add_argument("--keep")
    p.add_argument("--blind", action="store_true", help="keep the regions from our side, which must then differ")
    p.add_argument("--show", type=int, default=5)
    a = p.parse_args()
    with tempfile.TemporaryDirectory() as tmp, ThreadPoolExecutor(2) as pool:
        rows = sum(pool.map(lambda s: one_board(a, s, a.keep or tmp), range(a.seed, a.seed + a.boards)), [])
    tally = Counter((k, same, moved) for k, same, moved, *_ in rows)
    for (k, same, moved), n in sorted(tally.items()):
        print("%-13s %-9s KiCad %-9s %d" % (k, "same" if same else "DIFFERENT", "changed" if moved else "left it", n))
    bad = [r for r in rows if not r[1]]
    for r in bad[:a.show]:
        print(r[0], "seed", r[3], "case", r[4], "\n  ours ", r[5], "\n  KiCad", r[6])
    sys.exit(bool(bad))
