#!/usr/bin/env python3
"""Compare `pcb export png` and `sch export png` with kicad-cli's, byte by byte and pixel by pixel.

    png_diff.py BLOOD_CLI [CASE ...] [-v] [--keep DIR] [BOARD ...]

BOARD is a path without its extension. --keep saves KiCad's pictures in DIR and uses those that are there already.
A file passes when its bytes are KiCad's. One with the same pixels in other bytes is counted apart and fails too.
The companion KiCad is switched off, so a page that isn't drawn natively counts as not drawn.
"""
import concurrent.futures as cf, hashlib, os, shutil, subprocess, sys, tempfile, time
from pathlib import Path

import numpy as np
from PIL import Image

Image.MAX_IMAGE_PIXELS = None
ORACLE = os.environ.get("KICAD_CLI") or str(Path.home() / ".backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli")
J = Path(os.environ.get("KICAD_BOARDS") or Path.home() / "Documents/kicad-boards")
BOARDS = [J / "Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler", J / "usb-test-board/usb-test-board",
          J / "MVAVE_FM1/boards/fm1_main/fm1_main"]
LAYERS = "F.Cu,B.Cu,F.Silkscreen,F.Mask,F.Fab,Edge.Cuts"
CASES = {
    "sch": ("sch", []),
    "sch-bare": ("sch", ["-e", "-n", "--dpi", "150"]),
    "sch-mono": ("sch", ["--black-and-white", "--no-antialias"]),
    "sch-fine": ("sch", ["--dpi", "600", "--theme", "_builtin_classic"]),
    "pcb": ("pcb", ["-l", LAYERS]),
    "pcb-frame": ("pcb", ["-l", "F.Cu,In1.Cu,B.Silkscreen,User.Drawings", "--cl", "Edge.Cuts", "--ibt", "--use-theme-background", "--dpi", "150"]),
    "pcb-mono": ("pcb", ["-l", "F.Cu,B.Fab,B.Mask", "--black-and-white", "--no-antialias", "--sp", "--spn", "--cdnp"]),
    "pcb-mirror": ("pcb", ["-l", "B.Cu,B.Silkscreen,B.Paste", "--mirror", "--scale", "2", "--use-theme-background", "--theme", "_builtin_classic"]),
    "pcb-negative": ("pcb", ["-l", "F.Cu,F.Mask", "--negative", "--scale", "0", "--drill-shape-opt", "1", "--ibt"]),
    "pcb-negative-mono": ("pcb", ["-l", "F.Cu,F.Courtyard", "--negative", "--black-and-white", "--drill-shape-opt", "0", "--subtract-soldermask", "--dpi", "600"]),
}


def plot(cli, case, board, out, env=None):
    kind, more = CASES[case]
    start = time.time()
    r = subprocess.run([cli, kind, "export", "png", *more, "-o", f"{out}/", f"{board}.kicad_{kind}"], capture_output=True, text=True, env=env, timeout=900)
    return r, time.time() - start


def one(cli, case, board, keep):
    tmp = Path(tempfile.mkdtemp(prefix="png_"))
    try:
        ours = tmp / "ours"
        ours.mkdir()
        kept = Path(keep) / f"{board.name}-{hashlib.sha1(str(board).encode()).hexdigest()[:6]}" / case if keep else tmp / "kicad"
        slow = None
        if not (kept / "rc").exists():
            kept.mkdir(parents=True, exist_ok=True)
            k, slow = plot(ORACLE, case, board, kept)
            (kept / "rc").write_text(str(k.returncode))
        env = {k: v for k, v in os.environ.items() if k != "BLOOD_KICAD_BRIDGE"}
        b, quick = plot(cli, case, board, ours, env)
        want = {p.name: p for p in kept.glob("*.png")}
        got = {p.name: p for p in ours.glob("*.png")}
        notes, same, alike = [], 0, 0
        if b.returncode != int((kept / "rc").read_text()):
            return f"NOT DRAWN rc {b.returncode}: {(b.stderr or b.stdout).strip()[-160:]}", len(want), 0, 0, slow, quick
        if set(want) != set(got):
            notes.append(f"files {sorted(set(want) ^ set(got))[:4]}")
        for n in sorted(set(want) & set(got)):
            if want[n].read_bytes() == got[n].read_bytes():
                same += 1
                continue
            x, y = Image.open(want[n]), Image.open(got[n])
            if x.size != y.size or x.mode != y.mode:
                notes.append(f"{n}: {x.size} {x.mode} / {y.size} {y.mode}")
                continue
            x, y = np.asarray(x).astype(int), np.asarray(y).astype(int)
            off = np.abs(x - y).max(axis=2)
            if not off.any():
                alike += 1
                notes.append(f"{n}: other bytes")
                continue
            r, c = np.nonzero(off)
            notes.append(f"{n}: {len(r)} pixels, by up to {off.max()}, from ({c[0]},{r[0]}) in {c.min()}..{c.max()},{r.min()}..{r.max()}")
        return "; ".join(notes), len(want), same, alike, slow, quick
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def main():
    args = sys.argv[1:]
    keep = None
    if "--keep" in args:
        i = args.index("--keep")
        keep = args[i + 1]
        del args[i:i + 2]
    loud = "-v" in args
    args = [a for a in args if a != "-v"]
    cli = args.pop(0)
    cases = [a for a in args if a in CASES] or list(CASES)
    boards = [Path(a) for a in args if a not in CASES] or BOARDS
    jobs = [(c, b) for b in boards for c in cases if Path(f"{b}.kicad_{CASES[c][0]}").exists()]
    pages = same = alike = 0
    with cf.ThreadPoolExecutor(int(os.environ.get("P", "2"))) as pool:
        for (case, board), (note, n, s, a, slow, quick) in zip(jobs, pool.map(lambda j: one(cli, *j, keep), jobs)):
            pages, same, alike = pages + n, same + s, alike + a
            if note or loud:
                print(f"{'ok  ' if s == n and not note else 'DIFF'} {board.name} {case}: {s}/{n}{f'  KiCad {slow:.2f}s' if slow else ''}  ours {quick:.2f}s  {note[:400]}", flush=True)
    print(f"{'PASS' if same == pages else 'FAIL'}: {same} of {pages} pictures the same bytes, {alike} more the same pixels")
    sys.exit(same != pages)


main()
