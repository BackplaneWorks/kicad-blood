#!/usr/bin/env python3
"""Compares a board imported by kicad-blood with the one KiCad makes of the same file.

  import_diff.py OURS.kicad_pcb KICAD.kicad_pcb [--order] [--show N]

Ids are new on every import, so they do not count, nor does the packing of the files kept in the board (their checksums do).
Items are matched as sets; --order also wants the same order. Beside each board, the footprint library made with it and its
table are compared too. Exit code 0 when all is the same, 1 when not.
"""
import os
import re
import sys
from collections import Counter

TOKEN = re.compile(r'\s*(?:([()])|("(?:[^"\\]|\\.)*")|(\|[^|]*\|)|([^\s()"|]+))')


def read(path):
    text = open(path, encoding="utf-8").read()
    stack, at = [[]], 0
    while True:
        m = TOKEN.match(text, at)
        if not m:
            break
        at = m.end()
        if m.group(1) == "(":
            stack.append([])
        elif m.group(1) == ")":
            done = stack.pop()
            stack[-1].append(done)
        else:
            stack[-1].append(m.group(0).strip())
    return stack[0][0]


def plain(t):
    if isinstance(t, str):
        return t
    if t and t[0] == "data" and len(t) > 1:
        return None
    if t and t[0] in ("uuid", "tstamp"):
        return None
    if t and t[0] == "members":
        # Ids are new each time: what a pattern or group holds is told by how many.
        return f"(members {len(t) - 1})"
    if t and t[0] == "path" and len(t) == 2:
        # The sheet's part of the path is a new id each time.
        return "(path " + re.sub(r"^\"/[0-9a-f-]{36}/", '"/SHEET/', t[1]) + ")"
    out = [x for x in map(plain, t) if x is not None]
    return "(" + " ".join(out) + ")"


def label(t):
    name = t[0]
    if name == "footprint":
        ref = [x[2] for x in t if isinstance(x, list) and x[0] == "property" and x[1] == '"Reference"']
        return f"footprint {ref[0] if ref else ''} {t[1]}"
    return name


def compare(ours, theirs, where, show, order):
    """Prints what differs and returns how many items do."""
    a = [x for x in ours if isinstance(x, list) and plain(x)]
    b = [x for x in theirs if isinstance(x, list) and plain(x)]
    wrong = 0
    heads = [x for x in ours if isinstance(x, str)], [x for x in theirs if isinstance(x, str)]
    if heads[0] != heads[1]:
        wrong += 1
        print(f"{where}: {heads[0]} / {heads[1]}")
    pa, pb = [plain(x) or "" for x in a], [plain(x) or "" for x in b]
    if order and pa != pb and Counter(pa) == Counter(pb):
        i = next(i for i in range(len(pa)) if pa[i] != pb[i])
        print(f"{where}: order differs from item {i}: {pa[i][:150]} / {pb[i][:150]}")
        return wrong + 1
    left, right = Counter(pa), Counter(pb)
    more, less = left - right, right - left
    mine = [(x, p) for x, p in zip(a, pa) if more[p] > 0 and not more.subtract([p])]
    his = [(x, p) for x, p in zip(b, pb) if less[p] > 0 and not less.subtract([p])]
    if where.count("/") < 2:
        # Whole parts that go by one name are looked into.
        for x, p in list(mine):
            for y, q in list(his):
                if x[0] == y[0] and x[0] in ("footprint", "setup", "general", "layers", "embedded_files") and label(x) == label(y) and spot(x) == spot(y):
                    mine.remove((x, p))
                    his.remove((y, q))
                    wrong += compare(x, y, f"{where}/{label(x)}", show, order)
                    break
    kinds = Counter((x[0], "ours") for x, _ in mine) + Counter((y[0], "KiCad") for y, _ in his)
    if kinds:
        wrong += max(len(mine), len(his))
        print(f"{where}: " + ", ".join(f"{n} {k} only {w}" for (k, w), n in sorted(kinds.items())))
        for sign, rows in (("  +", mine), ("  -", his)):
            for x, p in rows[:show]:
                print(sign, p[:420])
    return wrong


def spot(t):
    for x in t:
        if isinstance(x, list) and x and x[0] in ("at", "transform"):
            return plain(x)
    return ""


def main():
    args = [x for x in sys.argv[1:] if not x.startswith("--")]
    order = "--order" in sys.argv
    show = 2
    if "--show" in sys.argv:
        show = int(sys.argv[sys.argv.index("--show") + 1])
        args.remove(str(show))
    ours, theirs = args
    wrong = compare(read(ours), read(theirs), "", show, order)
    libs = []
    for f in (ours, theirs):
        folder = os.path.dirname(f) or "."
        # Named after the file that was imported, not after the board made of it.
        found = [x for x in sorted(os.listdir(folder)) if x.endswith("-import-fps.pretty")]
        lib = os.path.join(folder, found[0] if found else "none")
        table = os.path.join(folder, "fp-lib-table")
        libs.append((lib, sorted(os.listdir(lib)) if os.path.isdir(lib) else [], open(table).read() if os.path.isfile(table) else ""))
    if libs[0][2].split() != libs[1][2].split():
        wrong += 1
        print("fp-lib-table differs")
    here, there = set(libs[0][1]), set(libs[1][1])
    if here != there:
        wrong += len(here ^ there)
        print(f"library: only ours {sorted(here - there)[:6]}, only KiCad {sorted(there - here)[:6]}")
    for name in sorted(here & there):
        wrong += compare(read(os.path.join(libs[0][0], name)), read(os.path.join(libs[1][0], name)), "library " + name, show, order)
    print("same" if not wrong else f"{wrong} differences")
    return 1 if wrong else 0


sys.exit(main())
