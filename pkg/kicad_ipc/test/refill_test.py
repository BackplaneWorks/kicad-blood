"""RefillZones against KiCad's own api-server: copper area and island count
of every zone on every layer after both refill the same board.

Fails on a lost or new pour, a total-area error above 0.5%, or any single
connected missing or extra piece above 0.01 mm² in a zone on one layer.
KiCad 17.4's tiled filler sometimes pours into another net's teardrop
clearance. For missing pieces crossing a foreign teardrop clearance, only
discount copper also absent from KiCad's untiled pour. Extra copper and
all other missing pieces still use the normal reference.
Requires Shapely to compare geometry, including holes.

  refill_test.py SERVER BOARD.kicad_pcb ...   boards are copied, never written"""
import os, sys, tempfile, time
from functools import lru_cache
from pathlib import Path
from shapely.geometry import Polygon
from shapely.ops import unary_union
from concurrent.futures import ThreadPoolExecutor
from kipc import fields, ld, one
from zone_test import ORACLE, session, zones


MAX_PIECE_MM2 = 0.01


def signed(v):
    return v - (1 << 64) if v >> 63 else v


def ring(line):
    pts = []
    for n, _, node in fields(line):
        if n == 1:
            p = one(node, 1)
            pts.append((signed(one(p, 1, 0)) / 1e6, signed(one(p, 2, 0)) / 1e6))
    return pts


def copper(polys):
    # KiCad fractures holes into the outline with zero-width bridges.
    # Clean these before the union so a bridge never counts as copper.
    shapes = []
    for p in polys:
        shape = Polygon(ring(one(p, 1)), [ring(h) for k, _, h in fields(p) if k == 2])
        shapes.append(shape if shape.is_valid else shape.buffer(0))
    return unary_union(shapes)


def largest(shape):
    if shape.is_empty:
        return 0.0
    if shape.geom_type == "Polygon":
        return shape.area
    return max((largest(part) for part in getattr(shape, "geoms", ())), default=0.0)


def piece_details(mine, ref, forbidden=None, untiled=None):
    # Never let a gain offset a loss, or discount a whole lost pour.
    missing = ref.difference(mine)
    extra = largest(mine.difference(ref))
    if forbidden is None or mine.is_empty or untiled is None:
        return largest(missing), extra, 0.0, 0

    peak = excused = 0.0
    count = 0
    for part in ([missing] if missing.geom_type == "Polygon" else missing.geoms):
        # Require positive overlap with a real violation in the tiled pour.
        # Minimum-width trimming can also remove its adjoining copper.
        if part.intersection(forbidden).area > 0:
            control = untiled()
            if control is not None and not control.is_empty:
                count += 1
                retained = part.intersection(control)
                excused += part.area - retained.area
                part = retained
        peak = max(peak, largest(part))
    return peak, extra, excused, count


def test_untiled_scope():
    from shapely.geometry import box

    base = box(0, 0, 4, 1)
    near = box(0, 1, 1, 1.04)
    remote = box(3, 1, 4, 1.03)
    extra = box(2, 1, 2.5, 1.05)
    tiled = base.union(near).union(remote)
    mask = box(0, 1, 0.5, 1.04)
    # Untiled also omits the remote tongue and includes extra copper.
    # Neither can affect the comparison outside the qualifying piece.
    m, e, allowed, n = piece_details(base.union(extra), tiled, mask, lambda: base.union(extra))
    assert n == 1 and abs(allowed - near.area) < 1e-10
    assert abs(m - remote.area) < 1e-10 and abs(e - extra.area) < 1e-10
    assert piece_details(base, tiled, mask, lambda: tiled)[0] > MAX_PIECE_MM2
    assert piece_details(Polygon(), tiled, mask, lambda: base)[3] == 0


def pieces(mine, ref):
    return piece_details(mine, ref)[:2]


def clearances(zones, fills):
    """Per reference zone and layer, using its own clearance in nm."""
    drops = {}
    for zone in zones.values():
        if one(zone, 2) != 4:
            continue
        net = one(one(one(zone, 6), 8), 2)
        if not net:
            continue
        for n, _, f in fields(zone):
            if n == 10:
                polys = [p for k, _, p in fields(one(f, 2)) if k == 1]
                drops.setdefault(one(f, 1, 0), []).append((net, copper(polys)))
    masks = {}
    for uid, layer in fills:
        if uid not in zones or layer not in drops:
            continue
        settings = one(zones[uid], 6)
        net = one(one(settings, 8), 2)
        gap = signed(one(one(settings, 2), 1, 0))
        if net and gap > 0:
            other = [shape for name, shape in drops[layer] if name != net]
            if other:
                masks[uid, layer] = unary_union(other).buffer(gap / 1e6, resolution=32)
    return masks


def middle(line):
    """The centre of a ring's box, in steps of 10 um."""
    pts = [one(node, 1) for n, _, node in fields(line) if n == 1 and one(node, 1)]
    xs, ys = ([signed(one(p, k, 0)) for p in pts] for k in (1, 2))
    return (min(xs) + max(xs)) // 20000, (min(ys) + max(ys)) // 20000


