#!/usr/bin/env python3
"""Copper, pads, vias, silkscreen and solder mask in 3D files: ours beside KiCad's, solid by solid.

usage: solid_layers.py OURS [BOARD_DIR ...] [--format step] [--only TEXT] [--jobs 2] [--keep DIR]
KICAD_CLI names KiCad's program. Boards are copied first, KiCad's files are kept in --keep and used again.
"""
import argparse, os, re, shutil, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
ALL = "--include-tracks --include-pads --include-zones --include-silkscreen --include-soldermask"
WISHES = {
    "all": ALL,
    "tracks": "--include-tracks",
    "pads": "--include-pads",
    "zones": "--include-zones --include-inner-copper",
    "silk": "--include-silkscreen",
    "mask": "--include-soldermask --include-pads",
    "inner": "--include-tracks --include-inner-copper",
    "level": "--include-pads --include-tracks --no-extra-pad-thickness",
    "filled": "--include-tracks --include-pads --fill-all-vias",
    "body": "--cut-vias-in-body",
    "fused": "--include-tracks --include-pads --include-zones --fuse-shapes",
    "net": "--include-tracks --include-pads --include-zones --net-filter GND,*VCC*",
    "bodyless": "--include-tracks --include-pads --no-board-body",
    "plain": "--no-components --include-pads --include-silkscreen",
    "origin": "--include-pads --include-silkscreen --drill-origin --cut-vias-in-body",
}


def solids(reader, path):
    done = subprocess.run([reader, "--solids", path], capture_output=True, text=True)
    out = {"SOLID": [], "SHEET": []}
    for line in done.stdout.splitlines():
        f = line.split()
        if f and f[0] in out: out[f[0]].append([float(x) for x in f[1:]])
    return out, done.stderr.count("invalid")


def look(path):
    """Products in order and the colours each paints with, as the file has them."""
    text = Path(path).read_text(errors="replace") if str(path).endswith(".step") else ""
    text = re.sub(r"\n\s+", "", text)
    names = [n for n in re.findall(r"PRODUCT\('([^']*)'", text)][1:]
    colors = sorted({tuple(round(float(x), 4) for x in c.split(",")) for c in re.findall(r"COLOUR_RGB\('',([^)]*)\)", text)})
    if "DRAUGHTING_PRE_DEFINED_COLOUR('white')" in text: colors = sorted(set(colors) | {(1.0, 1.0, 1.0)})
    if "DRAUGHTING_PRE_DEFINED_COLOUR('black')" in text: colors = sorted(set(colors) | {(0.0, 0.0, 0.0)})
    return names, colors


def paired(a, b):
    """Every solid of one with the nearest of the other: those without, the worst box and the worst size."""
    grid = {}
    for j, y in enumerate(b): grid.setdefault((round(y[1]), round(y[2])), []).append(j)
    lone, box, size = [], (0.0, None, None), (0.0, None, None)
    for x in a:
        near = [j for dx in (-1, 0, 1) for dy in (-1, 0, 1) for j in grid.get((round(x[1]) + dx, round(x[2]) + dy), [])]
        near = [j for j in near if max(abs(p - q) for p, q in zip(x[1:], b[j][1:])) < 0.05]
        if not near: lone.append(("ours", x)); continue
        j = min(near, key=lambda j: sum(abs(p - q) for p, q in zip(x, b[j])))
        y = b[j]
        grid[(round(y[1]), round(y[2]))].remove(j)
        box = max(box, (max(abs(p - q) for p, q in zip(x[1:], y[1:])), x, y), key=lambda v: v[0])
        size = max(size, (abs(x[0] - y[0]) / max(0.001, abs(y[0])), x, y), key=lambda v: v[0])
    return lone + [("KiCad's", b[j]) for v in grid.values() for j in v], box, size


