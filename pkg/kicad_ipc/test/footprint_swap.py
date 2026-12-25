"""Placed footprints exchanged for others of the library as the hub does it, on KiCad's own API server and on ours.

A trial of the new footprint is placed in a dropped commit; the placed one then gets its pads, drawings, texts, zones and
models, keeps its fields, and each pad has its net by number. Both boards are then read and saved by KiCad and must be equal.

python3 footprint_swap.py SERVER [every N]     N: our server alone takes every Nth footprint of KiCad's libraries (default: none)
"""
import difflib, re, shutil, struct, subprocess, sys, tempfile, threading, time
from pathlib import Path
from kipc import RUNTIME, fields, ld, one, varint
from footprint_update_diff import C, Side, point, put, raw, signed

PLACE = "kiapi.board.commands.PlaceFootprintFromLibrary"
DEMO = Path(RUNTIME) / "share/kicad/demos/ecc83/ecc83-pp.kicad_pcb"
LIBS = Path(RUNTIME) / "share/kicad/footprints"
# What is done to the part first: turned, or put on the other side.
TURN, BACK = 30.0, "back"
SWAPS = [
    ("R1", "Resistor_SMD:R_0603_1608Metric", []),
    ("R2", "Capacitor_THT:CP_Radial_D10.0mm_P5.00mm", []),
    ("R3", "Package_TO_SOT_SMD:SOT-223-3_TabPin2", [TURN]),
    ("R4", "MountingHole:MountingHole_3.2mm_M3", []),
    ("C1", "Resistor_SMD:R_0603_1608Metric", [BACK]),
    ("C2", "RF_Module:ESP32-WROOM-32", [BACK, TURN]),
    ("U1", "Package_DFN_QFN:QFN-32-1EP_5x5mm_P0.5mm_EP3.45x3.45mm", []),
    ("P1", "TestPoint:TestPoint_Pad_D1.0mm", []),
    ("P2", "Connector_USB:USB_C_Receptacle_HRO_TYPE-C-31-M-12", [TURN]),
]


def items(m):
    return [(one(v, 1).decode().rsplit(".", 1)[1], one(v, 2)) for n, _, v in fields(one(m, 6)) if n == 11]


def pads(m):
    return [(one(v, 3, b"").decode(), one(one(v, 4, b""), 2, b"").decode()) for k, v in items(m) if k == "Pad"]


def spot(m, number):
    """Where the only pad of that number is."""
    at = [one(v, 7) for k, v in items(m) if k == "Pad" and one(v, 3, b"") == number]
    return (signed(one(at[0], 1, 0)), signed(one(at[0], 2, 0))) if len(at) == 1 else None


def trial(s, m, lib):
    nick, name = lib.split(":")
    head = ld(1, ld(1, s.doc))
    commit = one(s.ask("BeginCommit", head), 1)
    st, why, _, b = s.c.send(PLACE, head + ld(2, ld(1, nick) + ld(2, name)) + ld(3, one(m, 2)) + ld(4, one(m, 3)) + raw(5, 0, one(m, 4)))
    s.ask("EndCommit", ld(1, commit) + b"\x10\x02" + ld(4, ld(1, s.doc)))
    assert st == "AS_OK", (lib, st, why)
    return one(one(b, 2), 2)


def prepare(s, ref, what):
    """Turns a part, sending no more than that, or puts it on the back."""
    m = s.footprint(ref)
    if what == BACK:
        s.ask("FlipItems", ld(1, ld(1, s.doc)) + ld(2, one(m, 1)) + raw(3, 0, 1), "kiapi.board.commands.")
    else:
        code = s.update(raw(1, 2, one(m, 1)) + ld(3, raw(1, 1, struct.pack("<d", what))))
        assert code[0] == 1, (ref, code)


def swapped(old, new):
    """`old` as it is with the items of `new`."""
    nets = {}
    for k, v in items(old):
        if k == "Pad":
            nets[one(v, 3, b"")] = one(v, 4, None)
    out = b""
    for n, w, v in fields(one(new, 6)):
        if n == 11:
            kind, body = one(v, 1), one(v, 2)
            if kind.endswith(b".Field"):
                continue
            if kind.endswith(b".Pad") and nets.get(one(body, 3, b"")) is not None:
                net = nets[one(body, 3, b"")]
                v = ld(1, kind) + ld(2, put(body, [4], lambda _: ld(4, net)))
        out += raw(n, w, v)
    for n, w, v in fields(one(old, 6)):
        if n == 11 and one(v, 1).endswith(b".Field"):
            out += raw(n, w, v)
    m = put(put(old, [6], lambda _: ld(6, out)), [2], lambda _: ld(2, one(new, 2)))
    return put(m, [11], lambda _: ld(11, one(new, 11)))


def children(f):
    """The footprint's own words, and those of its children, in an order of their own and without ids."""
    f = re.sub(r'\n\t*\(uuid "[^"]*"\)', "", f)
    # 17.4 gives a free text the angle of its footprint, not the one it was sent (see footprint_update_diff.py).
    f = re.sub(r'(\(fp_text user [^\n]*\n\t*\(at \S+ \S+) \S+\)', r"\1)", f)
    return sorted(re.split(r"\n\t\t(?=\()", f.rstrip().removesuffix(")").rstrip()))


def rounded(lines):
    """Places to 0.01 um: a KiCad 9 board has texts and zones where they are on the board, and turning them back rounds."""
    return sorted(re.sub(r"-?\b\d+(?:\.\d+)?", lambda m: "%.5f" % (float(m[0]) + 1e-9), x).replace("-0.00000", "0.00000") for x in lines)


