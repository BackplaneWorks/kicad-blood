"""What both servers measure on boards: the areas of items, what points hit, and the outlines of pads.

usage: python3 measures_diff.py SERVER_BINARY [-v] BOARD.kicad_pcb ..."""
import collections, os, random, re, sys, tempfile, time
from concurrent.futures import ThreadPoolExecutor
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from kipc import *
from oracle_diff import Side

C, B = "kiapi.common.commands.", "kiapi.board.commands."
HITS, PADS = int(os.environ.get("HITS", "30")), int(os.environ.get("PADS", "60"))


def items_of(path):
    """{id: kind} of what a board file names."""
    out, stack = {}, []
    for m in re.finditer(r'"(?:[^"\\]|\\.)*"|\(([a-z_0-9]*)|\)', open(path).read()):
        if m[0][0] == "(":
            stack.append(m[1])
            if m[1] in ("uuid", "tstamp"):
                at = m.end()
                u = re.match(r'\s*"?([0-9a-fA-F-]{36})', m.string[at:at + 60])
                if u and len(stack) > 1:
                    out[u[1].lower()] = stack[-2]
        elif m[0] == ")" and stack:
            stack.pop()
    return out


def point(b):
    v = {n: x - (1 << 64) if x >> 63 else x for n, _, x in fields(b)}
    return v.get(1, 0), v.get(2, 0)


def boxes(data):
    ids = [one(v, 1).decode() for n, _, v in fields(data) if n == 1]
    areas = [point(one(v, 1)) + point(one(v, 2)) for n, _, v in fields(data) if n == 2]
    return dict(zip(ids, areas))


def rings(data):
    ids = [one(v, 1).decode() for n, _, v in fields(data) if n == 1]
    lines = [[point(one(p, 1)) for k, _, p in fields(one(v, 1)) if k == 1] for n, _, v in fields(data) if n == 2]
    return dict(zip(ids, lines))


def ask_all(s, name, head, ids, tail, read, refused):
    """The answer for `ids`, without those the server says it cannot do."""
    left = list(ids)
    while left:
        status, words, _, data = s.ask(name, head + b"".join(ld(2, ld(1, i)) for i in left) + tail)
        if status == "AS_OK":
            return read(data)
        m = re.search(r"[0-9a-f]{8}-[0-9a-f-]{27}", words)
        if not m or m[0] not in left:
            refused["%s: %s" % (status, words)] += 1
            return {}
        refused[words.split(m[0])[1].strip(" :")] += 1
        left.remove(m[0])
    return {}


