"""Run StartErcTask and StartDrcTask on `kicad-cli api-server` and on the Blood server and compare every marker.

ERC runs twice: on the project as it is on disk and with unsaved edits on the root and on every sub-sheet the
API can reach. Severities must come in KiCad's order; within one, KiCad's order is that of its search tree and is only
noted.

KiCad's api-server says of footprint libraries that are enabled that they are not, until something has loaded them.
Such a row counts only when `kicad-cli pcb drc` has it for the same board too.

usage: python3 check_tasks.py SERVER_BINARY PROJECT_FILE (.kicad_sch or .kicad_pcb) ..."""
from collections import Counter
from pathlib import Path
import json
import re
import shutil
import subprocess
import sys
import tempfile
import time

from kipc import RUNTIME, decode, fields, ld, one, varint
from oracle_diff import C, Side

T, S, P = "kiapi.common.tasks.", "kiapi.schematic.tasks.", "kiapi.board.tasks."
NOT_ENABLED = "is not enabled in the current configuration"
SKIP = {".git", ".history", "node_modules"}


def many(msg, number):
    return [v for n, _, v in fields(msg) if n == number]


class Project(Side):
    """One server on its own copy of the whole project folder."""
    def __init__(self, tag, argv, root, file):
        import os
        from kipc import Client
        self.tag, self.dir = tag, str(Path(root) / tag)
        shutil.copytree(file.parent, self.dir, ignore=lambda d, names: [
            n for n in names if n in SKIP or n.endswith((".step", ".lck", ".zip")) or n.startswith("~")])
        self.path = str(Path(self.dir) / file.name)
        sock = str(Path(root) / (tag + ".sock"))
        self.p = subprocess.Popen(argv + ["--socket", sock, "--parent-pid", str(os.getpid())],
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.c = Client(sock, "agent:one")

    def open(self, kind, path):
        status, words, _, out = self.ask(C + "OpenDocument", varint(8) + varint(kind) + ld(2, path))
        assert status == "AS_OK", (self.tag, status, words)
        return one(out, 1)

    def run(self, start, get, body):
        status, words, _, out = self.ask(start, body)
        if status != "AS_OK":
            return status, words
        token = one(out, 1)
        for _ in range(6000):
            status, words, _, state = self.ask(T + "GetTaskStatus", ld(1, token))
            if status != "AS_BUSY" and one(state, 1, 0) != 1:
                break
            time.sleep(0.01)
        status, words, kind, out = self.ask(get, ld(1, token))
        return (status, words) if status != "AS_OK" else (status, out)

    def stop(self):
        try:
            self.c.send("kiapi.backplane.Shutdown", b"\x08\x01")
        except (EOFError, OSError):
            pass
        self.p.wait(30)


def shown(kind, raw, side):
    return decode(kind, raw).replace(side.dir, "DIR").rstrip()


def command_line(board):
    """What `kicad-cli pcb drc` says about the libraries of the footprints."""
    out = board + ".cli.json"
    subprocess.run([RUNTIME + "/bin/kicad-cli", "pcb", "drc", "--format", "json", "-o", out, board], capture_output=True)
    return {v["description"] for v in json.load(open(out))["violations"] if v["type"] == "lib_footprint_issues"}


def compare(label, name, sides, answers, wrong=lambda row: False):
    kind = "kiapi.schematic.ErcMarker" if "Erc" in name else "kiapi.board.DrcMarker"
    a, b = answers
    if a[0] != "AS_OK" or b[0] != "AS_OK":
        same = a == b
        print("  %-5s %s: %s" % ("same" if same else "DIFF", label, a if same else (a, b)))
        return same
    lists = [[shown(kind, m, s) for m in many(r[1], 1)] for s, r in zip(sides, answers)]
    told = len(lists[0])
    lists[0] = [m for m in lists[0] if not wrong(" ".join(m.split()))]
    # KiCad stops telling a kind after so many: its wrong rows can have taken the place of true ones.
    room = told - len(lists[0])
    for m in list((Counter(lists[1]) - Counter(lists[0])).elements()):
        if room and "DRCET_LIB_FOOTPRINT_ISSUES" in m:
            lists[1].remove(m)
            room -= 1
    counts = [(one(r[1], 2, 0), one(r[1], 3, 0)) for r in answers]
    ranks = [[m.split("severity: ")[-1].split()[0] for m in l] for l in lists]
    same = Counter(lists[0]) == Counter(lists[1]) and ranks[0] == ranks[1] and counts[0] == counts[1]
    print("  %-5s %s: %d markers, ignored and excluded %s" % (
        "same" if same else "DIFF", label, len(lists[0]),
        str(counts[0]) + (", in another order" if same and lists[0] != lists[1] else "")))
    if not same:
        print("        ours: %d markers, ignored and excluded %s" % (len(lists[1]), counts[1]))
        lost, extra = Counter(lists[0]) - Counter(lists[1]), Counter(lists[1]) - Counter(lists[0])
        if not lost and not extra:
            print("        the same markers in another order")
        print("        only KiCad's: %d, only ours: %d" % (sum(lost.values()), sum(extra.values())))
        for title, rows in (("KiCad", lost), ("ours", extra)):
            for row in list(rows)[:2]:
                print("        %s: %s" % (title, " ".join(row.split())[:900]))
    return same


def where(doc, path):
    """The document specifier `doc`, about the sheet at `path`."""
    rest = b"".join(ld(n, v) if w == 2 else varint(n << 3) + varint(v) for n, w, v in fields(doc) if n != 3)
    return rest + (ld(3, path) if path else b"")


def label_item(n, x, y):
    """A local label of ours, far from anything: ERC says it is dangling."""
    from kipc import encode
    raw = encode("kiapi.schematic.types.LocalLabel",
                 'id { value: "%08d-aaaa-4aaa-8aaa-aaaaaaaaaaaa" } position { x_nm: %d y_nm: %d } '
                 'text { text: "UNSAVED_%d" }' % (n, x, y, n))
    return ld(1, "type.googleapis.com/kiapi.schematic.types.LocalLabel") + ld(2, raw)


def export(side, doc, name):
    """The pages of an SVG export, by file name."""
    out = Path(side.dir) / name
    out.mkdir()
    settings = ld(1, doc) + ld(2, str(out))
    status, words, _, reply = side.ask("kiapi.schematic.jobs.RunSchematicJobExportSvg", ld(1, settings))
    assert status == "AS_OK" and one(reply, 1) == 1, (status, words, reply)
    # The title tells when the picture was made.
    return {f.name: re.sub(rb"<title>.*?</title>", b"", f.read_bytes()) for f in out.rglob("*.svg")}


def erc(server, file):
    ok = True
    with tempfile.TemporaryDirectory(prefix="ctasks") as root:
        sides = [Project("ki", [RUNTIME + "/bin/kicad-cli", "api-server"], root, file),
                 Project("bp", [server], root, file)]
        try:
            docs = [s.open(1, s.path) for s in sides]
            go = lambda: [s.run(S + "StartErcTask", S + "GetErcTaskResult", ld(1, d)) for s, d in zip(sides, docs)]
            ok &= compare("saved", "Erc", sides, go())
            clean = export(sides[1], docs[1], "clean")
            # Sub-sheets by their paths, as each server tells them.
            told = [s.ask("kiapi.schematic.commands.GetSchematicHierarchy", ld(1, d)) for s, d in zip(sides, docs)]
            paths = []

            def walk(node):
                paths.append(one(node, 1))
                for c in many(node, 5):
                    walk(c)
            for n in many(told[0][3], 2):
                walk(n)
            put = 0
            for k, path in enumerate(paths[:6]):
                got = []
                for s, d in zip(sides, docs):
                    head = ld(1, where(d, path))
                    got.append(s.ask(C + "CreateItems", ld(1, head) + ld(2, label_item(k + 1, 1270000 * (k + 3), 1270000)))[:2])
                put += got[0] == got[1] == ("AS_OK", "")
                if got[0] != got[1]:
                    print("        edit on sheet", k, got)
            ok &= compare("unsaved edits on %d of %d sheets" % (put, len(paths)), "Erc", sides, go())
            # KiCad's server without a window exports the saved files, so ours is held against itself.
            first = export(sides[1], docs[1], "before")
            assert sides[1].ask(C + "SaveDocument", ld(1, docs[1]))[0] == "AS_OK"
            same = first == export(sides[1], docs[1], "after") and first != clean and len(first) >= 1
            print("  %-5s %d pages exported before saving and after" % ("same" if same else "DIFF", len(first)))
            ok &= same
            assert sides[0].ask(C + "SaveDocument", ld(1, docs[0]))[0] == "AS_OK"
            saved = go()
            ok &= compare("saved with the edits", "Erc", sides, saved)
            for n, path in enumerate(paths[:6]):
                for s, d in zip(sides, docs):
                    s.ask(C + "CreateItems", ld(1, ld(1, where(d, path))) + ld(2, label_item(n + 11, 1270000 * (n + 3), 2540000)))
            states = [[s.ask(C + "GetDocumentModifiedState", ld(1, where(d, p)))[3] for p in [None] + paths[:6]]
                      for s, d in zip(sides, docs)]
            undone = [s.ask(C + "RevertDocument", ld(1, d))[:2] for s, d in zip(sides, docs)]
            states += [[s.ask(C + "GetDocumentModifiedState", ld(1, where(d, p)))[3] for p in [None] + paths[:6]]
                       for s, d in zip(sides, docs)]
            same = states[0] == states[1] and states[2] == states[3] and undone[0] == undone[1]
            print("  %-5s modified before and after revert%s" % ("same" if same else "DIFF", "" if same else ": %s %s" % (states, undone)))
            ok &= same
            # Reverted sheets are what was saved. KiCad's own answer can differ from the one it gave then, as it keeps
            # library symbols it changed: hold ours against its answer for the same files.
            back = go()
            ok &= compare("reverted", "Erc", sides, [saved[0], back[1]])
            if sorted(many(saved[0][1], 1)) != sorted(many(back[0][1], 1)):
                print("        KiCad answers otherwise after the revert than for the same files before")
        finally:
            for s in sides:
                s.stop()
    return ok


def drc(server, file):
    ok = True
    with tempfile.TemporaryDirectory(prefix="ctasks") as root:
        sides = [Project("ki", [RUNTIME + "/bin/kicad-cli", "api-server"], root, file),
                 Project("bp", [server], root, file)]
        try:
            docs = [s.open(3, s.path) for s in sides]
            told = command_line(sides[0].path)
            for label, options in (("plain", b""), ("all track errors", b"\x10\x01"), ("parity", b"\x18\x01"),
                                   ("zones must be filled", b"\x20\x01")):
                got = [s.run(P + "StartDrcTask", P + "GetDrcTaskResult", ld(1, d) + options) for s, d in zip(sides, docs)]
                ok &= compare(label, "Drc", sides, got, lambda row: NOT_ENABLED in row and row.split('description: "')[1].split('" severity')[0].replace("\\'", "'") not in told)
        finally:
            for s in sides:
                s.stop()
    return ok


if __name__ == "__main__":
    server, good, total = sys.argv[1], 0, 0
    for name in sys.argv[2:]:
        file = Path(name).resolve()
        print(file.name)
        total += 1
        good += (erc if file.suffix == ".kicad_sch" else drc)(server, file)
    print("%d of %d files the same" % (good, total))
    sys.exit(good != total)
