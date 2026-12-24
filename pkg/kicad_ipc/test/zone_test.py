"""KOT_PCB_ZONE against KiCad's own api-server: the same boards, the same
requests, and every field of every zone compared.

  zone_test.py SERVER BOARD.kicad_pcb ...   boards are copied, never written"""
import contextlib, os, re, shutil, struct, subprocess, sys, tempfile, time
from concurrent.futures import ThreadPoolExecutor
from kipc import Client, RUNTIME, decode, fields, ld, one, varint

ORACLE = [RUNTIME + "/bin/kicad-cli", "api-server"]
ZONE = "kiapi.board.types.Zone"


@contextlib.contextmanager
def session(argv, board):
    """(client, document specifier, path of the copy)"""
    with tempfile.TemporaryDirectory(prefix="zone-", dir=os.environ.get("BP_TMP") or None) as root:
        stem = os.path.splitext(board)[0]
        for ext in (".kicad_pcb", ".kicad_pro", ".kicad_dru"):
            if os.path.exists(stem + ext):
                shutil.copy(stem + ext, root)
        name = os.path.basename(board)
        path, sock = os.path.join(root, name), os.path.join(root, "s")
        proc = subprocess.Popen(argv + ["--socket", sock, "--parent-pid", str(os.getpid())],
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            c = Client(sock, "agent:zones")
            # Only the reference server needs time before it answers.
            end = time.monotonic() + 10
            while True:
                r = c.send("kiapi.common.commands.OpenDocument", varint(8) + varint(3) + ld(2, path))
                if r[0] != "AS_NOT_READY" or time.monotonic() > end:
                    break
                time.sleep(0.025)
            assert r[0] == "AS_OK", (argv[0], board, r[:2])
            yield c, varint(8) + varint(3) + ld(4, name), path
        finally:
            proc.terminate()
            proc.wait(timeout=10)


def zones(c, doc):
    """{id: message bytes} of GetItems(KOT_PCB_ZONE)."""
    st, words, _, b = c.send("kiapi.common.commands.GetItems", ld(1, ld(1, doc)) + varint(16) + varint(16))
    assert st == "AS_OK", (st, words)
    out = {}
    for n, _, any_ in fields(b):
        if n == 3:
            assert one(any_, 1).decode().endswith(ZONE), one(any_, 1)
            body = one(any_, 2)
            out[one(one(body, 1), 1).decode()] = body
    return out


def bare(b):
    """The message without its parent: KiCad gives each opened board a new id."""
    return b"".join(varint(n << 3 | w) + (varint(len(v)) + v if w == 2 else varint(v) if w == 0 else v)
                    for n, w, v in fields(b) if n != 14)


def words(b):
    return decode(ZONE, bare(b)).split("\n")


def differ(mine, theirs):
    """The first fields two messages disagree in."""
    a, b = words(mine), words(theirs)
    at = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
    return "ours: " + " ".join(" ".join(a[max(0, at - 4):at + 3]).split()) + " | KiCad: " + " ".join(" ".join(b[max(0, at - 4):at + 3]).split())


def compare(mine, theirs):
    bad = ["only in KiCad " + k for k in theirs.keys() - mine.keys()] + ["only in ours " + k for k in mine.keys() - theirs.keys()]
    return bad + [k + " " + differ(mine[k], theirs[k]) for k in theirs if k in mine and bare(mine[k]) != bare(theirs[k])]


def put(b, number, value):
    """Message `b` with field `number` set to `value`, or left out for None."""
    out, done = [], value is None
    for n, w, v in fields(b):
        if n >= number and not done:
            out.append((number, 2 if isinstance(value, bytes) else 0, value))
            done = True
        if n != number:
            out.append((n, w, v))
    if not done:
        out.append((number, 2 if isinstance(value, bytes) else 0, value))
    return b"".join(varint(n << 3 | w) + (varint(len(v)) + v if w == 2 else varint(v) if w == 0 else v) for n, w, v in out)


def nm(v):
    return varint(8) + varint(v)


def shifted(b, dx, dy):
    """A PolySet moved."""
    def vec(v):
        x, y = (n - (1 << 64) if n >> 63 else n for n in (one(v, 1, 0), one(v, 2, 0)))
        return varint(8) + varint(x + dx) + varint(16) + varint(y + dy)
    def node(b):
        if one(b, 2):
            return ld(2, b"".join(ld(k, vec(v)) for k, _, v in fields(one(b, 2))))
        return ld(1, vec(one(b, 1)))
    def line(b):
        return b"".join(ld(1, node(v)) if n == 1 else varint(16) + varint(v) for n, _, v in fields(b))
    return b"".join(ld(1, b"".join(ld(n, line(v)) for n, _, v in fields(p))) for _, _, p in fields(b))


def edits(b):
    """What a client does to a zone, by name."""
    copper = one(b, 6)
    yield "sent back unchanged", b
    yield "moved", put(b, 4, shifted(one(b, 4), 1_000_000, -250_000))
    yield "renamed, first in line", put(put(b, 5, "wärme \"1\"".encode()), 8, 7)
    yield "unfilled", put(b, 9, None)
    if copper:
        c = put(put(put(copper, 2, nm(315_000)), 3, nm(180_000)), 4, 3)
        c = put(put(put(c, 5, 5_000_000_000_000), 11, 3), 12, nm(400_000))
        link = put(put(one(c, 1), 1, 5), 2, ld(1, nm(410_000)) + ld(3, nm(330_000)))
        yield "other copper settings", put(b, 6, put(c, 1, link))
        hatch = ld(1, nm(700_000)) + ld(2, nm(900_000)) + ld(3, b"\x09" + struct.pack("<d", 30.5)) \
            + b"\x21" + struct.pack("<d", 0.1) + b"\x29" + struct.pack("<d", 0.3) + varint(48) + varint(1)
        yield "hatched", put(b, 6, put(put(copper, 6, 2), 7, hatch))
    else:
        yield "other bans", put(b, 7, varint(16) + varint(1) + varint(40) + varint(1) + varint(56) + varint(2) + ld(8, "RF"))
    yield "border", put(b, 11, varint(8) + varint(2) + ld(2, nm(800_000)))


def block(text, uid):
    """The zone's own text in a saved board."""
    at = text.index(f'(uuid "{uid}")')
    start = text.rindex("\n\t(zone", 0, at) + 1
    return text[start:text.index("\n\t)", at) + 3]


def run(argv, board, picked, creating):
    """[(name, status, item bytes, item read back, saved text)]"""
    out = []
    with session(argv, board) as (c, doc, path):
        now = zones(c, doc)
        for uid in picked:
            for i, (name, msg) in enumerate(edits(now[uid])):
                key = uid
                if creating:
                    key = "%08x-0000-4000-8000-%s" % (i + 1, uid[-12:])
                    msg = put(msg, 1, ld(1, key))
                verb = "CreateItems" if creating else "UpdateItems"
                body = ld(1, ld(1, doc)) + ld(2, ld(1, "type.googleapis.com/" + ZONE) + ld(2, msg))
                st, words_, _, r = c.send("kiapi.common.commands." + verb, body)
                row = one(r, 3)
                back = zones(c, doc).get(key, b"")
                st2, _, _, saved = c.send("kiapi.common.commands.SaveDocumentToString", ld(1, doc))
                out.append((name + " " + key, (st, one(one(row, 1), 1, 0), words_ + one(one(row, 1), 2).decode()), one(one(row, 2), 2), back, block(one(saved, 2).decode(), key) if back else ""))
    return out


def plain(text):
    """Saved text without its layout: KiCad's string form is more compact than
    its file. A rule area's copper settings mean nothing; KiCad resets them to
    the project's on every update and this server leaves them alone. The same
    goes for the lock and the smoothing level, which the message cannot carry
    (see `kept`), and KiCad works out its island marks anew."""
    t = re.sub(r"\s+", " ", text).replace("( ", "(").replace(" (", "(").replace(" )", ")")
    t = re.sub(r"\((?:locked|island) yes\)|\(hatch_smoothing_(?:level|value) [^()]*\)", "", t)
    if "(keepout" in t:
        t = re.sub(r"\(connect_pads.*?\)\)|\(connect_pads[^()]*\(clearance [^()]*\)\)|\(min_thickness [^()]*\)|\(fill(?: yes)?(?:\([^()]*\))*\)", "", t)
    return t


def in_use(b):
    """The message without hatch or thieving settings of a zone that has no such
    fill. KiCad remembers those until it closes the file; a file has no place
    for them."""
    copper = one(b, 6)
    if not copper:
        return bare(b)
    # The ratio is saved only while smoothing is on, which no message can ask for.
    copper = put(copper, 7, put(one(copper, 7), 4, None))
    mode = one(copper, 6)
    for number, needs in ((7, 2), (10, 3)):
        if mode != needs:
            copper = put(copper, number, None)
    return bare(put(b, 6, copper))


def kept(server, board, uid, words):
    """An update leaves `words` of the zone's text in place."""
    with session([server], board) as (c, doc, _):
        msg = put(zones(c, doc)[uid], 8, 9)
        st, _, _, r = c.send("kiapi.common.commands.UpdateItems", ld(1, ld(1, doc)) + ld(2, ld(1, "type.googleapis.com/" + ZONE) + ld(2, msg)))
        assert st == "AS_OK" and one(one(one(r, 3), 1), 1) == 1, (st, r)
        _, _, _, saved = c.send("kiapi.common.commands.SaveDocumentToString", ld(1, doc))
        now = block(one(saved, 2).decode(), uid)
        assert "(priority 9)" in now and all(w in now for w in words), now[:900]


def edited(server, board, count=3):
    """Differences after the same edits on both servers, and how many edits."""
    with session(ORACLE, board) as (c, doc, _):
        z = zones(c, doc)
    text = open(board).read()
    ids = sorted((k for k in z if f'(uuid "{k}")' in text), key=lambda k: (len(z[k]), k))
    # One of every kind first, then small to large.
    seen, picked = set(), []
    for k in ids:
        kind = (one(z[k], 2), one(one(z[k], 6), 6), bool(one(z[k], 13)), len(fields(one(one(z[k], 4), 1))) > 1)
        if kind not in seen:
            seen.add(kind)
            picked.append(k)
    picked = (picked + [k for k in ids[::max(1, len(ids) // count)] if k not in picked])[:max(count, len(picked))]
    bad, n = [], 0
    for creating in (False, True):
        for k, m in zip(run(ORACLE, board, picked, creating), run([server], board, picked, creating)):
            n += 1
            what = ("create " if creating else "update ") + k[0]
            if k[1][:2] != m[1][:2]:
                bad.append(f"{what}: status KiCad {k[1]}, ours {m[1]}")
            elif k[1][1] == 1:
                bad += [f"{what}: {w} {differ(in_use(m[i]), in_use(k[i]))}" for w, i in (("reply", 2), ("read back", 3)) if in_use(m[i]) != in_use(k[i])]
                if plain(k[4]) != plain(m[4]):
                    a, b = plain(k[4]), plain(m[4])
                    at = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
                    bad.append(f"{what}: saved text ours ..{b[max(0, at - 60):at + 60]} KiCad ..{a[max(0, at - 60):at + 60]}")
    return bad, n


def refused(server, board):
    """What cannot be stored is refused by row, and nothing is written."""
    with session([server], board) as (c, doc, _):
        z = zones(c, doc)
        uid, msg = next((k, b) for k, b in z.items() if one(b, 6) and one(b, 2) != 4)
        track = one(one(c.send("kiapi.common.commands.GetItems", ld(1, ld(1, doc)) + varint(16) + varint(11))[3], 3), 2)
        ring = one(one(one(msg, 4), 1), 1)
        before = c.send("kiapi.common.commands.SaveDocumentToString", ld(1, doc))[3]
        for verb, what, m, code in [
            ("UpdateItems", "no outline", put(msg, 4, None), 7),
            ("UpdateItems", "two points", put(msg, 4, ld(1, ld(1, b"".join(ld(n, v) for n, _, v in fields(ring)[:2])))), 7),
            ("UpdateItems", "unknown id", put(msg, 1, ld(1, "0" * 8 + "-0000-4000-8000-" + "0" * 12)), 4),
            ("UpdateItems", "id of a track", put(msg, 1, one(track, 1)), 2),
            ("UpdateItems", "not an id", put(msg, 1, ld(1, "zone")), 7),
            ("UpdateItems", "layer the board lacks", put(msg, 3, varint(33)), 7),
            ("UpdateItems", "fill with a hole", put(put(msg, 9, 1), 10, varint(8) + varint(one(msg, 3)[0]) + ld(2, ld(1, ld(1, ring) + ld(2, ring)))), 7),
            ("UpdateItems", "negative clearance", put(msg, 6, put(one(msg, 6), 2, nm(-1))), 7),
            ("CreateItems", "id in use", msg, 3),
        ]:
            if what == "id of a track" and not track:
                continue
            st, words_, _, r = c.send("kiapi.common.commands." + verb, ld(1, ld(1, doc)) + ld(2, ld(1, "type.googleapis.com/" + ZONE) + ld(2, m)))
            assert st == "AS_OK" and one(one(one(r, 3), 1), 1) == code, (what, st, words_, one(one(r, 3), 1))
        assert c.send("kiapi.common.commands.SaveDocumentToString", ld(1, doc))[3] == before, "a refused zone changed the board"
        # Made without an id, then undone by deleting it.
        st, _, _, r = c.send("kiapi.common.commands.CreateItems", ld(1, ld(1, doc)) + ld(2, ld(1, "type.googleapis.com/" + ZONE) + ld(2, put(msg, 1, None))))
        new = one(one(one(one(one(r, 3), 2), 2), 1), 1).decode()
        assert st == "AS_OK" and new and new not in z and new in zones(c, doc)
        by_id = c.send("kiapi.common.commands.GetItemsById", ld(1, ld(1, doc)) + ld(2, ld(1, uid)))
        assert by_id[0] == "AS_OK" and one(one(by_id[3], 3), 2) == msg
        assert c.send("kiapi.common.commands.DeleteItems", ld(1, ld(1, doc)) + ld(2, ld(1, new)))[0] == "AS_OK"
        assert zones(c, doc) == z


def untouched(server, board):
    """A zone sent back as it came leaves the saved file as it was, byte for byte."""
    with session([server], board) as (c, doc, path):
        text = open(path).read()
        ours = {k: b for k, b in zones(c, doc).items() if f'(uuid "{k}")' in text}
        items = b"".join(ld(2, ld(1, "type.googleapis.com/" + ZONE) + ld(2, b)) for b in ours.values())
        st, words_, _, r = c.send("kiapi.common.commands.UpdateItems", ld(1, ld(1, doc)) + items)
        assert st == "AS_OK", (st, words_)
        assert all(one(one(v, 1), 1) == 1 for n, _, v in fields(r) if n == 3)
        st, words_, _, _ = c.send("kiapi.common.commands.SaveDocument", ld(1, doc))
        assert st == "AS_OK", (st, words_)
        now = open(path).read()
        if now != text:
            a, b = now.split("\n"), text.split("\n")
            at = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
            raise AssertionError(f"line {at + 1}: {a[at - 1:at + 2]} was {b[at - 1:at + 2]}")
    return len(ours)


def check(server, board):
    """The report on one board, and whether anything differs."""
    name = os.path.basename(board)
    head = open(board, errors="replace").read()
    legacy = "(tstamp" in head or re.search(r"\n\s*\(net \d+ ", head) is not None
    with session(ORACLE, board) as (c, doc, _):
        theirs = zones(c, doc)
    with session([server], board) as (c, doc, _):
        mine = zones(c, doc)
    bad = compare(mine, theirs)
    said = f"{name}: {len(theirs)} zones"
    if not bad and theirs and not legacy:
        more, n = edited(server, board)
        bad += more
        try:
            said += f", {n} edits as KiCad, {untouched(server, board)} sent back without a change to the file"
        except AssertionError as e:
            bad.append(str(e))
        if any(one(b, 6) and one(b, 2) != 4 for b in mine.values()):
            try:
                refused(server, board)
            except AssertionError as e:
                bad.append("refusals: " + repr(e))
    return "\n".join([said] + ["  FAILED " + b[:700] for b in bad[:8]]), bool(bad)


if __name__ == "__main__":
    with ThreadPoolExecutor(4) as pool:
        reports = list(pool.map(lambda b: check(sys.argv[1], b), sys.argv[2:]))
    print("\n".join(r for r, _ in reports))
    sys.exit(any(b for _, b in reports))
