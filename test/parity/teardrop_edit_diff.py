"""Teardrops after single edits, without a refill, against KiCad.

  teardrop_edit_diff.py SERVER BOARD.kicad_pcb ...

KiCad's own api-server and ours get the same edits of a copy of each board: tracks deleted, moved, widened
and added, vias moved and deleted, parts moved and deleted. After each one the teardrops are compared:
layer, net, priority, kind, outline and copper. Then the board is put back.
Teardrops an edit does not reach have to stay as they are, and the tracks and vias have to carry the same nets.
KICAD_RUNTIME names the KiCad, PER the edits of each kind (3), SEED the choice, BATCH how many go in one commit (1), BP_TMP a directory for the copies."""
import os, random, re, shutil, sys, tempfile, time
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "pkg/kicad_ipc/test"))
from kipc import fields, ld, one, varint
from teardrop_refill_diff import blocks, is_drop
from zone_test import ORACLE, session

C = "kiapi.common.commands."
FOOTPRINT, TRACK, VIA = 1, 11, 12


def drops(text):
    out = Counter()
    ring = lambda s: tuple((round(float(x) * 1e6), round(float(y) * 1e6)) for x, y in re.findall(r"\(xy (\S+) ([^)\s]+)\)", s))
    for a, z in blocks(text, ("zone",)):
        head, *fills = text[a:z].split("(filled_polygon")
        if is_drop(head):
            word = lambda k: (re.search(r'\(%s "?([^")]*)"?\)' % k, head) or [0, ""])[1]
            out[word("layer"), word("net"), word("priority"), word("type"), float(word("min_thickness")), ring(head),
                tuple(ring(f) for f in fills)] += 1
    return out


def nets(text):
    out = Counter()
    for a, z in blocks(text, ("segment", "arc", "via")):
        one = text[a:z]
        spots = [(k, round(float(x) * 1e6), round(float(y) * 1e6)) for k, x, y in re.findall(r"\((start|mid|end|at) (\S+) ([^)\s]+)\)", one)]
        net = re.search(r'\(net "([^"]*)"\)', one)
        out[tuple(spots), " ".join(re.search(r"\(layers? ([^)]*)\)", one)[1].split()), net[1] if net else ""] += 1
    return out


def put(message, changes):
    """The message with some of its fields changed."""
    out = b""
    for n, wire, v in fields(message):
        v = changes[n](v) if n in changes else v
        out += varint(n << 3 | wire) + (ld(n, v)[len(varint(n << 3 | 2)):] if wire == 2 else varint(v) if wire == 0 else v)
    return out


def shift(dx, dy):
    return lambda v: b"\x08" + varint(one(v, 1, 0) + dx) + b"\x10" + varint(one(v, 2, 0) + dy)


class Side:
    def __init__(self, client, doc):
        self.client, self.doc, self.head = client, doc, ld(1, ld(1, doc))

    def ask(self, name, payload):
        end = time.monotonic() + 60
        while True:
            status, why, _, reply = self.client.send(C + name, payload)
            if status not in ("AS_BUSY", "AS_NOT_READY") or time.monotonic() > end:
                break
            time.sleep(.03)
        assert status == "AS_OK", (name, status, why)
        return reply

    def text(self):
        return one(self.ask("SaveDocumentToString", ld(1, self.doc)), 2).decode()

    def items(self, kind):
        found = [one(v, 2) for n, _, v in fields(self.ask("GetItems", self.head + ld(2, varint(kind)))) if n == 3]
        return {one(one(v, 1), 1).decode(): v for v in found}


