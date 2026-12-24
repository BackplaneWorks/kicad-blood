#!/usr/bin/env python3
"""Gerbers of the Blood CLI against kicad-cli's: which files are written without
-l, and what copper, mask, paste and ink is in them.

  gerber_diff.py CLI [BOARD.kicad_pcb | FOLDER ...] [--jobs N] [--json OUT] [--written] [--plot-params]

Without a board, the demos of the KiCad sources. Boards are copied, never written.
KiCad's own `gerber diff` judges each layer in place, so area that is missing and
area that is too much are told apart: two faults of one size do not cancel out.

--plot-params asks both for the board's own plot settings (--board-plot-params).

A layer our CLI leaves out is asked for by name and compared too; not with
--written, which is several times faster and enough for copper, mask and paste. A refusal
with a reason is reported and is no failure; a file that differs, a file name that
differs and a plot without a word about what is missing are."""
import argparse, json, os, re, shutil, subprocess, sys, tempfile
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ORACLE = os.environ.get("KICAD_CLI") or str(Path.home() / ".backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli")
# Rounded corners are cut into chords on both sides: this much is no difference, in mm2 and as a part.
LEAST, PART = 0.002, 0.0001
EXTRA = []
ENV = {k: v for k, v in os.environ.items() if k != "BLOOD_KICAD_BRIDGE"}


def run(*argv):
    got = subprocess.run([str(a) for a in argv], capture_output=True, text=True, env=ENV, timeout=300)
    return got.returncode, (got.stderr.strip() or got.stdout.strip()).splitlines()


def plots(folder):
    return {p.name: p for p in sorted(folder.iterdir()) if p.suffix not in (".gbrjob", ".json")}


def marks(path):
    """What is drawn, without dates, comments and object attributes."""
    return [l for l in path.read_text().splitlines() if not re.match(r"G04|%T[FOAD]", l)]


def differs(ref, mine, scratch):
    """None, or (mm2 missing, mm2 too much, mm2 in KiCad's)"""
    if marks(ref) == marks(mine):
        return None
    out = scratch / "d.json"
    out.unlink(missing_ok=True)
    code, said = run(ORACLE, "gerber", "diff", "--no-align", "--format", "json", "-o", out, ref, mine)
    if not out.exists():
        raise RuntimeError(f"gerber diff of {ref.name}: {said[-1:] or code}")
    d = json.loads(out.read_text())
    gone, more, whole = d["removals"]["area"], d["additions"]["area"], d["reference"]["area"]
    return (round(gone, 4), round(more, 4), round(whole, 4)) if gone + more > max(LEAST, PART * whole) else None


def function_of(path):
    """Copper,L1,Top: which layer a plot is of, whatever its file is called."""
    got = re.search(r"%TF\.FileFunction,([^*]+)\*%", path.read_text())
    return got.group(1) if got else None


def renamed(ref, mine):
    """KiCad's name -> our file of the same layer, where the two names differ."""
    ours = {}
    for name in mine.keys() - ref.keys():
        ours.setdefault(function_of(mine[name]), []).append(mine[name])
    theirs = Counter(function_of(ref[n]) for n in ref.keys() - mine.keys())
    pairs = {}
    for name in ref.keys() - mine.keys():
        what = function_of(ref[name])
        # Only when it is one to one: two user layers share a function.
        if what and theirs[what] == 1 and len(ours.get(what, [])) == 1:
            pairs[name] = ours[what][0]
    return pairs


def layer_of(name, stem):
    """F.Cu for board-F_Cu.gtl"""
    return name[len(stem) + 1:].rsplit(".", 1)[0].replace("_", ".", 1)


