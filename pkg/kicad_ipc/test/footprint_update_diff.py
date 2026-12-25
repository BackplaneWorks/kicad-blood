"""The same footprint and pad edits on KiCad's own API server and on ours; the saved footprints must be equal.

But for the angles of texts: 17.4 answers with the angle it was sent and saves another. A field keeps its old one, and a
free text in a footprint whose definition is updated gets the footprint's. Ours must save what it was sent.

python3 footprint_update_diff.py SERVER [BOARD]
"""
import difflib, os, re, shutil, struct, subprocess, sys, tempfile, threading, time
from pathlib import Path
from kipc import RUNTIME, Client, fields, ld, one, varint

C = "kiapi.common.commands."


def raw(num, wire, v):
    if wire == 2:
        return ld(num, v)
    return varint(num << 3 | wire) + (varint(v) if wire == 0 else v)


def put(msg, path, value):
    """`msg` with the field at `path` set. A step is a number, or (number, test) for one of a repeated field."""
    step, rest = path[0], path[1:]
    num, test = step if isinstance(step, tuple) else (step, None)
    out, done = b"", False
    for n, w, v in fields(msg):
        if n == num and not done and (test is None or test(v)):
            done = True
            if rest:
                v = put(v, rest, value)
            else:
                out += value(num)
                continue
        out += raw(n, w, v)
    if not done:
        assert test is None, path
        out += ld(num, put(b"", rest, value)) if rest else value(num)
    return out


def num(v): return lambda n: raw(n, 0, v & (1 << 64) - 1)
def real(v): return lambda n: raw(n, 1, struct.pack("<d", v))
def words(v): return lambda n: ld(n, v)
def point(x, y): return lambda n: ld(n, raw(1, 0, x & (1 << 64) - 1) + raw(2, 0, y & (1 << 64) - 1))
def signed(v): return v - (1 << 64) if v >> 63 else v
def pad(number): return [6, (11, lambda a: one(a, 1).endswith(b".Pad") and one(one(a, 2), 3) == number), 2]
def shift(path, dx, dy):
    def go(m):
        at = m
        for p in path:
            at = next(v for n, _, v in fields(at) if n == (p[0] if isinstance(p, tuple) else p) and (not isinstance(p, tuple) or p[1](v)))
        return put(m, path, point(signed(one(at, 1, 0)) + dx, signed(one(at, 2, 0)) + dy))
    return go
def seq(*steps):
    def go(m):
        for s in steps:
            m = s(m) if callable(s) else put(m, *s)
        return m
    return go


LOOK = [3, 2, 3]
CASES = [
    ("dnp", "R4", seq(([11, 7], num(1)))),
    ("no bom, no position, no dnp", "R4", seq(([11, 7], num(0)), ([11, 4], num(1)), ([11, 5], num(1)))),
    ("value size and bold", "R4", seq(([8] + LOOK + [14], point(800000, 800000)), ([8] + LOOK + [8], num(1)))),
    ("value italic, left, thick", "R1", seq(([8] + LOOK + [7], num(1)), ([8] + LOOK + [2], num(1)), ([8] + LOOK + [6], words(raw(1, 0, 200000))))),
    ("value moved", "R1", shift([8, 3, 2, 2], 1000000, -500000)),
    ("reference hidden", "R1", seq(([7, 4], num(0)))),
    ("reference turned on fab", "R2", seq(([7] + LOOK + [4, 1], real(45.0)), ([7, 3, 3], num(37)))),
    ("turned, its fields sent as they were", "C1", seq(([3, 1], real(90.0)))),
    ("pad teardrop and mask", "U1", seq((pad(b"4") + [14, 1], num(2)), (pad(b"4") + [6, 7, 3, 1, 1], num(50000)), (pad(b"4") + [6, 8, 3, 1, 1], num(50000)))),
    ("pad size and shape", "U1", seq((pad(b"5") + [6, 5, 3], point(2100000, 1900000)), (pad(b"5") + [6, 5, 2], num(2)))),
    ("pad roundrect", "U1", seq((pad(b"6") + [6, 5, 2], num(5)), (pad(b"6") + [6, 5, 4], real(0.3)))),
    ("pad drill, clearance, paste", "U1", seq((pad(b"7") + [6, 3, 3], point(900000, 900000)), (pad(b"7") + [8], words(raw(1, 0, 300000))),
                                             (pad(b"7") + [6, 7, 4, 1, 1], num(-50000)), (pad(b"7") + [6, 8, 4, 1, 1], num(-50000)))),
    ("pad turned and moved", "R3", seq((pad(b"1") + [6, 6, 1], real(30.0)), shift(pad(b"1") + [7], 100000, 200000))),
    ("pad net", "R3", seq((pad(b"2") + [4], words(ld(2, "GND"))))),
]


