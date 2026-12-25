"""Send the same requests to `kicad-cli api-server` and to the Blood server, each on its own copy of a board, and
compare the answers byte for byte. Only what is random or names the server is normalised: tokens, board and new item
ids, folder names.

usage: python3 oracle_diff.py SERVER_BINARY BOARD.kicad_pcb ..."""
import os, re, shutil, struct, subprocess, sys, tempfile
from collections import Counter
from hashlib import sha256
from kipc import *

C, B = "kiapi.common.commands.", "kiapi.board.commands."
CO = "kiapi.backplane.coedit."
TRACK, VIA, ARC = 11, 12, 13
UUID = re.compile(rb"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")


def uid(n):
    return "0000000%x-1111-4111-8111-111111111111" % n


class Side:
    """One server on its own copy of the project."""
    def __init__(self, tag, argv, root, board):
        self.tag, self.dir = tag, os.path.join(root, tag)
        os.makedirs(self.dir)
        folder, self.file = os.path.split(board)
        self.stem = self.file[:-len(".kicad_pcb")]
        for end in (".kicad_pcb", ".kicad_pro", ".kicad_dru"):
            if os.path.exists(os.path.join(folder, self.stem + end)):
                shutil.copy(os.path.join(folder, self.stem + end), self.dir)
        self.path = os.path.join(self.dir, self.file)
        sock = os.path.join(root, tag + ".sock")
        self.p = subprocess.Popen(argv + ["--socket", sock, "--parent-pid", str(os.getpid())],
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.c, self.d = Client(sock, "agent:one"), Client(sock, "agent:two")
        self.known, self.parent = {}, b""

    def ask(self, name, payload, other=False):
        r = (self.d if other else self.c).send(name, payload)
        return r

    def norm(self, b, sent):
        """Name ids the server made up by order of appearance."""
        b = b.replace(self.dir.encode(), b"DIR")

        def sub(m):
            u = m.group(0)
            if u in sent or u in self.file_ids:
                return u
            return self.known.setdefault(u, b"<%034d>" % len(self.known))
        return UUID.sub(sub, b)

    def close(self):
        try:
            self.c.send("kiapi.backplane.Shutdown")
        except (EOFError, OSError):
            pass
        assert self.p.wait(20) == 0, self.tag


def items(b):
    """{item id: message bytes} and the order of an items reply."""
    out = {}
    for n, _, v in fields(b):
        if n == 3:
            m = one(v, 2)
            out[one(one(m, 1), 1).decode()] = one(v, 1) + b" " + m
    return out


def inventory(reply):
    """Count items by type and distinguish generated copper without relying on regenerated zone UUIDs."""
    result = Counter()
    for number, _, wrapper in fields(reply):
        if number != 3:
            continue
        kind = one(wrapper, 1).decode().rsplit(".", 1)[-1]
        if kind != "Zone":
            result[kind] += 1
            continue
        zone = one(wrapper, 2)
        copper = one(zone, 6)
        net = one(one(copper, 8), 2).decode()
        outline = sha256(one(zone, 4)).hexdigest()[:16]
        result[(kind, one(zone, 2, 0), one(zone, 3), net, one(zone, 8, 0), outline)] += 1
    return result


def settle(b):
    return b.replace(b"\xcf\x24@\x01Z\0", b"\xcf\x24@\x02Z\0")


def main(server, boards):
    import json
    manifest = json.loads(subprocess.check_output([server, "--describe"]))
    bad = total = 0
    for board in boards:
        with tempfile.TemporaryDirectory(prefix="ipcd") as root:
            text = open(board, "rb").read()
            sides = [Side("k", [RUNTIME + "/bin/kicad-cli", "api-server"], root, board), Side("b", [server], root, board)]
            for s in sides:
                s.file_ids = set(UUID.findall(text))
            doc = ld(4, sides[0].file)
            doc = varint(8) + varint(3) + doc
            head = ld(1, ld(1, doc))
            fails = []
            count = 0

            def both(label, name, make, other=False, only_status=False):
                nonlocal count
                count += 1
                got = []
                for s in sides:
                    body = make(s) if callable(make) else make
                    st, words, ty, b = s.ask(name, body, other)
                    ids = set(UUID.findall(body))
                    got.append((st, s.norm(words.encode(), ids), ty, settle(s.norm(b, ids)) if label == "by id" else s.norm(b, ids)))
                a, z = got
                if (a[:3] != z[:3]) if only_status else a != z:
                    fails.append(label)
                    print("  DIFF", label)
                    at = next((i for i, (x, y) in enumerate(zip(a[3], z[3])) if x != y), 0)
                    for g in got:
                        print("     ", g[0], g[1][:200], g[2], len(g[3]), "from", at, g[3][max(0, at - 40):at + 80])
                return got

            status, _, _, caps = sides[1].ask("kiapi.backplane.GetCapabilities", b"")
            assert status == "AS_OK" and manifest["version"] == one(caps, 1).decode()
            assert manifest["capabilities"] == [v.decode() for n, _, v in fields(caps) if n == 5]
            both("ping", C + "Ping", b"")
            def xy(x, y):
                return varint(8) + varint(x) + varint(16) + varint(y)

            def angle(deg):
                return ld(4, b"\x09" + struct.pack("<d", deg))

            italic = (b"\x10\x03\x18\x01" + angle(90) + ld(6, b"\x08" + varint(90000))
                      + b"\x38\x01" + ld(14, xy(1000000, 900000)))
            multi = (angle(30) + b"\x29" + struct.pack("<d", 1.2) + b"\x40\x01\x58\x01\x60\x01"
                     + ld(14, xy(1100000, 1200000)))
            labels = [b"", ld(5, "H"), ld(5, "A{slash}B"),
                      ld(2, xy(200000, -100000)) + ld(3, italic) + ld(5, "µ"),
                      ld(3, multi) + ld(5, "H\nA")]
            for i, sample in enumerate(labels):
                both(f"text extents {i}", C + "GetTextExtents", ld(1, sample))
            box = (ld(2, b"\x08" + varint(100)) + ld(3, xy(5000000, 3000000))
                   + ld(4, ld(6, b"\x08" + varint(20000)) + ld(14, xy(500000, 500000)))
                   + ld(6, "X") + b"\x40\x01")
            both("text and box shapes", C + "GetTextAsShapes",
                 b"".join(ld(1, ld(1, sample)) for sample in labels) + ld(1, ld(2, box)))
            both("no document", C + "GetOpenDocuments", varint(8) + varint(3))
            both("missing", C + "OpenDocument", varint(8) + varint(3) + ld(2, "/nonexistent/none.kicad_pro"), only_status=True)
            both("open", C + "OpenDocument", lambda s: varint(8) + varint(3) + ld(2, s.path))
            both("open again", C + "OpenDocument", lambda s: varint(8) + varint(3) + ld(2, s.path))
            both("documents", C + "GetOpenDocuments", varint(8) + varint(3))
            both("no such document", C + "GetItems", ld(1, ld(1, varint(8) + varint(3) + ld(4, "other.kicad_pcb"))))
            both("unmodified", C + "GetDocumentModifiedState", ld(1, doc))
            both("layers", B + "GetBoardEnabledLayers", ld(1, doc))
            for n in (0, 3, 4, 34, *range(35, 54), 62, 99):
                both(f"layer {n}", B + "GetBoardLayerName", ld(1, doc) + varint(16) + varint(n))
            for name in ("F.Cu", "F.SilkS", "F.Silkscreen", "In12.Cu", "f.cu", "missing"):
                both("lookup " + name, B + "GetBoardLayerByName", ld(1, doc) + ld(2, name))
            for n in range(4):
                both(f"origin {n}", B + "GetBoardOrigin", ld(1, doc) + varint(16) + varint(n))
            both("title", C + "GetTitleBlockInfo", ld(1, doc))
            both("page", C + "GetPageSettings", ld(1, doc))
            both("nets", B + "GetNets", ld(1, doc))
            both("bad request", "kiapi.nothing.Here", b"")
            sizes = []
            for label, kinds in (("tracks", [TRACK]), ("vias", [VIA]), ("arcs", [ARC]), ("all copper", [TRACK, VIA, ARC])):
                k, z = both(label, C + "GetItems", head + ld(2, b"".join(varint(n) for n in kinds)))
                a, b = items(k[3]), items(z[3])
                sizes.append(len(a))
                wrong = [i for i in a if a[i] != b.get(i)]
                if wrong or len(a) != len(b):
                    print("    ", len(a), len(b), "items;", len(wrong), "differ, first:", a.get(wrong[0]) if wrong else "", "\n     ", b.get(wrong[0]) if wrong else "")
            both("holds", CO + "GetHolds", ld(1, doc))
            both("changes", CO + "GetChanges", b"")
            both("selection", C + "GetSelection", head)
            both("selection string", C + "SaveSelectionToString", b"")
            both("parse clipboard", C + "ParseAndCreateItemsFromString", ld(1, doc) + ld(2, "bogus"))
            both("parse unchanged", C + "GetDocumentModifiedState", ld(1, doc))
            both("markers no frame", "kiapi.backplane.embed.GetMarkers", b"")
            both("markers headless", "kiapi.backplane.embed.GetMarkers", varint(8) + varint(1))
            both("markers absent schematic", "kiapi.backplane.embed.GetMarkers", varint(8) + varint(2))

            # One edit of each kind, then the errors around them.
            def item(kind, body):
                return ld(2, ld(1, "type.googleapis.com/kiapi.board.types." + kind) + ld(2, body))
            pos = lambda x, y: varint(8) + varint(x) + varint(16) + varint(y)
            net = ld(2, "GND")
            trk = lambda n, layer=3, w=200000: ld(1, ld(1, uid(n))) + ld(2, pos(1000000, 2000000)) + ld(3, pos(3000000, 2500000)) + ld(4, varint(8) + varint(w)) + varint(48) + varint(layer) + ld(7, net)
            arc = ld(1, ld(1, uid(2))) + ld(2, pos(1000000, 2000000)) + ld(3, pos(2000000, 1000000)) + ld(4, pos(3000000, 2000000)) + ld(5, varint(8) + varint(150000)) + varint(48) + varint(2) + varint(56) + varint(34) + ld(8, net)
            size = lambda n: ld(3, pos(n, n))
            stack = lambda a, b: ld(3, varint(8) + varint(1) + ld(3, varint(8) + varint(a) + varint(16) + varint(b) + size(300000) + varint(32) + varint(1)) + ld(5, varint(8) + varint(3) + varint(16) + varint(1) + size(600000)))
            via = ld(1, ld(1, uid(3))) + ld(2, pos(5000000, 5000000)) + stack(3, 34) + ld(5, net) + varint(48) + varint(1)
            both("create", C + "CreateItems", head + item("Track", trk(1)) + item("Arc", arc) + item("Via", via))
            both("create existing", C + "CreateItems", head + item("Track", trk(1)))
            both("create nowhere", C + "CreateItems", head + item("Track", trk(4, layer=0)))
            both("create odd type", C + "CreateItems", head + item("Net", ld(2, "x")))
            both("create without id", C + "CreateItems", head + item("Track", trk(1)[len(ld(1, ld(1, uid(1)))):]))
            both("update", C + "UpdateItems", head + item("Track", trk(1, 34, 250000)))
            both("update missing", C + "UpdateItems", head + item("Track", trk(9)))
            both("update none", C + "UpdateItems", head)
            both("delete missing", C + "DeleteItems", head + ld(2, ld(1, uid(9))))
            both("delete none", C + "DeleteItems", head)
            # KiCad remembers a new via's pad anchor (field 8) until the file is read again; files cannot say it.
            both("by id", C + "GetItemsById", head + ld(2, ld(1, uid(1))) + ld(2, ld(1, uid(3))) + ld(2, ld(1, uid(9))))
            both("by id, none", C + "GetItemsById", head + ld(2, ld(1, uid(9))))
            both("modified", C + "GetDocumentModifiedState", ld(1, doc))
            both("end nothing", C + "EndCommit", varint(16) + varint(1))
            begun = both("begin", C + "BeginCommit", head)
            both("begin twice", C + "BeginCommit", head)
            both("end wrong", C + "EndCommit", ld(1, ld(1, uid(9))) + varint(16) + varint(1) + ld(4, ld(1, doc)))
            made = {}
            for s in sides:
                back = {v: k for k, v in s.known.items()}
                made[s.tag] = back[one(one((begun[0] if s.tag == "k" else begun[1])[3], 1), 1)]
            first = [i for i in UUID.findall(sides[0].ask(C + "GetItems", head + ld(2, varint(TRACK)))[3])]
            victim = next((i for i in first if i in sides[0].file_ids), None)
            if victim:
                both("delete in commit", C + "DeleteItems", head + ld(2, ld(1, victim)))
            both("another client's end", C + "EndCommit", varint(16) + varint(1), other=True)
            both("end", C + "EndCommit", lambda s: ld(1, ld(1, made[s.tag])) + varint(16) + varint(1) + ld(3, "test"))
            both("save", C + "SaveDocument", ld(1, doc))
            both("saved state", C + "GetDocumentModifiedState", ld(1, doc))
            both("copy", C + "SaveCopyOfDocument", lambda s: ld(1, doc) + ld(2, s.dir + "/copy.kicad_pcb"))
            both("copy again", C + "SaveCopyOfDocument", lambda s: ld(1, doc) + ld(2, s.dir + "/copy.kicad_pcb"))
            both("inject marker", B + "InjectDrcError", ld(1, doc) + ld(3, "test"))
            both("marker dirty", C + "GetDocumentModifiedState", ld(1, doc))
            both("close", C + "CloseDocument", ld(1, doc))

            # KiCad reads both saved files: they must hold the same copper and the same count of everything else.
            count += 1
            seen = []
            for s in sides:
                k = sides[0]
                st = k.ask(C + "OpenDocument", varint(8) + varint(3) + ld(2, s.path))
                assert st[0] == "AS_OK", (s.tag, st)
                m = items(k.ask(C + "GetItems", head + ld(2, varint(TRACK) + varint(VIA) + varint(ARC)))[3])
                every = k.ask(C + "GetItems", head)[3]
                par = {i: UUID.sub(lambda u: u.group(0) if u.group(0) in s.file_ids or u.group(0).startswith(b"0000000") else b"*", v) for i, v in m.items() if i.encode() in s.file_ids or i.startswith("0000000")}
                seen.append((par, len(m), inventory(every), k.ask(B + "GetNets", ld(1, doc))[3].count(b"\x12")))
                k.ask(C + "CloseDocument", ld(1, doc))
            if seen[0] != seen[1]:
                fails.append("reopen")
                left, right = seen
                print("  DIFF reopen: copper counts", left[1], right[1], "net counts", left[3], right[3])
                print("  missing:", (left[2] - right[2]).most_common(3))
                print("  extra:", (right[2] - left[2]).most_common(3))
                print("  changed copper:", [i for i in left[0] if left[0][i] != right[0].get(i)][:3])
            for s in sides:
                s.close()
            print("%-28s %3d/%d requests the same; %d tracks, %d vias, %d arcs" % (sides[0].file, count - len(fails), count, *sizes[:3]))
            bad += len(fails)
            total += count
    print("%d of %d comparisons differ" % (bad, total))
    return bad != 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1], sys.argv[2:]))