def check(cli, board, written):
    row = dict(board=str(board), wrong={}, names=[], left_out=[], unread=[], refused=None, same=0)
    with tempfile.TemporaryDirectory(prefix="gerber-") as tmp:
        tmp = Path(tmp)
        for ext in (".kicad_pcb", ".kicad_pro", ".kicad_dru"):
            if board.with_suffix(ext).exists():
                shutil.copy(board.with_suffix(ext), tmp)
        copy = tmp / board.name
        for d in ("k", "o", "l"):
            (tmp / d).mkdir()
        code, said = run(ORACLE, "pcb", "export", "gerbers", *EXTRA, "-o", tmp / "k", copy)
        ref = plots(tmp / "k")
        if code or not ref:
            row["skipped"] = (said or ["no files"])[-1][:150]
            return row
        code, said = run(cli, "pcb", "export", "gerbers", *EXTRA, "-o", tmp / "o", copy)
        if code:
            row["refused"] = (said or ["no reason given"])[-1][:200]
            row["mute"] = not said
            return row
        mine = plots(tmp / "o")
        row["names"] = sorted(mine.keys() - ref.keys())
        pairs = renamed(ref, mine)
        row["left_out"] = sorted(ref.keys() - mine.keys() - pairs.keys())
        for name in [] if written else row["left_out"]:
            # One at a time: a layer that is refused must not hide the next.
            code, said = run(cli, "pcb", "export", "gerbers", *EXTRA, "-l", layer_of(name, board.stem), "-o", tmp / "l", copy)
        mine = {**plots(tmp / "l"), **mine, **pairs}
        for name, path in ref.items():
            if name not in mine:
                row["unread"].append(layer_of(name, board.stem))
                continue
            d = differs(path, mine[name], tmp)
            if d:
                row["wrong"][layer_of(name, board.stem)] = d
            else:
                row["same"] += 1
    return row


def guarded(cli, board, written):
    try:
        return check(cli, board, written)
    except Exception as e:  # one bad board must not end a wide run
        return dict(board=str(board), error=f"{type(e).__name__}: {e}"[:200], wrong={}, names=[], left_out=[], unread=[], refused=None, same=0)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("cli")
    ap.add_argument("boards", nargs="*", type=Path)
    ap.add_argument("--jobs", type=int, default=4)
    ap.add_argument("--json", type=Path)
    ap.add_argument("--written", action="store_true")
    ap.add_argument("--plot-params", action="store_true")
    a = ap.parse_args()
    if a.plot_params: EXTRA.append("--board-plot-params")
    sys.stdout.reconfigure(line_buffering=True)
    demos = [p / ".ref/Backplane_KiCad/demos" for p in (ROOT, *ROOT.parents)]
    given = a.boards or [next(p for p in demos if p.exists())]
    boards = [b for g in given for b in (sorted(g.rglob("*.kicad_pcb")) if g.is_dir() else [g])]
    rows, kinds = [], Counter()
    with ThreadPoolExecutor(a.jobs) as pool:
        for r in pool.map(lambda b: guarded(a.cli, b, a.written), boards):
            rows.append(r)
            if a.json:  # as it goes: a run that is stopped keeps what it found
                a.json.write_text(json.dumps(rows, indent=1))
            name = Path(r["board"]).stem
            state = ("error" if r.get("error") else "skipped" if r.get("skipped") else "refused" if r["refused"]
                     else "wrong" if r["wrong"] else "names" if r["names"] else "left out" if r["left_out"] else "same")
            kinds[state] += 1
            if state == "error":
                print(f"ERROR   {name}: {r['error']}")
            elif state == "refused":
                print(f"refused {name}: {r['refused']}")
            elif r["wrong"]:
                print(f"WRONG   {name}: " + "; ".join(f"{l} -{g} +{m} of {w} mm2" for l, (g, m, w) in r["wrong"].items()))
            if r["names"]:
                print(f"NAMES   {name}: ours {r['names']}")
    print(f"{len(rows)} boards: " + ", ".join(f"{n} {k}" for k, n in kinds.most_common()))
    layers = Counter(l for r in rows for l in r["wrong"])
    if layers:
        print("wrong layers: " + ", ".join(f"{l} {n}" for l, n in layers.most_common(12)))
    unread = Counter(l for r in rows for l in r["unread"])
    if unread and not a.written:
        print("NOT COMPARED, ours writes no such file: " + ", ".join(f"{l} {n}" for l, n in unread.most_common(14)))
    left = Counter(layer_of(n, Path(r["board"]).stem) for r in rows for n in r["left_out"])
    if left:
        print("left out without -l: " + ", ".join(f"{l} {n}" for l, n in left.most_common(14)))
    return 1 if kinds.keys() - {"same", "skipped", "refused"} else 0


if __name__ == "__main__":
    sys.exit(main())
