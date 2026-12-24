#!/usr/bin/env python3
"""Compare plotted SVG and PDF files with kicad-cli's, shape by shape and as pictures.

    plot_diff.py BLOOD_CLI|kicad-cli [sch-svg|sch-pdf|pcb-svg|pcb-pdf ...] [-v] [--keep DIR] [BOARD ...]

SVG: every shape, with the style it is drawn in, must be in both files the same
number of times, to the last printed digit. A text counts as one shape, with its
hidden string and all its strokes. The order of shapes is KiCad's own R-tree order,
so it is checked by the picture instead: overlapping shapes in another order give
other pixels. Which of two crossing wires is on top follows from that order alone, so
up to ORDER pixels a page may differ when every shape matches; they are still reported. PDF: the same comparison on each page's drawing operators and picture.
"""
import collections, concurrent.futures as cf, hashlib, os, re, shutil, subprocess, sys, tempfile
from pathlib import Path

import numpy as np
from PIL import Image

Image.MAX_IMAGE_PIXELS = None
ORACLE = os.environ.get("KICAD_CLI") or str(Path.home() / ".backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli")
J = Path(os.environ.get("KICAD_BOARDS") or Path.home() / "Documents/i2cjak")
BOARDS = {
    "QPP": J / "Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler",
    "FCC": J / "usb-test-board/usb-test-board",
    "FM1": J / "MVAVE_FM1/boards/fm1_main/fm1_main",
}
LAYERS = "F.Cu,B.Cu,F.Silkscreen,F.Mask,F.Fab,Edge.Cuts"
CASES = {
    "sch-svg": lambda b, out: ["sch", "export", "svg", "-o", f"{out}/", f"{b}.kicad_sch"],
    "sch-pdf": lambda b, out: ["sch", "export", "pdf", "-o", f"{out}/sch.pdf", f"{b}.kicad_sch"],
    "pcb-svg": lambda b, out: ["pcb", "export", "svg", "--mode-multi", "-l", LAYERS, "-o", f"{out}/", f"{b}.kicad_pcb"],
    "pcb-pdf": lambda b, out: ["pcb", "export", "pdf", "--mode-single", "-l", "F.Cu,F.Mask,F.Silkscreen,Edge.Cuts",
                               "-o", f"{out}/pcb.pdf", f"{b}.kicad_pcb"],
}
DPI = 100
# A pixel differs when a channel is off by more than this, out of 255.
LEVEL = 24
# Pixels a page may differ through drawing order alone.
ORDER = 64

TOKEN = re.compile(r'<g style="(?P<style>[^"]*)"[^>]*>|(?P<text><g class="stroked-text">.*?</g>)'
                   r'|(?P<hidden>(?:<g transform="[^"]*">\n)?<text .*?</text>\n(?:</g>\n)?)'
                   r'|(?P<image><image .*?/>)|(?P<shape><(?:path|circle|rect|line) .*?/>)', re.S)


def svg_shapes(text):
    head, _, body = text.partition("<title>")
    out = collections.Counter({"page " + re.search(r'width=.*?>', head, re.S)[0]: 1})
    style, hidden = "", ""
    for m in TOKEN.finditer(body):
        kind = m.lastgroup
        if kind == "style":
            style = m[1]
        elif kind == "hidden":
            hidden = m[0]
        elif kind == "text":
            out[f"{style}\n{hidden}{m[0]}"] += 1
            hidden = ""
        elif kind == "image":
            import base64, io
            data = re.search(r"base64,([^\"]*)", m[0])[1]
            pixels = Image.open(io.BytesIO(base64.b64decode(data))).convert("RGBA")
            out[re.sub(r"base64,[^\"]*", hashlib.sha1(pixels.tobytes()).hexdigest(), m[0])] += 1
        else:
            # A polygon carries its whole style, so the group around it means nothing.
            out[m[0] if 'style="' in m[0] else f"{style}\n{m[0]}"] += 1
    return out


def pdf_shapes(path):
    """Drawing operators of each page, each with the graphics state it is drawn in."""
    out = collections.Counter()
    for n, (box, stream) in enumerate(pdf_pages(path), 1):
        out[f"page {n} {box}"] += 1
        state, points = {}, []
        for line in stream.splitlines():
            op = line.rsplit(None, 1)[-1] if line.strip() else ""
            if op in ("w", "RG", "rg", "d", "J", "j", "gs", "cm", "Tr"):
                state[op] = line
            elif op:
                points.append(line)
            if op in ("S", "s", "f", "f*", "B", "b", "B*", "b*", "n", "ET", "Do", "Q", "h"):
                out[f"{n} {sorted(state.items())}\n" + "\n".join(points)] += 1
                points = []
    return out


def pdf_pages(path):
    info = subprocess.run(["mutool", "show", path, "pages"], capture_output=True, text=True).stdout
    for page in re.findall(r"= (\d+) 0 R", info):
        dic = subprocess.run(["mutool", "show", path, page], capture_output=True, text=True).stdout
        box = re.search(r"/MediaBox \[.*?\]", dic)
        body = re.search(r"/Contents (\d+)", dic)
        stream = subprocess.run(["mutool", "show", "-b", path, body[1]], capture_output=True).stdout
        yield box and box[0], stream.decode("latin1")


