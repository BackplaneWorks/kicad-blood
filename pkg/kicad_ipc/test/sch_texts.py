"""Where the texts of schematic items go, and copies made from what GetItems gives, compared with KiCad 17.6.

usage: python3 sch_texts.py SERVER_BINARY"""
import random
import re
import shutil
import struct
import sys
import tempfile
import uuid
from pathlib import Path

from kipc import fields, ld, one, varint
from sch_mirror import DIFFERENCES, REFERENCE, VIDEO, opened, uid
from sch_sheets_test import remade

NAMED = {"symbol": (7, 8, 9, 10, 11, 19), "sheet": (7, 8, 9), "label": (8, 9, 10)}


def signed(n):
    return n - (1 << 64) if n >> 63 else n


def spot(b):
    return signed(one(b, 1, 0)), signed(one(b, 2, 0))


def pos(x, y):
    return b"\x08" + varint(x) + b"\x10" + varint(y)


def packed(rows):
    """The message with these (number, wire type, value) rows; fixed sizes come as their bytes."""
    return b"".join(varint(n << 3 | w) + (varint(v) if w == 0 else varint(len(v)) + v if w == 2 else v) for n, w, v in rows)


def texts(kind, body):
    """Each text of an item: its words, place, angle and whether it shows, with its name and by itself."""
    out = {}
    for n, w, f in fields(body):
        if w == 2 and n in NAMED[kind]:
            t = one(f, 3)
            angle = one(one(one(t, 3), 4), 1)
            out[one(f, 2).decode()] = (one(t, 5).decode(), spot(one(t, 2)), struct.unpack("<d", angle)[0] if angle else 0.0,
                                       one(f, 4, 0), one(f, 5, 0), one(f, 6, 0))
    return out


def shifted(kind, body, dx, dy, turn=None, flip=False):
    """The item as sent by a client that moves it and each text by the same way."""
    place = {"symbol": 3, "sheet": 2}[kind]
    x, y = spot(one(body, place))
    out = []
    for n, w, v in fields(body):
        if n == place:
            v = pos(x + dx, y + dy)
        elif w == 2 and n in NAMED[kind]:
            t = one(v, 3)
            fx, fy = spot(one(t, 2))
            change = {2: pos(fx + dx, fy + dy)}
            if turn is not None:
                style = [(a, b, c) for a, b, c in fields(one(t, 3)) if a != 4] + [(4, 2, b"\x09" + struct.pack("<d", turn))]
                change[3] = packed(style)
            v = remade(v, {3: remade(t, change)})
            if flip:
                shown = one(v, 4, 0)
                v = packed(r for r in fields(v) if r[0] != 4)
                v += b"" if shown else b"\x20\x01"
        out.append((n, w, v))
    return packed(out)


def carried(body, sent):
    """The texts of a symbol as they go along with the place and the turn that are sent for it."""
    def pose(b):
        tf = one(b, 4)
        return (one(tf, 1, 1) - 1) % 4, one(tf, 2, 0), one(tf, 3, 0)

    def turned(x, y, quarters):
        for _ in range(quarters % 4):
            x, y = y, -x
        return x, y
    (x, y), (nx, ny) = spot(one(body, 3)), spot(one(sent, 3))
    was, now = pose(body), pose(sent) if one(sent, 4) else pose(body)
    out = []
    for n, w, v in fields(body):
        if w == 2 and n in NAMED["symbol"]:
            t = one(v, 3)
            fx, fy = spot(one(t, 2))
            fx, fy = (fx - x) * (-1 if was[2] else 1), (fy - y) * (-1 if was[1] else 1)
            fx, fy = turned(fx, fy, now[0] - was[0])
            out.append((n, w, remade(v, {3: remade(t, {2: pos(nx + fx * (-1 if now[2] else 1), ny + fy * (-1 if now[1] else 1))})})))
    return packed(out)


def strip_id(body, new):
    return ld(1, ld(1, new)) + packed(r for r in fields(body) if r[0] != 1)


def items(call, doc, kot):
    result = call("GetItems", ld(1, doc) + b"\x10" + varint(kot))
    return {uid(i): i for n, _, i in fields(result) if n == 3}


