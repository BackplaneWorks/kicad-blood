#!/usr/bin/env python3
"""BREP and XAO with parts, ours beside KiCad's: a board for each of some stock models, its solids measured by Open CASCADE.

usage: shapes_with_parts.py OURS [--count 200] [--seed 1] [--format brep] [--only TEXT] [--boards BOARD...]
       (KICAD_CLI names KiCad's, KICAD10_3DMODEL_DIR its models)
"""
import argparse, collections, os, random, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
from solid_layers import paired, solids

HEAD = '''(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.99") (general (thickness 1.6)) (paper "A4")
(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (25 "Edge.Cuts" user))
(gr_rect (start 0 0) (end 30 20) (stroke (width 0.1) (type solid)) (fill none) (layer "Edge.Cuts"))
'''


def board(model):
    both = ""
    for k, (layer, x, turn) in enumerate((("F.Cu", 8, 30), ("B.Cu", 20, 0))):
        both += (f'(footprint "t:x" (layer "{layer}") (uuid "00000000-0000-0000-0000-00000000000{k}") (at {x} 10 {turn}) (property "Reference" "R{k}" (at 0 0 0) (layer "F.SilkS")) (attr smd)'
                 f' (model "{model}" (offset (xyz 0.1 0.2 0.3)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 {90 * k}))))\n')
    return HEAD + both + ")\n"


def reader_in(work):
    reader = work / "verify"
    source = Path(__file__).resolve().parent.parent / "step/verify.cpp"
    if not reader.exists() or reader.stat().st_mtime < source.stat().st_mtime:
        subprocess.run([os.getenv("CXX", "c++"), "-std=c++17", "-O1", "-isystem", os.getenv("OCCT_INCLUDE", "/usr/include/opencascade"), source, "-o", reader,
                        *["-l" + l for l in ("TKDESTEP", "TKXSBase", "TKTopAlgo", "TKBRep", "TKG3d", "TKMath", "TKernel")]], check=True)
    return reader


def case(o, reader, work, path):
    name = path.stem
    ours, theirs = work / f"{name}.ours.{o.format}", work / f"{name}.kicad.{o.format}"
    base = ["pcb", "export", o.format, "-f"]
    if not theirs.exists():
        with tempfile.TemporaryDirectory(dir=work) as own:
            k = subprocess.run([os.environ["KICAD_CLI"], *base, "-o", Path(own) / theirs.name, path], capture_output=True, text=True, timeout=300, cwd=own)
            if (Path(own) / theirs.name).exists(): os.replace(Path(own) / theirs.name, theirs)
            else: return "KiCad made none", (k.stdout + k.stderr).strip()[-150:]
    if ours.exists(): ours.unlink()
    m = subprocess.run([o.ours, *base, "-o", ours, path], capture_output=True, text=True, timeout=300, env={k: v for k, v in os.environ.items() if k != "KICAD_CLI"})
    if not ours.exists(): return "refused", (m.stderr or m.stdout).strip()[-200:]
    a, bad = solids(reader, ours)
    b, worse = solids(reader, theirs)
    why = []
    if bad > worse: why.append(f"{bad} invalid (KiCad {worse})")
    for kind in ("SOLID", "SHEET"):
        lone, box, size = paired(a[kind], b[kind])
        if lone: why.append(f"{len(lone)} {kind.lower()}s alone, {len(a[kind])} against {len(b[kind])}: " + "; ".join(f"{w} {[round(v, 4) for v in x]}" for w, x in lone[:2]))
        if box[0] > o.near: why.append(f"box off {box[0]:.5f}")
        if size[0] > o.part: why.append(f"size off {size[0]:.2e}: {size[1][0]} {size[2][0]}")
    return ("DIFF" if why else "same"), "; ".join(why)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("ours"); p.add_argument("--count", type=int, default=200); p.add_argument("--seed", type=int, default=1)
    p.add_argument("--format", default="brep"); p.add_argument("--only", default=""); p.add_argument("--names", help="a file with names of models"); p.add_argument("--keep"); p.add_argument("--jobs", type=int, default=6)
    p.add_argument("--boards", nargs="*", default=[]); p.add_argument("--near", type=float, default=0.0005); p.add_argument("--part", type=float, default=0.0001)
    o = p.parse_args()
    o.ours = str(Path(o.ours).resolve())
    work = Path(o.keep or tempfile.mkdtemp(prefix="shapes-")).resolve()
    work.mkdir(parents=True, exist_ok=True)
    reader = reader_in(work)
    todo = [Path(b).resolve() for b in o.boards]
    if not todo:
        stock = sorted(f for f in Path(os.environ["KICAD10_3DMODEL_DIR"]).glob("**/*.step") if o.only in f.name and f.stat().st_size < 4e6)
        named = set(Path(o.names).read_text().split()) if o.names else None
        if named: stock = [f for f in stock if f.stem in named]
        for f in random.Random(o.seed).sample(stock, min(o.count, len(stock))):
            to = work / (f.stem.replace(" ", "_") + ".kicad_pcb")
            to.write_text(board(f))
            todo.append(to)
    count = collections.Counter()
    with ThreadPoolExecutor(o.jobs) as pool:
        for b, (how, why) in zip(todo, pool.map(lambda b: case(o, reader, work, b), todo)):
            count[how] += 1
            if how != "same": print(how, b.stem, why)
    print(dict(count))
    return count["same"] != len(todo)


if __name__ == "__main__": sys.exit(main())
