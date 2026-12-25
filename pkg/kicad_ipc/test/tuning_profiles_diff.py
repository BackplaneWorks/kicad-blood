"""GetTuningProfiles and SetTuningProfiles: the answers of KiCad and of a server, and what each leaves in the project file.

usage: python3 tuning_profiles_diff.py SERVER_BINARY|- [-v] BOARD.kicad_pcb"""
import json, os, struct, sys, tempfile, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from kipc import *
from oracle_diff import Side
from wire_text import text

C, P = "kiapi.common.commands.", "kiapi.backplane."


def i32(n, v): return varint(n << 3) + varint(v & (2**64 - 1)) if v else b""
def dbl(n, v): return varint(n << 3 | 1) + struct.pack("<d", v)
def track(s="F.Cu", t="", b="In1.Cu", w=200000, g=150000, d=6000):
    return ld(1, s) + ld(2, t) + ld(3, b) + i32(4, w) + i32(5, g) + i32(6, d)
def via(a="F.Cu", b="B.Cu", c="F.Cu", d="B.Cu", e=1234): return ld(1, a) + ld(2, b) + ld(3, c) + ld(4, d) + i32(5, e)
def profile(name="P1", diff=0, z=50.0, f=1e9, tuned=1, mask=0, tracks=(), via_delay=0, vias=(), chain=0):
    return (ld(1, name) + i32(2, diff) + (dbl(3, z) if z is not None else b"") + (dbl(4, f) if f is not None else b"") + i32(5, tuned)
            + i32(6, mask) + b"".join(ld(7, t) for t in tracks) + i32(8, via_delay) + b"".join(ld(9, v) for v in vias) + i32(10, chain))


GOOD = profile(tracks=[track(), track("B.Cu", "In2.Cu", "")], via_delay=77, vias=[via()], chain=88)
BIG = 2**31 - 1
CASES = [("nothing", 1, []), ("one", 1, [GOOD]), ("another", 1, [profile("P2", 1, 100.0, 2.5e9, 0, 1)]), ("the first again", 1, [profile("P1", z=60.0)]),
         ("none, merge", 1, []), ("none, replace", 2, []), ("mode 0", 0, [GOOD]), ("mode 3", 3, [GOOD]), ("two, replace", 2, [profile("Z"), profile("A")]),
         ("the same name twice", 2, [profile("Q"), profile("Q", z=70.0)]), ("no name", 1, [profile("")]), ("blank name", 1, [profile("  ")]),
         ("quoted name", 1, [profile('a"b')]), ("name with spaces around", 1, [profile(" x ")]), ("names that differ in case", 1, [profile("q")])]
for v in (None, 0.0, -1.0, 0.5, 1e9, float("nan"), float("inf")):
    CASES += [(f"impedance {v}", 2, [profile(z=v)]), (f"frequency {v}", 2, [profile(f=v)])]
for l in ("", "F.Cu", "In1.Cu", "In30.Cu", "In31.Cu", "B.Cu", "F.Mask", "Nope", "F.Silkscreen", "Top", "f.cu"):
    CASES += [(f"signal {l}", 2, [profile(tracks=[track(s=l)])]), (f"top {l}", 2, [profile(tracks=[track(t=l)])]), (f"bottom {l}", 2, [profile(tracks=[track(b=l)])]),
              *((f"via {k} {l}", 2, [profile(vias=[via(**{k: l})])]) for k in "abcd")]
for v in (0, -1, 1, BIG, -BIG):
    CASES += [(f"width {v}", 2, [profile(tracks=[track(w=v)])]), (f"gap {v}", 2, [profile(tracks=[track(g=v)])]), (f"gap {v}, differential", 2, [profile(diff=1, tracks=[track(g=v)])]),
              (f"delay {v}", 2, [profile(tracks=[track(d=v)])]), (f"via delay {v}", 2, [profile(via_delay=v)]), (f"via override {v}", 2, [profile(vias=[via(e=v)])]), (f"chain {v}", 2, [profile(chain=v)])]