def one_board(server, board):
    refused, bad, n, spent = collections.Counter(), [], 0, [0.0, 0.0]
    with tempfile.TemporaryDirectory(prefix="measures") as root:
        sides = []
        try:
            for tag, argv in (("k", [RUNTIME + "/bin/kicad-cli", "api-server"]), ("b", [server])):
                s = Side(tag, argv, root, board)
                sides.append(s)
                for _ in range(40):
                    status, words, _, _ = s.ask(C + "OpenDocument", varint(8) + varint(3) + ld(2, s.path))
                    if "not ready" not in words:
                        break
                    time.sleep(0.5)
                if status != "AS_OK":
                    return board, [("open " + tag, words)], 0, refused, spent
            kinds = items_of(sides[0].path)
            doc = varint(8) + varint(3) + ld(4, sides[0].file)
            head = ld(1, ld(1, doc))

            def both(name, head, ids, tail, read):
                out = []
                for k in (1, 0):
                    # KiCad is asked only what ours answered.
                    t = time.monotonic()
                    out.append(ask_all(sides[k], name, head, ids if k else [i for i in ids if i in out[0]] or ["0"], tail, read, refused if k else collections.Counter()))
                    spent[k] += time.monotonic() - t
                return out[1], out[0]

            for mode in (1, 2):
                a, b = both(C + "GetBoundingBox", head, list(kinds), varint(24) + varint(mode), boxes)
                n += len(b)
                for i in b:
                    if a.get(i) != b[i]:
                        bad.append(("box %d of %s" % (mode, kinds[i]), "%s %s %s" % (i, a.get(i), b[i])))
                if mode == 1:
                    areas = a
            for mode in (1, 2, 3, 0):
                r = [s.ask(B + "GetBoardBoundingBox", ld(1, doc) + varint(16) + varint(mode)) for s in sides]
                n += 1
                if r[0] != r[1]:
                    if r[1][0] == "AS_UNIMPLEMENTED":
                        refused[r[1][1]] += 1
                    else:
                        bad.append(("board %d" % mode, "%s %s" % tuple([x[0], x[1], point(one(one(x[3], 1), 1)), point(one(one(x[3], 1), 2))] for x in r)))
            rnd = random.Random(1)
            pads = [i for i in kinds if kinds[i] == "pad"]
            for layer in (3, 34):
                a, b = both(B + "GetPadShapeAsPolygon", ld(1, doc), rnd.sample(pads, min(PADS, len(pads))), varint(24) + varint(layer), rings)
                n += len(b)
                for i in b:
                    if a.get(i) != b[i]:
                        same = sorted(a.get(i, [])) == sorted(b[i])
                        bad.append(("outline%s" % (", other start" if same else ""), "%s\n    - %s\n    + %s" % (i, a.get(i, [])[:9], b[i][:9])))
            by = collections.defaultdict(list)
            for i in areas:
                by[kinds[i]].append(i)
            some = [i for k in sorted(by) for i in rnd.sample(by[k], min(len(by[k]), max(3, HITS // len(by))))]
            for i in some:
                x, y, w, h = areas[i]
                slack = rnd.choice((0, 0, 1000, 100000))
                p = rnd.choice(((x + w // 2, y + h // 2), (x + rnd.randint(0, w), y + rnd.randint(0, h)), (x + rnd.randint(0, w), y + rnd.randint(0, h)),
                                (x + w, y + h // 2), (x + w // 7, y + h // 7), (x - 50000, y + h // 3)))
                body = head + ld(2, ld(1, i)) + ld(3, varint(8) + varint(p[0]) + varint(16) + varint(p[1])) + varint(32) + varint(slack)
                r = []
                for k, s in enumerate(sides):
                    t = time.monotonic()
                    r.append(s.ask(C + "HitTest", body))
                    spent[k] += time.monotonic() - t
                if r[1][0] == "AS_UNIMPLEMENTED":
                    refused[r[1][1].split(": ")[-1]] += 1
                    continue
                n += 1
                if r[0] != r[1]:
                    bad.append(("hit on %s" % kinds[i], "%s at %s within %d: %s %s" % (i, p, slack, *(x[1] or x[3] for x in r))))
            return board, bad, n, refused, spent
        except (EOFError, OSError) as e:
            return board, [("lost", repr(e))], n, refused, spent
        finally:
            for s in sides:
                s.p.kill()
                s.p.wait()


if __name__ == "__main__":
    server, *boards = sys.argv[1:]
    verbose = "-v" in boards
    boards = [b for b in boards if b != "-v"]
    count, refused, total, same, spent = collections.Counter(), collections.Counter(), 0, 0, [0.0, 0.0]
    with ThreadPoolExecutor(int(os.environ.get("JOBS", "4"))) as pool:
        for board, bad, n, no, t in pool.map(lambda b: one_board(server, b), boards):
            total += n
            same += not bad
            refused += no
            spent = [a + b for a, b in zip(spent, t)]
            for label, words in bad:
                count[label] += 1
                if verbose or count[label] < 4:
                    print("DIFF", label, board, "\n   ", words, flush=True)
    print("%d of %d boards the same, %d answers; differing: %s; not answered by ours: %s; KiCad %.1f s, ours %.1f s" % (
        same, len(boards), total, dict(count), dict(refused.most_common(20)), *spent))