def send(call, doc, command, batch):
    result = call(command, ld(1, doc) + b"".join(ld(2, i) for i in batch))
    rows = [row for n, _, row in fields(result) if n == 3]
    assert len(rows) == len(batch)
    for row in rows:
        assert one(one(row, 1), 1) == 1, (command, one(row, 1))
    return [one(row, 2) for row in rows]


def cases(symbols):
    """(name, kind, command, id, body): each from the item as the demo has it."""
    rnd = random.Random(7)
    keys = sorted(symbols)
    for i, key in enumerate(keys):
        body = one(symbols[key], 2)
        x, y = spot(one(body, 3))
        dx, dy = 1270000 * rnd.randint(-8, 8), 1270000 * rnd.randint(1, 8)
        yield "moved alone", key, ld(3, pos(x + dx, y + dy))
        yield "moved with its texts", key, shifted("symbol", body, dx, dy)
        yield "one text moved", key, ld(3, one(body, 3)) + ld(4, one(body, 4)) + ld(7, one(remade(
            shifted("symbol", body, 2540000, -2540000), {}), 7))
        for angle in range(1, 5):
            for mx, my in ((0, 0), (1, 0), (0, 1)):
                if (angle, mx, my) in DIFFERENCES or (i + angle + mx + 2 * my) % 3:
                    continue
                tf = bytes([8, angle, 16, mx, 24, my])
                yield "turned %s" % [angle, mx, my], key, ld(3, pos(x + dx, y + dy)) + ld(4, tf)
        yield "texts turned", key, shifted("symbol", body, 0, 0, turn=90.0)
        yield "texts turned back", key, shifted("symbol", body, 0, 0, turn=0.0)
        yield "texts hidden or shown", key, shifted("symbol", body, 0, 0, flip=True)


def exercise(argv, wanted):
    """What a server answers, reads back and saves for the same requests."""
    seen, notes = {}, []
    with tempfile.TemporaryDirectory() as folder:
        shutil.copytree(VIDEO, folder, dirs_exist_ok=True)
        with opened(argv, folder) as (call, doc):
            symbols = wanted or items(call, doc, 35)
            kind_url = one(next(iter(symbols.values())), 1)
            full = {key: one(i, 2) for key, i in items(call, doc, 35).items()}
            for name, key, body in cases(symbols):
                if argv == REFERENCE:  # it takes a missing part as the default, so what is not sent is sent as it was
                    sent = {n: v for n, _, v in fields(body)}
                    rest = b"".join(ld(n, v) for n, w, v in fields(full[key]) if w == 2 and n in (4, 12, 13) and n not in sent)
                    if not any(n in sent for n in NAMED["symbol"]):
                        rest += carried(full[key], body)
                    elif 1 not in sent:  # one text
                        rest += packed(r for r in fields(full[key]) if r[0] in NAMED["symbol"] and r[0] not in sent)
                    body = body + rest
                item, = send(call, doc, "UpdateItems", [ld(1, kind_url) + ld(2, ld(1, ld(1, key)) + body if one(body, 1) == b"" else body)])
                got = texts("symbol", one(items(call, doc, 35)[key], 2))
                assert texts("symbol", one(item, 2)) == got, ("answer", name, key)
                seen[name, key] = got
                back, = send(call, doc, "UpdateItems", [ld(1, kind_url) + ld(2, full[key])])
                assert texts("symbol", one(back, 2)) == texts("symbol", full[key]), ("back", name, key)
            clones = {}
            for n, key in enumerate(sorted(symbols)):
                new = str(uuid.UUID(int=(0x2222 << 112) + (4 << 76) + (8 << 60) + n))
                body = strip_id(shifted("symbol", one(symbols[key], 2), 0, 254000000), new)
                made, = send(call, doc, "CreateItems", [ld(1, kind_url) + ld(2, body)])
                clones[key] = (uid(made), texts("symbol", one(made, 2)))  # KiCad gives it an id of its own
            read = items(call, doc, 35)
            for new, want in clones.values():
                assert texts("symbol", one(read[new], 2)) == want, ("copy", new)
            call("SaveDocument", doc)
        with opened(REFERENCE, folder) as (call, doc):
            saved = items(call, doc, 35)
            for new, want in clones.values():
                assert texts("symbol", one(saved[new], 2)) == want, ("saved copy", new, want, texts("symbol", one(saved[new], 2)))
            for key in symbols:
                assert texts("symbol", one(saved[key], 2)) == texts("symbol", full[key]), ("saved", key)
    return symbols, seen, {key: want for key, (_, want) in clones.items()}


