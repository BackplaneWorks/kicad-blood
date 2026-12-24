"""SketchRoute against KiCad's own api-server: some nets of a real board lose
their tracks and vias, both servers route them again, and kicad-cli's design rule
check judges each result with the pours refilled.

  sketch_route_test.py SERVER BOARD.kicad_pcb ...   boards are copied, never written

The tracks differ; compared are the connections found, how many were closed, that
no design rule error is new, and that what is said to be closed is connected."""
import collections, json, os, re, shutil, struct, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from kipc import RUNTIME, fields, ld, one
from plan_route_test import nets_of, plain, tree
from zone_test import ORACLE, session

NETS = 30
# Bound the product of the two pools. Each board can run two servers
# and a full KiCad DRC at once. Use one worker on memory-limited hosts.
JOBS = max(1, int(os.environ.get("KICAD_SKETCH_JOBS", "3")))
PER_BOARD = min(3, JOBS)


def stripped(board, root):
    """A copy without the copper of some two- and three-pad nets, and the pads of those nets."""
    text = Path(board).read_text()
    few = sorted(n for n, r in nets_of(text).items() if len(r) in (2, 3))
    has = [n for n in few if re.search(r"\n\t\(segment\n(?:\t\t.*\n)*?\t\t\(net \"" + re.escape(n) + r'"\)', text)]
    cut = has[:: max(1, len(has) // NETS)][:NETS]
    drop = lambda m: "" if any(f'(net "{n}")' in m[0] for n in cut) else m[0]
    less = re.sub(r"\n\t\((?:segment|arc|via)(?: \w+)?\n(?:\t\t.*\n)*?\t\)", drop, text)
    copy = Path(root) / Path(board).name
    copy.write_text(less)
    for ext in (".kicad_pro", ".kicad_dru"):
        if Path(board).with_suffix(ext).exists():
            shutil.copy(Path(board).with_suffix(ext), root)
    names = {json.dumps(n, ensure_ascii=False) for n in cut}
    pads = [next(q[1] for q in p if q[0] == "uuid").strip('"') for f in tree(less) if f[0] == "footprint"
            for p in f if p[0] == "pad" and any(q[0] == "net" and q[-1] in names for q in p[1:] if isinstance(q, list))]
    return copy, cut, pads


def judged(path):
    """{kind of error: count} and the missing connections by net, pours refilled."""
    out = Path(path).with_suffix(".judged.json")
    subprocess.run([RUNTIME + "/bin/kicad-cli", "pcb", "drc", "--refill-zones", "--format", "json", "--all-track-errors", "--severity-all", "-o", out, path],
                   check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    got = json.loads(out.read_text())
    errors = collections.Counter(v["type"] for v in got["violations"] if v["severity"] == "error" and not v.get("excluded"))
    loose = collections.Counter(re.search(r"\[([^\]]*)\]", v["items"][0]["description"])[1] for v in got["unconnected_items"])
    return errors, loose, got


def route(argv, copy, pads):
    with session(argv, copy) as (c, doc, path):
        st, why, _, b = c.send("kiapi.backplane.SketchRoute", ld(1, doc) + b"".join(ld(2, ld(1, i)) for i in pads))
        assert st == "AS_OK", (argv[0], st, why)
        assert c.send("kiapi.common.commands.SaveDocument", ld(1, doc))[0] == "AS_OK"
        reasons = [(one(f, 1).decode(), one(f, 6).decode()) for n, _, f in fields(b) if n == 9]
        return dict(found=one(b, 1, 0), closed=one(b, 2, 0), failed=one(b, 3, 0), vias=one(b, 4, 0), mm=one(b, 5, 0) / 1e6,
                    ms=struct.unpack("<d", one(b, 7, bytes(8)))[0], reasons=reasons), judged(path)


def compare(server, board):
    with tempfile.TemporaryDirectory(prefix="sketch-") as root:
        copy, cut, pads = stripped(board, root)
        if not cut:
            return print(f"{Path(board).stem}: no net to strip") or (0, 0, 0)
        with ThreadPoolExecutor(PER_BOARD) as pool:
            a, b, c = pool.submit(route, [server], copy, pads), pool.submit(route, ORACLE, copy, pads), pool.submit(judged, copy)
            (mine, (errors, loose, got)), (ref, (kerrors, kloose, _)), (before, open0, _) = a.result(), b.result(), c.result()
    bad = []
    if mine["found"] != ref["found"]:
        bad.append(f"found {mine['found']} connections, KiCad {ref['found']}")
    new, knew = errors - before, kerrors - before
    if new - knew:
        bad.append(f"new errors {dict(new)}, KiCad's own {dict(knew)}")
        for v in [v for v in got["violations"] if v["type"] in new and v["severity"] == "error"][-3:]:
            bad.append("   " + v["type"] + ": " + " / ".join(f"{i['description'][:70]} at {i['pos']['x']:.3f},{i['pos']['y']:.3f}" for i in v["items"]))
    left = sum(loose[plain(n)] for n in cut)
    # A gap that ends on a pour is no connection to either router.
    pours = max(0, sum(kloose[plain(n)] for n in cut) - ref["failed"])
    if left > mine["failed"] + pours:
        bad.append(f"{left} still open, {mine['failed']} said to be; KiCad {pours} more than it said")
    line = lambda r: f"{r['closed']}/{r['found']}, {r['vias']} vias, {r['mm']:.1f} mm, {r['ms']:.0f} ms"
    print(f"{Path(board).stem}: {len(cut)} nets; here {line(mine)}; KiCad {line(ref)}" + "".join("\n   " + x for x in bad)
          + "".join(f"\n   left open: {n}: {r}" for n, r in mine["reasons"]))
    return len(bad), mine["closed"], ref["closed"]


if __name__ == "__main__":
    with ThreadPoolExecutor(JOBS // PER_BOARD) as pool:
        rows = list(pool.map(lambda b: compare(sys.argv[1], b), sys.argv[2:]))
    print(f"closed {sum(r[1] for r in rows)} here, {sum(r[2] for r in rows)} in KiCad")
    # Either router may find a way the other misses; far fewer is a fault.
    sys.exit(1 if any(r[0] for r in rows) or sum(r[1] for r in rows) < 0.97 * sum(r[2] for r in rows) else 0)