def by_ref(text):
    out = {}
    for f in re.split(r"\n\t(?=\()", text):
        if f.startswith("(footprint "):
            out[re.search(r'\(property "Reference" "([^"]*)"', f).group(1)] = children(f.removesuffix("\n)"))
    return out


def run(server, td, modern):
    start = td / ("modern" if modern else "old")
    start.mkdir()
    board = start / DEMO.name
    for e in (".kicad_pcb", ".kicad_pro"):
        shutil.copyfile(DEMO.with_suffix(e), board.with_suffix(e))
    if modern:
        subprocess.run([RUNTIME + "/bin/kicad-cli", "pcb", "upgrade", "--force", str(board)], check=True, capture_output=True)
    out, bad = {}, []

    def side(tag, argv):
        s = Side(argv, board, start / tag)
        try:
            s.c.send(C + "LoadAllLibraries", b"")
            for ref, lib, first in SWAPS:
                for what in first:
                    prepare(s, ref, what)
                m = s.footprint(ref)
                new = trial_when_loaded(s, m, lib)
                a, b = spot(m, b"1"), spot(new, b"1")
                if a and b and a != b:
                    at = one(m, 2)
                    here = point(signed(one(at, 1, 0)) + a[0] - b[0], signed(one(at, 2, 0)) + a[1] - b[1])
                    new = trial(s, put(m, [2], here), lib)
                code, why = s.update(swapped(m, new))
                if code != 1:
                    bad.append((tag, ref, lib, code, why))
                    continue
                now = s.footprint(ref)
                nets = dict(pads(m))
                want = sorted((n, nets.get(n, "")) for n, _ in pads(new))
                if sorted(pads(now)) != want:
                    bad.append((tag, ref, lib, "pads", pads(now), want))
                if s.update(now)[0] != 1 or s.footprint(ref) != now:
                    bad.append((tag, ref, lib, "sent back as it was read, it changed"))
            # Its keepout goes with it.
            for what in (75.0, BACK):
                prepare(s, "C2", what)
            text = one(s.ask("SaveDocumentToString", s.doc_body()), 2)
        finally:
            s.proc.kill()
        path = start / (tag + ".kicad_pcb")
        path.write_bytes(text)
        r = subprocess.run([RUNTIME + "/bin/kicad-cli", "pcb", "upgrade", "--force", str(path)], capture_output=True, text=True)
        assert r.returncode == 0, (tag, r.stdout, r.stderr)
        out[tag] = by_ref(path.read_text())

    ts = [threading.Thread(target=side, args=a) for a in (("k", [RUNTIME + "/bin/kicad-cli", "api-server"]), ("b", [server]))]
    for t in ts: t.start()
    for t in ts: t.join()
    for b in bad: print("OFF ", "modern" if modern else "old", *b)
    if len(out) < 2: return 1
    off = len(bad)
    for ref in sorted(out["k"]):
        k, b = out["k"][ref], out["b"].get(ref, [])
        lib = next((l for r, l, _ in SWAPS if r == ref), "untouched")
        same = k == b or not modern and rounded(k) == rounded(b)
        off += not same
        if not same or lib != "untouched": print("same" if same else "OFF ", "modern" if modern else "old", ref, lib, len(k))
        if not same:
            for line in [x for x in difflib.unified_diff(k, b, "KiCad", "ours", n=0, lineterm="")][2:12]:
                print("     ", re.sub(r"\s+", " ", line)[:1200])
    return off


def trial_when_loaded(s, m, lib):
    end = time.monotonic() + 60
    while True:
        try:
            return trial(s, m, lib)
        except AssertionError:
            if time.monotonic() > end: raise
            time.sleep(0.3)


def all_libraries(server, td, step, part, parts):
    """Every `step`th footprint of the libraries, one after another in the place of R1."""
    names = [p.parent.stem + ":" + p.stem for p in sorted(LIBS.glob("*.pretty/*.kicad_mod"))][::step][part::parts]
    s = Side([server], DEMO, td / ("all%d" % part))
    refused, n = [], 0
    try:
        for i, lib in enumerate(names):
            prepare(s, "R1", [0.0, 30.0, 90.0, 211.7][i % 4])
            m = s.footprint("R1")
            try:
                new = trial(s, m, lib)
            except AssertionError as e:
                refused.append((lib, "placing", e))
                continue
            code, why = s.update(swapped(m, new))
            n += 1
            if code != 1:
                refused.append((lib, why))
    finally:
        s.proc.kill()
    return n, refused


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="fps-") as td:
        td, off = Path(td), []
        ts = [threading.Thread(target=lambda m=m: off.append(run(sys.argv[1], td, m))) for m in (True, False)]
        for t in ts: t.start()
        for t in ts: t.join()
        bad = sum(off) + 2 - len(off)
        if len(sys.argv) > 2:
            got = []
            ts = [threading.Thread(target=lambda k=k: got.append(all_libraries(sys.argv[1], td, int(sys.argv[2]), k, 4))) for k in range(4)]
            for t in ts: t.start()
            for t in ts: t.join()
            refused = [r for _, rs in got for r in rs]
            print(sum(n for n, _ in got), "footprints of the libraries swapped in,", len(refused), "refused")
            for r in refused[:40]: print("   ", *r)
            bad += len(refused) + 4 - len(got)
    print("ok" if not bad else "%d off" % bad)
    sys.exit(bool(bad))
