#!/usr/bin/env python3
"""Polygon operations against KiCad's own Clipper2, ring for ring and point for point.

clipper_diff.py ORIGINAL PORT [CASES] [SEED]
ORIGINAL is test/parity/clipper_probe.cpp built with Clipper2, PORT is pkg/clip_probe.
"""
import math, random, subprocess, sys


def wild(r, span, n):
    return [(r.randint(-span, span), r.randint(-span, span)) for _ in range(n)]


def circle(x, y, d, n, turn=0.0):
    return [(round(x + d * math.cos(turn + k * 2 * math.pi / n)), round(y + d * math.sin(turn + k * 2 * math.pi / n))) for k in range(n)]


def capsule(r, span):
    x, y, u, v = (r.randint(-span, span) for _ in range(4))
    w, n = r.randint(1, max(2, span // 6)), r.choice([4, 8, 16])
    a = math.atan2(v - y, u - x)
    return [(round(u + w * math.cos(a - math.pi / 2 + k * math.pi / n)), round(v + w * math.sin(a - math.pi / 2 + k * math.pi / n))) for k in range(n + 1)] + \
           [(round(x + w * math.cos(a + math.pi / 2 + k * math.pi / n)), round(y + w * math.sin(a + math.pi / 2 + k * math.pi / n))) for k in range(n + 1)]


def box(r, span, grid):
    x, y = r.randint(-span, span) // grid * grid, r.randint(-span, span) // grid * grid
    w, h = r.randint(1, 8) * grid, r.randint(1, 8) * grid
    return [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]


def star(r, x, y, span, n):
    return [(round(x + d * math.cos(k * 2 * math.pi / n)), round(y + d * math.sin(k * 2 * math.pi / n))) for k in range(n) for d in [r.uniform(0.3, 1) * span]]


def area(p):
    return sum(p[i - 1][0] * p[i][1] - p[i][0] * p[i - 1][1] for i in range(len(p)))


def wound(p, up):
    return p if (area(p) >= 0) == up else p[::-1]


def rings(r):
    span = r.choice([5, 20, 300, 10000, 3000000, 200000000])
    kind, out = r.randrange(6), []
    for _ in range(r.choice([1, 1, 2, 3, 6, 15, 40])):
        k = r.randrange(5) if kind == 5 else kind
        if k == 0: p = wild(r, span, r.choice([3, 4, 6, 10, 30]))
        elif k == 1: p = circle(r.randint(-span, span), r.randint(-span, span), r.randint(1, span), r.choice([4, 8, 16, 32, 64]), r.choice([0, math.pi / 16]))
        elif k == 2: p = capsule(r, span)
        elif k == 3: p = box(r, span, max(1, span // 20))
        else: p = star(r, r.randint(-span, span), r.randint(-span, span), span, r.choice([5, 12, 50, 200]))
        out.append(p if kind == 0 else wound(p, r.random() < 0.85))
    return span, out


def put(paths):
    return [len(paths)] + [v for p in paths for v in [len(p)] + [c for q in p for c in q]]


def case(r):
    span, a = rings(r)
    k = r.randrange(10)
    if k < 5: return [1, r.choice([0, 0, 0, 1, 1, 2, 3])] + put(a) + put(rings(r)[1] if r.random() < 0.6 else [])
    corner, by, segs, twice = r.randrange(4), max(1, abs(int(r.choice([0.001, 0.02, 0.1, 0.4]) * span * r.random()))), r.choice([6, 8, 16, 23, 32, 48, 64, 97]), r.randrange(2)
    if k == 9: return [3, corner, by, segs, twice, 1] + put(a[:1])
    if r.random() < 0.5: by = -by
    groups = []
    for p in a:
        p = wound(p, True)
        g = [p]
        if r.random() < 0.4:
            x, y = sum(q[0] for q in p) // len(p), sum(q[1] for q in p) // len(p)
            g += [wound([(x + (q[0] - x) // 3, y + (q[1] - y) // 3) for q in p], False)]
        groups.append(g)
    return [2, corner, by, segs, twice, len(groups)] + [v for g in groups for v in put(g)]


def main():
    old, new = sys.argv[1:3]
    n, seed = int((sys.argv[3:4] or [4000])[0]), int((sys.argv[4:5] or [1])[0])
    r = random.Random(seed)
    cases = [case(r) for _ in range(n)]
    text = "\n".join(" ".join(map(str, c)) for c in cases) + "\n0\n"
    a, b = (subprocess.run([p], input=text, capture_output=True, text=True) for p in (old, new))
    x, y = a.stdout.split("-\n"), b.stdout.split("-\n")
    bad = [i for i in range(n) if i >= len(y) or x[i] != y[i]]
    if b.returncode or bad:
        i = min(bad, key=lambda i: len(cases[i])) if bad else -1
        print(f"FAIL {len(bad)} of {n} cases differ (seed {seed}, port left with {b.returncode}) {b.stderr[-400:]}")
        if i >= 0: print("smallest:", *cases[i][:200], "\nKiCad:", x[i][:600], "\nport: ", (y[i] if i < len(y) else "nothing")[:600])
        print("by kind:", {k: sum(cases[i][0] == k for i in bad) for k in (1, 2, 3)})
        return 1
    print(f"PASS {n} polygon operations equal KiCad's Clipper2 (seed {seed})")


sys.exit(main())
