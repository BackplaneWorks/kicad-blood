"""What both servers say about boards: the commands of board_facts.blood, byte for byte.

usage: python3 facts_diff.py SERVER_BINARY [-v] BOARD.kicad_pcb ..."""
import time
import collections, os, re, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from kipc import *
from oracle_diff import Side
from wire_text import text

C, B = "kiapi.common.commands.", "kiapi.board.commands."


def net_names(board):
    """Some nets of a board: the first few and a few further on."""
    names = sorted(set(re.findall(r'\(net (?:\d+ )?"([^"\\]+)"\)', open(board).read())))
    return names[:6] + names[6::max(1, len(names) // 12)] + ["no such net"]


def requests(file, board):
    """(label, command, request) for a board."""
    doc = varint(8) + varint(3) + ld(4, file)
    yield "stackup", B + "GetBoardStackup", ld(1, doc)
    yield "looks", B + "GetGraphicsDefaults", ld(1, doc)
    yield "rules", B + "GetBoardDesignRules", ld(1, doc)
    yield "nets", B + "GetNets", ld(1, doc)
    for f in ("Default", "*", "P*", "none"): yield f"nets in {f}", B + "GetNets", ld(1, doc) + ld(2, f)
    for net in net_names(board): yield f"class of {net}", B + "GetNetClassForNets", ld(1, ld(2, net))
    for label, kind in (("pads", 2), ("shapes", 3), ("texts", 7), ("footprints", 1), ("images", 4), ("text boxes", 8), ("tables", 9), ("dimensions", 15), ("groups", 17), ("barcodes", 52), ("constraints", 53), ("points", 56), ("generated", 6), ("tracks", 11), ("vias", 12), ("arcs", 13), ("zones", 16), ("drill charts", 57), ("drill maps", 58), ("stackup tables", 60)): yield label, C + "GetItems", ld(1, ld(1, doc)) + varint(16) + varint(kind)
    yield "no such board", B + "GetBoardStackup", ld(1, varint(8) + varint(3) + ld(4, "other.kicad_pcb"))


UUID = re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")


def sorted_maps(rows):
    """Protobuf writes a map in no particular order."""
    out, i = [], 0
    while i < len(rows):
        m = re.match(r"( *)(fields|row_shapes|row_keys)$", rows[i])
        if not m:
            out.append(rows[i])
            i += 1
            continue
        entries = []
        while i < len(rows) and rows[i] == m[0]:
            j = i + 1
            while j < len(rows) and rows[j].startswith(m[1] + "  "):
                j += 1
            entries.append(rows[i:j])
            i = j
        out += [x for e in sorted(entries) for x in e]
    return out


def sorted_members(rows):
    """KiCad keeps the members of groups and tuning patterns in no particular order."""
    out, i = [], 0
    while i < len(rows):
        m = re.match(r"( +)(items|members)\b", rows[i])
        if not m:
            out.append(rows[i])
            i += 1
            continue
        found = []
        while i < len(rows) and re.match(m[1] + m[2] + r"\b", rows[i]):
            j = i + 1
            while j < len(rows) and rows[j].startswith(m[1] + "  "): j += 1
            found.append(rows[i:j])
            i = j
        out += [x for e in (found if any("anchor" in x for e in found for x in e) else sorted(found)) for x in e]
    return out


def lines(kind, data, known):
    """The message's lines, sorted. Ids that are not in the file are KiCad's own inventions, new on every load."""
    try:
        return sorted_members(sorted_maps([UUID.sub(lambda m: m[0] if m[0] in known else "NEW", x) for x in text(kind, data)]))
    except (IndexError, ValueError):
        return [repr(data)]


def one_board(server, board, verbose):
    with tempfile.TemporaryDirectory(prefix="facts") as root:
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
                    return board, [("open " + tag, [words])], 0
            bad, n = [], 0
            for label, name, body in requests(sides[0].file, board):
                n += 1
                k, z = (s.ask(name, body) for s in sides)
                k, z = ((r[0], r[1].replace(s.dir, "DIR"), r[2], r[3].replace(s.dir.encode(), b"DIR")) for r, s in zip((k, z), sides))
                if k == z:
                    continue
                if k[:3] != z[:3]:
                    bad.append((label, [str(k[:3]), str(z[:3])]))
                    continue
                known = set(UUID.findall(open(sides[0].path).read().lower()))
                a, b = lines(k[2], k[3], known), lines(z[2], z[3], known)
                if a == b:
                    continue
                i = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
                bad.append((label, ["line %d of %d/%d" % (i, len(a), len(b)), *("- " + x for x in a[max(0, i - 3):i + 4]), *("+ " + x for x in b[max(0, i - 3):i + 4])]))
            return board, bad, n
        except (EOFError, OSError) as e:
            return board, [("lost", [repr(e)])], 0
        finally:
            for s in sides:
                s.p.kill()
                s.p.wait()


if __name__ == "__main__":
    server, *boards = sys.argv[1:]
    verbose = "-v" in boards
    boards = [b for b in boards if b != "-v"]
    count, total, wrong = collections.Counter(), 0, 0
    with ThreadPoolExecutor(int(os.environ.get("JOBS", "4"))) as pool:
        for board, bad, n in pool.map(lambda b: one_board(server, b, verbose), boards):
            total += n
            wrong += bool(bad)
            for label, words in bad:
                count[label] += 1
                if verbose or count[label] < 3:
                    print("DIFF", label, board, *("\n    " + w for w in words))
    print(f"{len(boards) - wrong} of {len(boards)} boards the same, {total} requests; differing by command: {dict(count)}")
    sys.exit(1 if wrong else 0)