def case(o, reader, work, board, name):
    flags = WISHES[name].split() + ([f"--fold-percent={o.fold}", *(["--no-board-body"] if "--no-board-body" not in WISHES[name] else [])] if o.fold else [])
    tail = f"{board.stem}.{name}{'.' + o.fold if o.fold else ''}.{o.format}"
    ours, theirs = work / "ours" / tail, work / "kicad" / tail
    base = ["pcb", "export", o.format, "--board-only", "--force", *flags]
    stale = theirs.with_suffix(".failed")
    if not theirs.exists() and not stale.exists():
        # KiCad writes "$tempfile$" beside the file, so every run has a folder of its own.
        with tempfile.TemporaryDirectory(dir=work) as own:
            k = subprocess.run([os.environ["KICAD_CLI"], *base, "-o", Path(own) / tail, board], capture_output=True, text=True, timeout=o.limit, cwd=own)
            if (Path(own) / tail).exists(): os.replace(Path(own) / tail, theirs)
        if not theirs.exists(): stale.write_text(k.stdout + k.stderr)
    if ours.exists(): ours.unlink()
    alone = {k: v for k, v in os.environ.items() if k != "KICAD_CLI"}
    m = subprocess.run([o.ours, *base, "-o", ours, board], capture_output=True, text=True, timeout=o.limit, env=alone)
    if not ours.exists(): return stale.exists(), f"no file from us: {(m.stderr or m.stdout).strip()[-200:]}" + (" (nor KiCad)" if stale.exists() else "")
    if stale.exists(): return False, "KiCad made none: " + stale.read_text().strip()[-200:]
    a, bad = solids(reader, ours)
    b, worse = solids(reader, theirs)
    why = []
    if bad > worse: why.append(f"{bad} invalid (KiCad {worse})")
    told = []
    for kind in ("SOLID", "SHEET"):
        lone, box, size = paired(a[kind], b[kind])
        told.append(f"{len(a[kind])} {kind.lower()}s, box {box[0]:.1e} size {size[0]:.1e}")
        if lone: why.append(f"{len(lone)} {kind.lower()}s alone, {len(a[kind])} against {len(b[kind])}: " + "; ".join(f"{w} {[round(v, 4) for v in x]}" for w, x in lone[:4]))
        # OpenCASCADE sometimes finds fault with the arcs of a glyph that has none, and KiCad then draws it with straight sides.
        room = 5 if kind == "SHEET" else 1
        if box[0] > o.near * room: why.append(f"box off {box[0]:.4f}: {box[1]} {box[2]}")
        if size[0] > o.part * room: why.append(f"size off {size[0]:.4f}: {size[1]} {size[2]}")
    if o.format == "step":
        (n, c), (p, q) = look(ours), look(theirs)
        if n != p: why.append(f"products {n} against {p}")
        if c != q: why.append(f"colours {c} against {q}")
    return not why, "; ".join(told) + "".join("\n      " + w for w in why)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("ours"); p.add_argument("boards", nargs="*")
    p.add_argument("--format", default="step"); p.add_argument("--only", default="")
    p.add_argument("--jobs", type=int, default=2); p.add_argument("--keep")
    p.add_argument("--near", type=float, default=0.001); p.add_argument("--part", type=float, default=0.002)
    p.add_argument("--fold", default="", help="bend the board by this many percent, without its body, which flex_formats.py compares")
    p.add_argument("--limit", type=float, default=500)
    o = p.parse_args()
    o.ours = str(Path(o.ours).resolve())
    work = Path(o.keep or tempfile.mkdtemp(prefix="solid-layers-")).resolve()
    for d in ("ours", "kicad", "boards"): (work / d).mkdir(parents=True, exist_ok=True)
    reader = work / "verify"
    source = HERE.parent / "step/verify.cpp"
    if not reader.exists() or reader.stat().st_mtime < source.stat().st_mtime:
        subprocess.run([os.getenv("CXX", "c++"), "-std=c++17", "-O1", "-isystem", os.getenv("OCCT_INCLUDE", "/usr/include/opencascade"), source, "-o", reader,
                        *["-l" + l for l in ("TKDESTEP", "TKXSBase", "TKTopAlgo", "TKBRep", "TKG3d", "TKMath", "TKernel")]], check=True)
    todo = []
    for b in o.boards:
        b = Path(b).resolve()
        src = b.parent if b.suffix == ".kicad_pcb" else b
        to = work / "boards" / src.name
        if not to.exists(): shutil.copytree(src, to)
        for board in ([to / b.name] if b.suffix == ".kicad_pcb" else sorted(to.glob("*.kicad_pcb"))):
            for name in WISHES:
                if not o.only or name in o.only.split(","): todo.append((board, name))
    failed = 0
    with ThreadPoolExecutor(o.jobs) as pool:
        for (board, name), (good, text) in zip(todo, pool.map(lambda t: case(o, reader, work, *t), todo)):
            failed += not good
            print(f"{'ok  ' if good else 'FAIL'} {board.stem} {name}: {text}", flush=True)
    print(f"{len(todo) - failed} of {len(todo)} alike")
    return failed > 0


if __name__ == "__main__": sys.exit(main())
