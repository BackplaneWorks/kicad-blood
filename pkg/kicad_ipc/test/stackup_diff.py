"""What both servers make of a changed stackup: each board's own is sent back with other thicknesses, materials, colours
and finish, and read again, also from the saved file.

usage: python3 stackup_diff.py SERVER_BINARY BOARD.kicad_pcb ..."""
import os, random, re, sys, tempfile, time
from concurrent.futures import ThreadPoolExecutor
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from kipc import *
from oracle_diff import Side
from wire_text import text

C, B = "kiapi.common.commands.", "kiapi.board.commands."


def rebuilt(data, change, path=()):
    """The message with `change(path, number, wire type, value)` applied to every field that is not a message to go into."""
    out = b""
    for n, w, v in fields(data):
        at = path + (n,)
        if at in ((1,), (2,), (3,), (3, 1), (3, 3), (4,), (4, 1), (4, 5), (4, 5, 1), (4, 5, 1, 4), (4, 9), (4, 9, 4), (4, 10)):
            v = rebuilt(v, change, at)
        else:
            v = change(at, v)
        out += ld(n, v) if w == 2 else varint(n << 3 | w) + (varint(v) if w == 0 else v)
    return out


def changes(data):
    rand = random.Random(3)
    yield "as it is", data
    yield "thicker", rebuilt(data, lambda p, v: v + 1000 * rand.randrange(50) if p in ((4, 1, 1), (4, 5, 1, 4, 1), (4, 9, 4, 1)) else v)
    yield "thickness of the layer alone", b"".join(ld(4, ld(9, b"".join(ld(k, x) if t == 2 else data[:0] for k, t, x in fields(one(v, 9)) if k != 4)) + b"".join(ld(k, x) if t == 2 else varint(k << 3 | t) + varint(x) for k, t, x in fields(v) if k != 9)) if n == 4 and any(k == 9 for k, _, _ in fields(v)) else ld(n, v) if w == 2 else varint(n << 3 | w) + varint(v) for n, w, v in fields(data))
    yield "other words", rebuilt(data, lambda p, v: {(1, 1): b"ENIG", (4, 11): b"Blue", (4, 5, 1, 3): b"Rogers \"4350\"", (4, 9, 3): b"Epoxy", (4, 10, 1): b"Ink"}.get(p, v))
    yield "other edge", rebuilt(data, lambda p, v: 3 if p == (3, 1, 1) else v) + ld(3, ld(3, varint(8) + varint(1))) + ld(2, varint(8) + varint(1))
    yield "one short", b"".join(ld(n, v) for i, (n, _, v) in enumerate([f for f in fields(data) if f[0] == 4]) if i)


def one_board(server, board):
    bad, n = [], 0
    with tempfile.TemporaryDirectory(prefix="stack") as root:
        sides = [Side(t, a, root, board) for t, a in (("k", [RUNTIME + "/bin/kicad-cli", "api-server"]), ("b", [server]))]
        try:
            for s in sides:
                for _ in range(40):
                    status, words, _, _ = s.ask(C + "OpenDocument", varint(8) + varint(3) + ld(2, s.path))
                    if "not ready" not in words: break
                    time.sleep(0.5)
                if status != "AS_OK": return board, [("open", [words])], 0
            head = ld(1, varint(8) + varint(3) + ld(4, sides[0].file))
            first = sides[0].ask(B + "GetBoardStackup", head)
            for label, stack in changes(one(first[3], 1)):
                for name, body in ((B + "UpdateBoardStackup", head + ld(2, stack)), (B + "GetBoardStackup", head)):
                    n += 1
                    k, z = (s.ask(name, body) for s in sides)
                    if k == z: continue
                    a, b = ([str(r[:3])] + (text(r[2], r[3]) if r[2] else []) for r in (k, z))
                    i = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
                    bad.append((f"{label}: {name.split('.')[-1]}", [*("- " + x for x in a[max(0, i - 3):i + 4]), *("+ " + x for x in b[max(0, i - 3):i + 4])]))
            return board, bad, n
        except (EOFError, OSError) as e:
            return board, [("lost", [repr(e)])], n
        finally:
            for s in sides:
                s.p.kill()
                s.p.wait()


if __name__ == "__main__":
    server, *boards = sys.argv[1:]
    total = wrong = 0
    with ThreadPoolExecutor(int(os.environ.get("JOBS", "4"))) as pool:
        for board, bad, n in pool.map(lambda b: one_board(server, b), boards):
            total += n
            wrong += bool(bad)
            for label, words in bad[:2]: print("DIFF", label, board, *("\n    " + w for w in words))
    print(f"{len(boards) - wrong} of {len(boards)} boards the same, {total} requests")
    sys.exit(1 if wrong else 0)