def pictures(path, work):
    pattern = work / f"{path.stem}-%d.png"
    subprocess.run(["mutool", "draw", "-q", "-r", str(DPI), "-o", str(pattern), str(path)], capture_output=True, check=True)
    n = 1
    while (work / f"{path.stem}-{n}.png").exists():
        yield np.asarray(Image.open(work / f"{path.stem}-{n}.png").convert("RGB")).astype(int)
        n += 1


def compare(name, ref, got, work):
    """(matching, wanted, extra, differing pixels, notes); a note in brackets is no failure"""
    if not got.exists():
        return 0, 1, 0, 0, [f"{name}: not written"]
    (work / "a").mkdir(parents=True); (work / "b").mkdir()
    pixels, notes, small = 0, [], []
    a, b = list(pictures(ref, work / "a")), list(pictures(got, work / "b"))
    if len(a) != len(b):
        notes.append(f"{name}: {len(b)} pages instead of {len(a)}")
    for k, (p, q) in enumerate(zip(a, b), 1):
        if p.shape != q.shape:
            notes.append(f"{name} page {k}: {q.shape[1]}x{q.shape[0]} instead of {p.shape[1]}x{p.shape[0]}")
            pixels += p.shape[0] * p.shape[1]
            continue
        off = (abs(p - q).max(axis=2) > LEVEL)
        if off.any():
            y, x = np.argwhere(off)[0]
            note = f"{name} page {k}: {off.sum()} pixels differ, first at {x * 25.4 / DPI:.1f},{y * 25.4 / DPI:.1f} mm"
            small.append(note) if off.sum() <= ORDER else notes.append(note)
            pixels += int(off.sum())
    if ref.suffix == ".svg":
        x, y = svg_shapes(ref.read_text()), svg_shapes(got.read_text())
    else:
        x, y = pdf_shapes(ref), pdf_shapes(got)
    for title, only in (("missing", x - y), ("extra", y - x)):
        for item, n in list(only.items())[:LIMIT]:
            notes.append(f"{name}: {title} x{n}: {item[:400]}")
    notes += [f"[{n}, by drawing order]" for n in small] if x == y else small
    return sum((x & y).values()), sum(x.values()), sum((y - x).values()), pixels, notes


def run(cli, case, board, work):
    base = BOARDS.get(board, Path(board).with_suffix(""))
    ref, got = work / "ref", work / "got"
    ref.mkdir(parents=True); got.mkdir()
    env = dict(os.environ, BLOOD_KICAD_UNVERIFIED="1")
    env.pop("BLOOD_KICAD_BRIDGE", None)
    with cf.ThreadPoolExecutor(2) as two:
        a = two.submit(subprocess.run, [ORACLE, *CASES[case](base, ref)], capture_output=True, text=True)
        b = two.submit(subprocess.run, [cli, *CASES[case](base, got)], capture_output=True, text=True, env=env)
        a, b = a.result(), b.result()
    if a.returncode:
        return board, case, 0, 0, 0, 0, [f"kicad-cli failed: {a.stderr or a.stdout}"], False
    notes = [f"exit {b.returncode}: {b.stderr[-400:]}"] if b.returncode else []
    files = sorted(p.name for p in ref.iterdir())
    for extra in sorted({p.name for p in got.iterdir()} - set(files)):
        notes.append(f"unexpected file {extra}")
    total = [0, 0, 0, 0]
    with cf.ThreadPoolExecutor(4) as pool:
        for r in pool.map(lambda f: compare(f, ref / f, got / f, work / ("img-" + f)), files):
            total = [p + q for p, q in zip(total, r)]
            notes += r[4]
    good = not [n for n in notes if n[0] != "["] and total[0] == total[1] and not total[2]
    return board, case, *total, notes, good


def main():
    global LIMIT
    args = sys.argv[1:]
    verbose = "-v" in args
    LIMIT = 40 if verbose else 2
    keep = None
    if "--keep" in args:
        at = args.index("--keep"); keep = Path(args[at + 1]); del args[at:at + 2]
        shutil.rmtree(keep / "plot_diff", ignore_errors=True)
    args = [a for a in args if a != "-v"]
    if not args:
        sys.exit(__doc__)
    cli = ORACLE if args[0] == "kicad-cli" else os.path.abspath(args[0])
    cases = [a for a in args[1:] if a in CASES] or list(CASES)
    boards = [a for a in args[1:] if a not in CASES] or list(BOARDS)
    ok = True
    with tempfile.TemporaryDirectory() as tmp, cf.ThreadPoolExecutor(4) as pool:
        root = keep / "plot_diff" if keep else Path(tmp)
        jobs = [pool.submit(run, cli, c, b, root / f"{Path(b).stem}-{c}") for c in cases for b in boards]
        for job in jobs:
            board, case, same, want, extra, pixels, notes, good = job.result()
            ok &= good
            print(f"{'PASS' if good else 'FAIL'} {case} {board}: {same}/{want} shapes match, {extra} extra, {pixels} pixels differ", flush=True)
            for n in notes[:200 if verbose else 4]:
                print("    " + n.replace("\n", "\n      "))
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
