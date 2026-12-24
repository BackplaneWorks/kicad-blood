"""Teardrops and pours after a refill of boards whose tracks changed, against KiCad.

  teardrop_refill_diff.py KICAD_CLI BLOOD_CLI|- SERVER|- BOARD.kicad_pcb ...

Every board is copied as it is, with its tracks 40 % wider, 40 % thinner, and with some tracks that
end in a teardrop moved off it. KiCad, our CLI and our live server each refill and save a copy.
Compared are the number of teardrops, the copper of teardrops and of zones on every layer, the layers
on which pads and vias keep rings, and what KiCad's own DRC says of the saved boards.
Boards are never written. Set BP_TMP to a directory on disk for the copies."""
import collections, json, os, re, shutil, subprocess, sys, tempfile, time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from shapely.geometry import Point, Polygon
from shapely.ops import unary_union

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "pkg/kicad_ipc/test"))

KINDS = ("as it is", "wider", "thinner", "moved")
NEAR = 0.005  # mm2 of copper on one layer
SHARE = 2e-6  # of a layer's copper, what rounding leaves along the edges of big pours


def blocks(text, heads):
    """(start, end) of the lists right below the root that start with one of `heads`."""
    depth, start, at = 0, 0, 0
    for m in re.finditer(r'"(?:[^"\\]|\\.)*"|[()]', text, re.S):
        if m[0] == "(":
            depth += 1
            if depth == 2:
                start = m.start()
        elif m[0] == ")":
            if depth == 2:
                word = re.match(r"\((\w+)", text[start:start + 40])
                if word and word[1] in heads:
                    yield start, m.end()
            depth -= 1


def shape(part):
    return Polygon([(float(x), float(y)) for x, y in re.findall(r"\(xy (\S+) ([^)\s]+)\)", part)]).buffer(0)


def is_drop(head):
    return re.search(r"\(attr\s*\(teardrop\b", head) is not None


def changed(text, kind):
    if kind == "as it is":
        return text
    drops = []
    if kind == "moved":
        for a, z in blocks(text, ("zone",)):
            head = text[a:z].split("(filled_polygon")[0]
            if is_drop(head) and '.Cu"' in head:
                drops.append(shape(head))
        drops = unary_union(drops)
    out, cursor, seen = [], 0, 0
    for a, z in list(blocks(text, ("segment", "arc"))):
        track = text[a:z]
        if kind != "moved":
            by = 1.4 if kind == "wider" else 0.6
            track = re.sub(r"\(width ([^)]+)\)", lambda w: f"(width {float(w[1]) * by:.6f})", track)
        else:
            ends = re.findall(r"\((?:start|end) (\S+) ([^)]+)\)", track)
            if any(drops.distance(Point(float(x), float(y))) < 0.5 for x, y in ends):
                seen += 1
                if seen % 10 == 1:
                    track = re.sub(r"\((start|mid|end) (\S+) ([^)]+)\)",
                                   lambda e: f"({e[1]} {float(e[2]) + 1.5:.6f} {float(e[3]) + 1.5:.6f})", track)
        out += [text[cursor:a], track]
        cursor = z
    assert kind != "moved" or seen, "no track ends in a teardrop"
    return "".join(out) + text[cursor:]


def drc(kicad, board):
    report = str(board) + ".json"
    subprocess.run([kicad, "pcb", "drc", "--format", "json", "--severity-all", "--all-track-errors", "-o", report, str(board)],
                   check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=300)
    found = json.loads(Path(report).read_text())
    return collections.Counter(v["type"] for part in ("violations", "unconnected_items") for v in found[part])


def live(server, board):
    from kipc import ld
    from zone_test import session
    with session([server], str(board)) as (client, doc, path):
        for rpc in ("kiapi.board.commands.RefillZones", "kiapi.common.commands.SaveDocument"):
            end = time.monotonic() + 120
            while True:
                status, why, *_ = client.send(rpc, ld(1, doc))
                if status not in ("AS_BUSY", "AS_NOT_READY") or time.monotonic() > end:
                    break
                time.sleep(.05)
            assert status == "AS_OK", (rpc, status, why)
        shutil.copy(path, board)


def facts(board):
    text = Path(board).read_text()
    copper, count = collections.defaultdict(list), collections.Counter()
    for a, z in blocks(text, ("zone",)):
        head, *fills = text[a:z].split("(filled_polygon")
        kind = "teardrop" if is_drop(head) else "zone"
        own = re.search(r'\(layer "(.*?)"\)', head)
        if kind == "teardrop":
            count[own[1]] += 1
        for fill in fills:
            copper[kind, (re.search(r'\(layer "(.*?)"\)', fill) or own)[1]].append(shape(fill))
    kept = collections.Counter(re.sub(r"\s+", " ", m) for m in re.findall(r"\(zone_layer_connections[^)]*\)", text))
    return count, {k: unary_union(v) for k, v in copper.items()}, kept


def one(kicad, tools, board, kind, root):
    board = Path(board)
    folder = Path(root) / f"{board.stem}-{kind}".replace(" ", "_")
    text = changed(board.read_text(), kind)
    results = {}
    for who, run in [("KiCad", kicad), *tools]:
        copy = folder / who / board.name
        copy.parent.mkdir(parents=True)
        copy.write_text(text)
        for ext in (".kicad_pro", ".kicad_dru"):
            if board.with_suffix(ext).exists():
                shutil.copy(board.with_suffix(ext), copy.parent)
        if who == "live":
            live(run, copy)
        else:
            subprocess.run([run, "pcb", "drc", "--refill-zones", "--save-board", "-o", str(copy) + ".rpt", str(copy)],
                           check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=300)
        results[who] = (*facts(copy), drc(kicad, copy))
    want = results.pop("KiCad")
    rows = []
    for who, got in results.items():
        wrong = []
        if got[0] != want[0]:
            wrong.append(f"teardrops {dict(got[0])}, KiCad {dict(want[0])}")
        for key in sorted(set(got[1]) | set(want[1])):
            right = want[1].get(key, Polygon())
            off = got[1].get(key, Polygon()).symmetric_difference(right).area
            if off > max(NEAR, SHARE * right.area):
                wrong.append(f"{key[0]} copper on {key[1]} off by {off:.4f} mm2")
        if got[2] != want[2]:
            wrong.append(f"{sum(((got[2] - want[2]) + (want[2] - got[2])).values())} ring settings differ")
        more, less = got[3] - want[3], want[3] - got[3]
        if more or less:
            wrong.append(f"KiCad's DRC: more {dict(more)}, fewer {dict(less)}")
        rows.append((who, sum(want[0].values()), wrong))
    return rows


def main(kicad, cli, server, *boards):
    tools = [(who, run) for who, run in (("CLI", cli), ("live", server)) if run != "-"]
    bad = 0
    with tempfile.TemporaryDirectory(prefix="drops-", dir=os.environ.get("BP_TMP") or None) as root:
        with ThreadPoolExecutor(int(os.environ.get("JOBS", "3"))) as pool:
            jobs = [(b, k, pool.submit(one, kicad, tools, b, k, root)) for b in boards for k in KINDS]
            for board, kind, job in jobs:
                for who, drops, wrong in job.result():
                    bad += bool(wrong)
                    print(f"{Path(board).stem}, {kind}, {who}: {drops} teardrops,", "; ".join(wrong) or "equal", flush=True)
    print(f"{bad} differ" if bad else "all equal")
    return bad


if __name__ == "__main__":
    if len(sys.argv) < 5:
        raise SystemExit(__doc__)
    sys.exit(bool(main(*sys.argv[1:])))