CASES += [("a layer twice", 2, [profile(tracks=[track(), track(w=5)])]), ("an override twice", 2, [profile(vias=[via(), via(e=9)])]), ("a via back", 2, [profile(vias=[via(), via("B.Cu", "F.Cu", "F.Cu", "B.Cu")])]),
          ("a via of other layers", 2, [profile(vias=[via(), via(d="In1.Cu")])]), ("a via back both ways", 2, [profile(vias=[via(), via("F.Cu", "B.Cu", "B.Cu", "F.Cu")])]),
          ("good then bad", 1, [profile("New"), profile("")]), ("via from and to the same", 2, [profile(vias=[via(b="F.Cu")])]), ("last", 2, [GOOD, profile("P2")])]


def run(argv, tag, board):
    out = []
    with tempfile.TemporaryDirectory(prefix="tuning") as root:
        s = Side(tag, argv, root, board)
        try:
            for _ in range(60):
                r = s.ask(C + "OpenDocument", varint(8) + varint(3) + ld(2, s.path))
                if "not ready" not in r[1]: break
                time.sleep(0.5)
            here, name = os.path.dirname(s.path), os.path.basename(s.path)[:-10]
            pro = s.path[:-10] + ".kicad_pro"
            project_body = ld(1, name) + ld(2, here)
            project = ld(1, project_body)

            def kept():
                try: return json.load(open(pro)).get("tuning_profiles")
                except (OSError, ValueError) as e: return type(e).__name__
            def ask(label, kind, body, keep=False):
                a = s.ask((C if keep else P) + kind, body)
                shown = (a[0], a[1].replace(root, "ROOT").replace("/" + tag + "/", "/T/"), text(a[2], a[3]) if a[2] else [])
                out.append((label, shown, kept() if keep else None))
            for label, p in (("get", project), ("get, no project", b""), ("get, name only", ld(1, ld(1, name))), ("get, path only", ld(1, ld(2, here))), ("get, slash", ld(1, ld(1, name) + ld(2, here + "/"))),
                             ("get, other", ld(1, ld(1, "other") + ld(2, here))), ("get, elsewhere", ld(1, ld(1, name) + ld(2, "/nowhere")))):
                ask(label, "GetTuningProfiles", p)
            ask("set, no project", "SetTuningProfiles", i32(2, 1) + ld(3, GOOD))
            ask("set, elsewhere", "SetTuningProfiles", ld(1, ld(1, name) + ld(2, "/nowhere")) + i32(2, 1) + ld(3, GOOD))
            for label, mode, ps in CASES:
                ask("set " + label, "SetTuningProfiles", project + i32(2, mode) + b"".join(ld(3, p) for p in ps))
                if label in ("one", "another", "two, replace", "last"): ask("get after " + label, "GetTuningProfiles", project)
            # KiCad writes the project's file only with its next save, which this command makes.
            ask("the file, after a text variable", "SetTextVariables", ld(1, varint(8) + varint(6) + ld(5, project_body)) + ld(2, ld(1, ld(1, "HELLO") + ld(2, "x"))) + i32(3, 1), True)
        finally:
            s.p.kill()
            s.p.wait()
    return out


if __name__ == "__main__":
    server, *rest = sys.argv[1:]
    verbose = "-v" in rest
    board = [x for x in rest if x != "-v"][0]
    a = run([RUNTIME + "/bin/kicad-cli", "api-server"], "k", board)
    if server == "-":
        for label, (st, why, said), kept in a:
            print(f"{label:28} {st[3:]:12} {why} {' '.join(x.strip() for x in said)[:300]}" + (f"\n      {json.dumps(kept)[:900]}" if verbose else ""))
        sys.exit()
    b = run([server], "b", board)
    bad = [(x, y) for x, y in zip(a, b) if x != y]
    for x, y in bad:
        print("DIFF", x[0], "\n   -", x[1], "\n   +", y[1], *(("\n   -", json.dumps(x[2])[:600], "\n   +", json.dumps(y[2])[:600]) if x[2] != y[2] else ()))
    print(f"{len(a) - len(bad)} of {len(a)} the same")
    sys.exit(1 if bad else 0)