def edits(side, per, seed):
    pick = random.Random(seed)
    some = lambda x: pick.sample(sorted(x), min(per, len(x)))
    tracks, vias, parts = side.items(TRACK), side.items(VIA), side.items(FOOTPRINT)
    move = shift(300000, 200000)
    item = lambda kind, body: side.head + ld(2, ld(1, "type.googleapis.com/kiapi.board.types." + kind) + ld(2, body))
    for name, found in (("track", tracks), ("via", vias), ("part", parts)):
        for u in some(found):
            yield "delete " + name, u, "DeleteItems", side.head + ld(2, ld(1, u))
    for u in some(tracks):
        yield "move track", u, "UpdateItems", item("Track", put(tracks[u], {2: move, 3: move}))
    for u in some(tracks):
        wide = lambda v: b"\x08" + varint(one(v, 1, 0) * 3 // 2)
        yield "widen track", u, "UpdateItems", item("Track", put(tracks[u], {4: wide}))
    for u in some(vias):
        yield "move via", u, "UpdateItems", item("Via", put(vias[u], {2: move}))
    for u in some(parts):
        yield "move part", u, "UpdateItems", item("FootprintInstance", ld(1, one(parts[u], 1)) + ld(2, move(one(parts[u], 2))))
    for u in some(tracks):
        end = one(tracks[u], 3)
        new = {1: lambda v: b"", 2: lambda v: shift(-700000, 500000)(end), 3: lambda v: shift(900000, -400000)(end)}
        yield "add track", u, "CreateItems", item("Track", put(tracks[u], new))


def one_board(server, board, per, seed):
    with tempfile.TemporaryDirectory(prefix="edits-", dir=os.environ.get("BP_TMP") or None) as root:
        # As KiCad writes it, so that both start with the same teardrops.
        copy = Path(root) / Path(board).name
        with session(ORACLE, board) as (client, doc, _):
            copy.write_text(Side(client, doc).text())
        for ext in (".kicad_pro", ".kicad_dru"):
            if Path(board).with_suffix(ext).exists():
                shutil.copy(Path(board).with_suffix(ext), root)
        return edited(server, str(copy), per, seed)


def edited(server, board, per, seed):
    rows = []
    with session(ORACLE, board) as (k, kdoc, _), session([server], board) as (b, bdoc, _):
        kicad, ours = Side(k, kdoc), Side(b, bdoc)
        before = drops(kicad.text())
        if drops(ours.text()) != before:
            return [(board, "opened", "", 0, "the teardrops differ before any edit")]
        todo = list(edits(kicad, per, seed))
        batch = int(os.environ.get("BATCH", "1"))
        if batch > 1:
            random.Random(seed).shuffle(todo)
        for at in range(0, len(todo), batch):
            # Each item once in a commit.
            group = list({e[1]: e for e in todo[at:at + batch]}.values())
            kind, u = "+".join(e[0] for e in group), " ".join(e[1] for e in group)
            for side in (kicad, ours):
                begun = side.ask("BeginCommit", side.head) if batch > 1 else b""
                for e in group:
                    side.ask(e[2], e[3])
                if batch > 1:
                    side.ask("EndCommit", ld(1, one(begun, 1)) + varint(16) + varint(1) + ld(3, "edits") + ld(4, ld(1, side.doc)))
            theirs, mine = kicad.text(), ours.text()
            want, got = drops(theirs), drops(mine)
            changed = sum(((want - before) + (before - want)).values())
            more, less = sum((got - want).values()), sum((want - got).values())
            why = f"teardrops: {more} only ours, {less} only KiCad's" if more or less else ""
            astray = nets(theirs) - nets(mine)
            if astray or nets(mine) - nets(theirs):
                why += f" tracks, vias or their nets: {sum(astray.values())} differ, such as {next(iter(astray), None)}"
            rows.append((Path(board).stem, kind, u, changed, why))
            for side in (kicad, ours):
                side.ask("RevertDocument", ld(1, side.doc))
    return rows


def main(server, *boards):
    per, seed = int(os.environ.get("PER", "3")), int(os.environ.get("SEED", "1"))
    with ThreadPoolExecutor(int(os.environ.get("JOBS", "2"))) as pool:
        rows = [r for found in pool.map(lambda b: one_board(server, b, per, seed), boards) for r in found]
    bad = [r for r in rows if r[4]]
    for r in bad:
        print(*r)
    print(f"{len(rows)} edits, {sum(r[3] > 0 for r in rows)} change teardrops in KiCad, {len(bad)} differ")
    return bool(bad) or not rows


if __name__ == "__main__":
    if len(sys.argv) < 3:
        raise SystemExit(__doc__)
    sys.exit(main(*sys.argv[1:]))
