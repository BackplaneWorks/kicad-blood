"""RefillZones against KiCad's own api-server: copper area and island count
of every zone on every layer after both refill the same board.

  refill_test.py SERVER BOARD.kicad_pcb ...   boards are copied, never written"""
import sys, time
from concurrent.futures import ThreadPoolExecutor
from kipc import fields, ld, one
from zone_test import ORACLE, session, zones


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


def filled(z):
    """{(zone, layer): (islands, mm2)}"""
    out = {}
    for uid, b in z.items():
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
        off = []
        for k in sorted(mine.keys() | ref.keys()):
            (i, a), (j, c) = mine.get(k, (0, 0.0)), ref.get(k, (0, 0.0))
            if i != j or abs(a - c) > max(0.02, 0.002 * c):
                off.append((abs(a - c), k, i, a, j, c))
        bad += bool(off)
        print(f"{name}: {len(ref)} fills, {len(off)} differ, total {sum(v[1] for v in mine.values()):.2f} / KiCad {sum(v[1] for v in ref.values()):.2f} mm2, {t1:.2f} s / {t2:.2f} s")
        for _, k, i, a, j, c in sorted(off, reverse=True)[:4]:
            print(f"   {k[0][:8]} layer {k[1]}: {i} islands {a:.3f} mm2, KiCad {j} islands {c:.3f} mm2")
    return bad


if __name__ == "__main__":
    sys.exit(1 if main(sys.argv[1], sys.argv[2:]) else 0)