def filled(z):
    """{(zone, layer): (islands, geometry)}. A teardrop gets a new id when KiCad
    refills, so it goes by its place."""
    out = {}
    for uid, b in z.items():
        if one(b, 2) == 4:
            uid = "teardrop %d,%d" % middle(one(one(one(b, 4), 1), 1))
        for n, _, f in fields(b):
            if n != 10:
                continue
            polys = [p for k, _, p in fields(one(f, 2)) if k == 1]
            key = uid, one(f, 1, 0)
            out.setdefault(key, []).extend(polys)
    return {k: (len(v), copper(v)) for k, v in out.items()}


def run(argv, board):
    with session(argv, board) as (c, doc, _):
        t = time.monotonic()
        end = t + 120
        while True:
            st, why, _, _ = c.send("kiapi.board.commands.RefillZones", ld(1, doc))
            if st not in ("AS_NOT_READY", "AS_BUSY") or time.monotonic() > end:
                break
            time.sleep(0.05)
        assert st == "AS_OK", (argv[0], board, st, why)
        # KiCad answers before it has finished; its next answer waits.
        while c.send("kiapi.common.commands.GetVersion")[0] != "AS_OK" and time.monotonic() < end:
            time.sleep(0.05)
        raw = zones(c, doc)
        z = filled(raw)
        return z, time.monotonic() - t, clearances(raw, z) if argv == ORACLE else {}


def untiled_fills(board):
    # Isolate the oracle setting from the user's profile and the other runs.
    with tempfile.TemporaryDirectory(prefix="untiled-", dir=os.getenv("BP_TMP")) as root:
        for folder in (Path(root), Path(root) / "10.99"):
            folder.mkdir(exist_ok=True)
            (folder / "kicad_advanced").write_text("ZoneFillTiled=0\n")
        return run(["env", "KICAD_CONFIG_HOME=" + root, *ORACLE], board)[0]


def main(server, boards):
    bad = 0
    with ThreadPoolExecutor(int(os.environ.get("REFILL_JOBS", "3"))) as pool:
        jobs = [(b, pool.submit(run, [server], b), pool.submit(run, ORACLE, b)) for b in boards]
    for b, x, y in jobs:
        name = b.split("/")[-1]
        try:
            (mine, t1, _), (ref, t2, masks) = x.result(), y.result()
        except AssertionError as e:
            print(name, "FAILED", e); bad += 1; continue
        @lru_cache(maxsize=1)
        def control():
            return untiled_fills(b)

        fallbacks = 0
        off, gone = [], []
        excused = 0.0
        worst = (0.0, None, 0.0, 0.0)
        empty = (0, Polygon())
        for k in sorted(mine.keys() | ref.keys()):
            i, actual = mine.get(k, empty)
            j, expected = ref.get(k, empty)
            a, c = actual.area, expected.area
            missing, extra, allowed, count = piece_details(
                actual, expected, masks.get(k), lambda: control().get(k, empty)[1])
            fallbacks += count
            excused += allowed
            if min(a, c) < 0.01 < max(a, c) and max(a, c) > 0.1:
                gone.append(k)
            peak = max(missing, extra)
            if peak > worst[0]:
                worst = (peak, k, missing, extra)
            if peak > MAX_PIECE_MM2 or i != j or abs(a + allowed - c) > max(0.02, 0.002 * c):
                off.append((peak, k, missing, extra, i, a, j, c))
        total = [sum(v[1].area for v in fills.values()) for fills in (mine, ref)]
        over = sum(row[0] > MAX_PIECE_MM2 for row in off)
        wrong = bool(gone or over or abs(total[0] + excused - total[1]) > 0.005 * total[1])
        bad += wrong
        print(f"{name}: {len(ref)} fills, {len(off)} outside tolerance, "
              f"total {total[0]:.2f} / KiCad {total[1]:.2f} mm2, {t1:.2f} s / {t2:.2f} s")
        print(f"   untiled KiCad fallback: {fallbacks} missing pieces, {excused:.6f} mm2 discounted")
        if worst[1] is not None and not off:
            print(f"   worst {worst[1][0]} layer {worst[1][1]}: missing {worst[2]:.8f}, extra {worst[3]:.8f} mm2")
        if wrong:
            print(f"   FAILED: {len(gone)} pours lost or new, fills with a piece > {MAX_PIECE_MM2} mm2: {over}")
        for _, k, missing, extra, i, a, j, c in sorted(off, reverse=True)[:max(4, over)]:
            print(f"   {k[0]} layer {k[1]}: largest missing {missing:.6f}, extra {extra:.6f} mm2, "
                  f"{i} islands {a:.3f} mm2, KiCad {j} islands {c:.3f} mm2")
    return bad


if __name__ == "__main__":
    sys.exit(1 if main(sys.argv[1], sys.argv[2:]) else 0)
