"""Pours of boards some of whose tracks carry the net of another track, against KiCad.

  loose_track_refill_diff.py KICAD_CLI BLOOD_CLI|- SERVER|- BOARD.kicad_pcb ...

KiCad gives loose tracks the net of the copper they touch when it opens a board, so its pours keep
clear of them by the new net. Every board is refilled as it is and with one track in ten given another
net, by KiCad, our CLI and our live server; compared is the copper of zones on every layer.
Boards are never written, and those with teardrops belong to teardrop_refill_diff.py.
Set BP_TMP to a directory on disk for the copies, JOBS to the boards done at once."""
import os, random, re, shutil, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from shapely.geometry import Polygon

from teardrop_refill_diff import NEAR, blocks, facts, live

NET = r'\(net (?:"[^"]*"|\d+)\)'
SHARE = 2e-5  # of a layer's copper


def loosen(text, seed):
    tracks = list(blocks(text, ("segment", "arc")))
    nets = sorted({m[0] for a, z in tracks if (m := re.search(NET, text[a:z]))})
    if len(nets) < 2 or len(tracks) < 10:
        return None
    pick, out, cursor = random.Random(seed), [], 0
    for a, z in tracks:
        track = text[a:z]
        if pick.random() < .1:
            track = re.sub(NET, lambda _: pick.choice(nets), track)
        out += [text[cursor:a], track]
        cursor = z
    return "".join(out) + text[cursor:]


def one(tools, board, at, root):
    board = Path(board)
    text = board.read_text()
    loose = loosen(text, board.stem)
    if loose is None or "(teardrop" in text or "(zone" not in text:
        return None
    rows = []
    for kind, content in (("as it is", text), ("loose", loose)):
        copper = {}
        for who, run in tools:
            copy = Path(root) / str(at) / kind.replace(" ", "_") / who / board.name
            copy.parent.mkdir(parents=True)
            copy.write_text(content)
            for ext in (".kicad_pro", ".kicad_dru"):
                if board.with_suffix(ext).exists():
                    shutil.copy(board.with_suffix(ext), copy.parent)
            if who == "live":
                live(run, copy)
            else:
                subprocess.run([run, "pcb", "drc", "--refill-zones", "--save-board", "-o", str(copy) + ".rpt", str(copy)],
                               check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=300)
            copper[who] = facts(copy)[1]
        want = copper.pop("KiCad")
        for who, got in copper.items():
            wrong = []
            for key in sorted(set(got) | set(want)):
                right = want.get(key, Polygon())
                off = got.get(key, Polygon()).symmetric_difference(right).area
                if off > max(NEAR, SHARE * right.area):
                    wrong.append(f"{key[1]} off by {off:.4f} mm2")
            rows.append((kind, who, wrong))
    return rows


def main(kicad, cli, server, *boards):
    tools = [("KiCad", kicad)] + [(who, run) for who, run in (("CLI", cli), ("live", server)) if run != "-"]
    bad = done = 0
    with tempfile.TemporaryDirectory(prefix="loose-", dir=os.environ.get("BP_TMP") or None) as root:
        with ThreadPoolExecutor(int(os.environ.get("JOBS", "3"))) as pool:
            jobs = [(board, pool.submit(one, tools, board, at, root)) for at, board in enumerate(boards)]
            for board, job in jobs:
                rows = job.result()
                if rows is None:
                    print(f"{Path(board).stem}: skipped, has teardrops, no zones or too few tracks", flush=True)
                    continue
                done += 1
                for kind, who, wrong in rows:
                    bad += bool(wrong)
                    print(f"{Path(board).stem}, {kind}, {who}:", "; ".join(wrong) or "equal", flush=True)
    print(f"{done} boards,", f"{bad} differ" if bad else "all equal")
    return bad or not done


if __name__ == "__main__":
    if len(sys.argv) < 5:
        raise SystemExit(__doc__)
    sys.exit(bool(main(*sys.argv[1:])))
