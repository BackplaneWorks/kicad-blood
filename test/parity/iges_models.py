#!/usr/bin/env python3
"""Parts whose models are IGES files, ours beside KiCad's. The files are KiCad's own stock models written by Open CASCADE, as solids and as trimmed faces.

usage: iges_models.py OURS [--count 100] [--seed 1] [--format brep] [--only TEXT] [--mode 0|1] [--files IGS...] [--keep DIR] [--jobs N]
       (KICAD_CLI names KiCad's, KICAD10_3DMODEL_DIR its models)
"""
import argparse, collections, os, random, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
from shapes_with_parts import board, case, reader_in


def writer_in(work):
    writer = work / "to_iges"
    source = Path(__file__).resolve().parent.parent / "step/to_iges.cpp"
    if not writer.exists():
        subprocess.run([os.getenv("CXX", "c++"), "-std=c++17", "-O1", "-isystem", os.getenv("OCCT_INCLUDE", "/usr/include/opencascade"), source, "-o", writer,
                        *["-l" + l for l in ("TKDEIGES", "TKDESTEP", "TKXSBase", "TKTopAlgo", "TKBRep", "TKG3d", "TKMath", "TKernel")]], check=True)
    return writer


def main():
    p = argparse.ArgumentParser()
    p.add_argument("ours"); p.add_argument("--count", type=int, default=100); p.add_argument("--seed", type=int, default=1); p.add_argument("--mode", choices="01")
    p.add_argument("--format", default="brep"); p.add_argument("--only", default=""); p.add_argument("--keep"); p.add_argument("--jobs", type=int, default=6)
    p.add_argument("--files", nargs="*", default=[]); p.add_argument("--near", type=float, default=0.0005); p.add_argument("--part", type=float, default=0.0001)
    o = p.parse_args()
    o.ours = str(Path(o.ours).resolve())
    work = Path(o.keep or tempfile.mkdtemp(prefix="iges-")).resolve()
    work.mkdir(parents=True, exist_ok=True)
    reader, writer = reader_in(work), writer_in(work)
    files = [Path(f).resolve() for f in o.files]
    if not files:
        stock = sorted(f for f in Path(os.environ["KICAD10_3DMODEL_DIR"]).glob("**/*.step") if o.only in f.name and f.stat().st_size < 1.5e6)
        jobs = [(f, m, work / f"{f.stem.replace(' ', '_')}.{m}.igs") for f in random.Random(o.seed).sample(stock, min(o.count, len(stock))) for m in (o.mode or "01")]
        with ThreadPoolExecutor(o.jobs) as pool:
            list(pool.map(lambda j: j[2].exists() or subprocess.run([writer, j[0], j[2], j[1]], capture_output=True, timeout=120), jobs))
        files = [j[2] for j in jobs if j[2].exists()]
    todo = []
    for f in files:
        to = work / f"{f.stem}_igs.kicad_pcb"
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