def places(file):
    """Of each sheet and global label in a file: where it is, and where its texts and pins are."""
    stack, out = [[]], {}
    for quoted, word in re.findall(r'"((?:[^"\\]|\\.)*)"|([()]|[^\s()"]+)', Path(file).read_text()):
        if word == "(":
            stack.append([])
        elif word == ")":
            done = stack.pop()
            stack[-1].append(done)
        else:
            stack[-1].append(word or quoted)
    for item in stack[0][0]:
        if item[0] in ("sheet", "global_label"):
            rows = {(i[0], i[1]): next([float(v) for v in a[1:]] for a in i if a[0] == "at") for i in item if i[0] in ("property", "pin")}
            out[next(i[1] for i in item if i[0] == "uuid")] = [float(v) for v in next(i for i in item if i[0] == "at")[1:]], rows
    return out


def others(argv, demo, name, kot):
    """Moves every sheet or global label of a sheet, and gives the places before and after that are saved."""
    with tempfile.TemporaryDirectory() as folder:
        shutil.copytree(VIDEO.parent / demo, folder, dirs_exist_ok=True)
        before = places(folder + "/" + name + ".kicad_sch")
        with opened(argv, folder, name) as (call, doc):
            for n, (_, item) in enumerate(sorted(items(call, doc, kot).items())):
                body, dx, dy = one(item, 2), 2540000 * (n % 3 - 1), 5080000
                x, y = spot(one(body, 2))
                if kot == 37:  # with everything on it, as a client sends it; its first pin goes up a little
                    body, pins = shifted("sheet", body, dx, dy), 0
                    rows = []
                    for k, w, v in fields(body):
                        if k == 10:
                            px, py = spot(one(v, 2))
                            v = remade(v, {2: pos(px + dx, py + dy - (1270000 if not pins else 0))})
                            pins += 1
                        rows.append((k, w, v))
                    body = packed(rows)
                else:
                    body = remade(body, {2: pos(x + dx, y + dy)})
                send(call, doc, "UpdateItems", [ld(1, one(item, 1)) + ld(2, body)])
            call("SaveDocument", doc)
        return before, places(folder + "/" + name + ".kicad_sch")


if __name__ == "__main__":
    for demo, name, kot in (("video", "video", 37), ("simulation/q17", "Q17ng", 31)):
        before, want = others(REFERENCE, demo, name, kot)
        _, got = others([sys.argv[1]], demo, name, kot)
        moved = [k for k in before if before[k][0] != want[k][0]]
        if kot == 31:  # KiCad's API leaves the references between sheets behind, where the editor's own move takes them along
            for k in moved:
                at, was = want[k][0], before[k][0]
                want[k] = at, {n: [round(v[0] + at[0] - was[0], 4), round(v[1] + at[1] - was[1], 4)] + v[2:] for n, v in before[k][1].items()}
            got = {k: (v[0], {n: [round(x, 4) for x in r] for n, r in v[1].items()}) for k, v in got.items()}
            want = {k: (v[0], v[1]) for k, v in want.items()}
        assert moved and want == got, [(k, before[k], want[k], got[k]) for k in want if want[k] != got[k]][:3]
        print("Passed %d of %s with their texts and pins" % (len(moved), name))
    symbols, reference, copies = exercise(REFERENCE, None)
    _, actual, made = exercise([sys.argv[1]], symbols)
    bad = [(k, {f: (v.get(f), actual[k].get(f)) for f in set(v) | set(actual[k]) if v.get(f) != actual[k].get(f)})
           for k, v in reference.items() if actual[k] != v]
    worse = [(k, v, made[k]) for k, v in copies.items() if made[k] != v]
    for row in bad[:12] + worse[:6]:
        print(row)
    assert not bad and not worse, (len(bad), len(reference), len(worse), len(copies))
    print("Passed %d updates and %d copies, read back and saved as in KiCad" % (len(reference), len(copies)))