class Side:
    def __init__(self, argv, board, root):
        root.mkdir()
        for e in (".kicad_pcb", ".kicad_pro"):
            if board.with_suffix(e).exists():
                shutil.copyfile(board.with_suffix(e), root / ("b" + e))
        self.proc = subprocess.Popen(argv + ["--socket", str(root / "s")] + ([] if "api-server" in argv else ["--parent-pid", str(os.getpid())]),
                                     stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.c = Client(str(root / "s"), wait=40)
        end = time.monotonic() + 40
        while True:
            st, why, _, b = self.c.send(C + "OpenDocument", b"\x08\x03" + ld(2, str(root / "b.kicad_pcb")))
            if st != "AS_NOT_READY" or time.monotonic() > end:
                break
            time.sleep(0.05)
        assert st == "AS_OK", (argv[0], st, why)
        self.doc = one(b, 1)

    def ask(self, cmd, body, package=C):
        st, why, _, b = self.c.send(package + cmd, body)
        assert st == "AS_OK", (cmd, st, why)
        return b

    def footprint(self, ref):
        for n, _, v in fields(self.ask("GetItems", ld(1, ld(1, self.doc)) + b"\x10\x01")):
            if n == 3 and one(one(one(one(one(v, 2), 7), 3), 2), 5) == ref.encode():
                return one(v, 2)
        raise KeyError(ref)

    def update(self, m):
        r = self.ask("UpdateItems", ld(1, ld(1, self.doc)) + ld(2, ld(1, "type.googleapis.com/kiapi.board.types.FootprintInstance") + ld(2, m)))
        st = one(one(r, 3), 1)
        return one(st, 1, 0), one(st, 2).decode()

    def saved(self, uid):
        text = one(self.ask("SaveDocumentToString", self.doc_body()), 2).decode()
        for f in re.split(r"\n\t(?=\()", text):
            if f.startswith("(footprint ") and re.search(r'\n\t\t\(uuid "([^"]+)"', f).group(1) == uid:
                self.angles = re.findall(r'\n\t\t\((property "[^"]*"|fp_text)[^\n]*\n(?:\t\t\t[^\n]*\n)*?\t\t\t\(at \S+ \S+ ?(\S*)\)', f)
                f = re.sub(r'(\n\t\t\t\(at \S+ \S+) \S+\)', r'\1)', f)
                f = re.sub(r'\((?:version|generator|generator_version) [^)]*\)', "", f)
                return re.findall(r'"(?:\\.|[^"\\])*"|[()]|[^\s()]+', f)
        raise KeyError(uid)

    def doc_body(self): return self.doc if one(self.doc, 1) == b"" else ld(1, self.doc)


def run(server, board):
    with tempfile.TemporaryDirectory(prefix="fpu-") as td:
        sides = {}
        # Both start from the board as KiCad writes it now, so that only the edits can differ.
        for e in (".kicad_pcb", ".kicad_pro"):
            shutil.copyfile(board.with_suffix(e), Path(td) / ("start" + e))
        board = Path(td) / "start.kicad_pcb"
        subprocess.run([RUNTIME + "/bin/kicad-cli", "pcb", "upgrade", "--force", str(board)], check=True, capture_output=True)
        made = [("k", [RUNTIME + "/bin/kicad-cli", "api-server"]), ("b", [server])]
        ts = [threading.Thread(target=lambda t=t, a=a: sides.__setitem__(t, Side(a, board, Path(td) / t))) for t, a in made]
        for t in ts: t.start()
        for t in ts: t.join()
        bad = 0
        try:
            for name, ref, edit in CASES:
                got = {}
                for t in "kb":
                    s = sides[t]
                    m = s.footprint(ref)
                    st = s.update(edit(m))
                    got[t] = (st[0], s.saved(one(one(m, 1), 1).decode()))
                    if st[0] != 1: print("   ", t, st)
                same = got["k"] == got["b"]
                bad += not same
                print("same" if same else "OFF ", name)
                if not same:
                    k, b = got["k"][1], got["b"][1]
                    for op, a0, a1, b0, b1 in difflib.SequenceMatcher(None, k, b, autojunk=False).get_opcodes():
                        if op != "equal":
                            print("    after", " ".join(k[max(0, a0 - 5):a0]), "| KiCad:", " ".join(k[a0:a1])[:200], "| ours:", " ".join(b[b0:b1])[:200])
                if name == "reference turned on fab" and ('property "Reference"', "45") not in sides["b"].angles:
                    bad += 1
                    print("OFF  the angle ours saved:", sides["b"].angles[:1])
            m = sides["b"].footprint("R4")
            code, why = sides["b"].update(put(m, [12, 3], words(raw(1, 0, 123000))))
            print("refused" if code != 1 else "NOT REFUSED", "a footprint clearance:", why)
            bad += code == 1
        finally:
            for s in sides.values(): s.proc.kill()
    print("ok" if not bad else "%d off" % bad)
    return bad


if __name__ == "__main__":
    board = Path(sys.argv[2]) if len(sys.argv) > 2 else Path(RUNTIME) / "share/kicad/demos/ecc83/ecc83-pp.kicad_pcb"
    sys.exit(bool(run(sys.argv[1], board)))
