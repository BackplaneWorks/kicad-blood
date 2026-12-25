"""What both servers find on boards by net, by net class and by connection, and where padstacks have copper.
KiCad gives the items in no particular order, so they are compared as sets.

usage: python3 queries_diff.py SERVER_BINARY [-v] BOARD.kicad_pcb ..."""
import collections, os, random, re, sys, tempfile, time
from concurrent.futures import ThreadPoolExecutor
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from kipc import *
from oracle_diff import Side
from facts_diff import B, C, net_names

IDS = int(os.environ.get("IDS", "12"))


ID = re.compile(rb"[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}")


def ids_of(path):
    """The ids of tracks, arcs, vias, zones and pads, and of a few other things."""
    out = collections.defaultdict(list)
    s = open(path).read()
    stack = []
    for m in re.finditer(r'"(?:[^"\\]|\\.)*"|\(([a-z_0-9]*)|\)', s):
        if m[0][0] == "(":
            stack.append(m[1])
            if m[1] == "uuid" and len(stack) > 1:
                w = re.match(r'\(uuid "?([-0-9a-f]+)', s[m.start():m.start() + 60])
                if w:
                    out[stack[-2]].append(w[1])
        elif m[0] == ")" and stack:
            stack.pop()
    return out


def requests(file, path):
    head = ld(1, ld(1, varint(8) + varint(3) + ld(4, file)))
    kinds = lambda n, ks: b"".join(varint(n << 3) + varint(k) for k in ks)
    for net in net_names(path)[:14]:
        yield "net", B + "GetItemsByNet", head + ld(4, ld(2, net))
    for ks in ((2,), (12, 16), (3,), (1,), (11, 13), (40,)):
        yield f"net, kinds {ks}", B + "GetItemsByNet", head + kinds(2, ks) + b"".join(ld(4, ld(2, n)) for n in net_names(path)[:3])
    yield "net, none", B + "GetItemsByNet", head
    for c in ((), ("Default",), ("Power",), ("no such class",)):
        yield f"class {c}", B + "GetItemsByNetClass", head + b"".join(ld(3, x) for x in c)
    rand, ids = random.Random(5), ids_of(path)
    for kind in ("segment", "arc", "via", "zone", "pad", "gr_line", "gr_text", "footprint"):
        for i in rand.sample(ids[kind], min(IDS if kind != "footprint" else 2, len(ids[kind]))):
            yield f"joined to {kind}", B + "GetConnectedItems", head + ld(2, ld(1, i))
            if kind in ("pad", "via"):
                yield f"joined to {kind}, kinds", B + "GetConnectedItems", head + ld(2, ld(1, i)) + kinds(3, (2, 16))
    yield "joined to nothing", B + "GetConnectedItems", head + ld(2, ld(1, "00000000-0000-0000-0000-000000000000"))
    some = [i for k in ("pad", "via", "segment") for i in rand.sample(ids[k], min(40, len(ids[k])))]
    if some:
        yield "presence", B + "CheckPadstackPresenceOnLayers", ld(1, varint(8) + varint(3) + ld(4, file)) + b"".join(ld(2, ld(1, i)) for i in some) + kinds(3, (3, 4, 5, 34, 39, 40))


def found(name, data):
    if name.endswith("GetItemsResponse"):
        return sorted(v for n, _, v in fields(data) if n == 3)
    return sorted(v if isinstance(v, bytes) else str(v).encode() for n, _, v in fields(data))


def named(v):
    m = re.search(rb"[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}", v)
    k = re.search(rb"kiapi[.\w]*\.(\w+)", v)
    return f"{k[1].decode() if k else ''} {m[0].decode() if m else v!r}"


def one_board(server, board):
    with tempfile.TemporaryDirectory(prefix="queries") as root:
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
                    return board, [("open " + tag, [words])], 0, [0, 0]
            bad, n, took = [], 0, [0.0, 0.0]
            # Ids that are not in the file are new on every load.
            known = set(ID.findall(open(sides[0].path, "rb").read().lower()))
            for label, name, body in requests(sides[0].file, sides[0].path):
                n += 1
                got = []
                for i, s in enumerate(sides):
                    t = time.time()
                    got.append(s.ask(name, body))
                    took[i] += time.time() - t
                k, z = got
                if k[:3] != z[:3]:
                    bad.append((label, [str(k[:3]), str(z[:3])]))
                    continue
                if not k[2]:
                    continue
                a, b = (collections.Counter(ID.sub(lambda m: m[0] if m[0] in known else b"NEW", v) for v in found(r[2], r[3])) for r in (k, z))
                if a != b:
                    bad.append((label, [f"{a.total()} against {b.total()}", *(f"- {named(v)}" for v in list(a - b)[:4]), *(f"+ {named(v)}" for v in list(b - a)[:4])]))
            return board, bad, n, took
        except (EOFError, OSError) as e:
            return board, [("lost", [repr(e)])], 0, [0, 0]
        finally:
            for s in sides:
                s.p.kill()
                s.p.wait()


if __name__ == "__main__":
    server, *boards = sys.argv[1:]
    verbose = "-v" in boards
    boards = [b for b in boards if b != "-v"]
    count, total, wrong, took = collections.Counter(), 0, 0, [0.0, 0.0]
    with ThreadPoolExecutor(int(os.environ.get("JOBS", "4"))) as pool:
        for board, bad, n, t in pool.map(lambda b: one_board(server, b), boards):
            total += n
            wrong += bool(bad)
            took = [x + y for x, y in zip(took, t)]
            for label, words in bad:
                count[label] += 1
                if verbose or count[label] < 4:
                    print("DIFF", label, board, *("\n    " + w for w in words))
    print(f"{len(boards) - wrong} of {len(boards)} boards the same, {total} requests; differing: {dict(count)}; KiCad {took[0]:.1f} s, ours {took[1]:.1f} s")
    sys.exit(1 if wrong else 0)
