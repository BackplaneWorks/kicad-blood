"""RefillZones against KiCad's own api-server: copper area and island count
of every zone on every layer after both refill the same board.

Fails when a pour is lost or appears, or a board's copper is off by more than
0.5 %. Smaller differences of single pours are printed: the fill engine still
has some, mostly specks under vias of the same net.

KNOWN lists boards the fill engine still gets wrong: they are run and reported,
and do not fail the check. Take a board off the list once it passes.

  refill_test.py SERVER BOARD.kicad_pcb ...   boards are copied, never written"""
import sys, time
from concurrent.futures import ThreadPoolExecutor
from kipc import fields, ld, one
from zone_test import ORACLE, session, zones


KNOWN = {
    "private_band_c_flex.kicad_pcb": "hatched zones are poured solid",
    "private_middle.kicad_pcb": "hatched zones are poured solid or lost",
    "private_pod.kicad_pcb": "one teardrop is lost",
}


def signed(v):
    return v - (1 << 64) if v >> 63 else v


def area(line):
    """Shoelace area in mm2 of a ring of points."""
    pts = []
    for n, _, node in fields(line):
        if n == 1:
            p = one(node, 1)
            pts.append((signed(one(p, 1, 0)) / 1e6, signed(one(p, 2, 0)) / 1e6))
    return abs(sum(a[0] * b[1] - b[0] * a[1] for a, b in zip(pts, pts[1:] + pts[:1]))) / 2


def middle(line):
    """The centre of a ring's box, in steps of 10 um."""
    pts = [one(node, 1) for n, _, node in fields(line) if n == 1 and one(node, 1)]
    xs, ys = ([signed(one(p, k, 0)) for p in pts] for k in (1, 2))
    return (min(xs) + max(xs)) // 20000, (min(ys) + max(ys)) // 20000


def filled(z):
    """{(zone, layer): (islands, mm2)}. A teardrop gets a new id when KiCad
    refills, so it goes by its place."""
    out = {}
    for uid, b in z.items():
        if one(b, 2) == 4:
            uid = "teardrop %d,%d" % middle(one(one(one(b, 4), 1), 1))
        for n, _, f in fields(b):
            if n != 10:
                continue
            polys = [p for k, _, p in fields(one(f, 2)) if k == 1]
            total = sum(area(one(p, 1)) - sum(area(h) for k, _, h in fields(p) if k == 2) for p in polys)
            out[uid, one(f, 1, 0)] = (len(polys), total)
    return out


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
        z = filled(zones(c, doc))
        return z, time.monotonic() - t


def main(server, boards):
    bad = 0
    with ThreadPoolExecutor(3) as pool:
        jobs = [(b, pool.submit(run, [server], b), pool.submit(run, ORACLE, b)) for b in boards]
    for b, x, y in jobs:
        name = b.split("/")[-1]
        try:
            (mine, t1), (ref, t2) = x.result(), y.result()
        except AssertionError as e:
            print(name, "FAILED", e); bad += 1; continue
        off, gone = [], []
        for k in sorted(mine.keys() | ref.keys()):
            (i, a), (j, c) = mine.get(k, (0, 0.0)), ref.get(k, (0, 0.0))
            if min(a, c) < 0.01 < max(a, c) and max(a, c) > 0.1:
                gone.append((k, a, c))
            if i != j or abs(a - c) > max(0.02, 0.002 * c):
                off.append((abs(a - c), k, i, a, j, c))
        print(f"{name}: {len(ref)} fills, {len(off)} differ, total {sum(v[1] for v in mine.values()):.2f} / KiCad {sum(v[1] for v in ref.values()):.2f} mm2, {t1:.2f} s / {t2:.2f} s")
        total = [sum(v[1] for v in x.values()) for x in (mine, ref)]
        wrong = gone or abs(total[0] - total[1]) > 0.005 * total[1]
        if wrong:
            bad += name not in KNOWN
            print("   KNOWN FAILURE, " + KNOWN[name] if name in KNOWN else "   FAILED", "-", len(gone), "pours lost or new", gone[:3])
        elif name in KNOWN:
            print("   passes now: take it off KNOWN")
        for _, k, i, a, j, c in sorted(off, reverse=True)[:4]:
            print(f"   {k[0][:20] if k[0][0] == 't' else k[0][:8]} layer {k[1]}: {i} islands {a:.3f} mm2, KiCad {j} islands {c:.3f} mm2")
    return bad


if __name__ == "__main__":
    sys.exit(1 if main(sys.argv[1], sys.argv[2:]) else 0)
