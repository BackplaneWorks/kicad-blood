#!/usr/bin/env python3
"""Compare plots made with --check-zones with KiCad's.

usage: board_zones_diff.py CLI BOARD.kicad_pcb... [-v]
Every board is plotted as it is and with its zone fills taken out of a copy, so a refill that does
nothing shows. The regions of every copper layer's Gerber file may differ from KiCad's by NEAR mm2 or SHARE of
them, the pictures (PDF, SVG) by a few pixels along edges.
"""
import os, re, shutil, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
from shapely.geometry import Polygon
from shapely.ops import unary_union
from jobset_settings import KICAD, TMP

NEAR, SHARE = 0.01, 5e-6

def bare(text):
    """The board without its zone fills."""
    out, at = [], 0
    for m in re.finditer(r'\(filled_polygon\b', text):
        if m.start() < at: continue
        depth, j = 0, m.start()
        for w in re.finditer(r'"(?:[^"\\]|\\.)*"|[()]', text[m.start():]):
            if w[0] == "(": depth += 1
            elif w[0] == ")":
                depth -= 1
                if depth == 0:
                    j = m.start() + w.end()
                    break
        out.append(text[at:m.start()])
        at = j
    return "".join(out) + text[at:]

def run(exe, work, args, out):
    r = subprocess.run([exe, "pcb", "export", *args, "-o", out, "b.kicad_pcb"], cwd=work, capture_output=True, text=True, timeout=400,
                       env={**os.environ, "BLOOD_KICAD_NO_BRIDGE": "1", "KICAD_RUNTIME": os.path.dirname(os.path.dirname(KICAD))})
    return r.returncode, r.stdout + r.stderr

def picture(path):
    if path.endswith(".pdf"): return subprocess.run(["pdftoppm", "-r", "100", path], capture_output=True).stdout
    import cairosvg
    return cairosvg.svg2png(url=path, output_width=1600, background_color="white")

def far(a, b):
    from PIL import Image, ImageChops
    import io
    x, y = Image.open(io.BytesIO(a)).convert("RGB"), Image.open(io.BytesIO(b)).convert("RGB")
    if x.size != y.size: return 1.0
    h = ImageChops.difference(x, y).convert("L").histogram()
    return sum(h[64:]) / (x.size[0] * x.size[1])

def one(job):
    cli, board, kind = job
    rows = []
    with tempfile.TemporaryDirectory(dir=TMP) as work:
        text = open(board, encoding="utf-8", newline="").read()
        open(work + "/b.kicad_pcb", "w", newline="").write(bare(text) if kind == "bare" else text)
        for end in (".kicad_pro", ".kicad_dru"):
            if os.path.exists(board[:-10] + end): shutil.copy(board[:-10] + end, work + "/b" + end)
        L = ["-l", "F.Cu,B.Cu,Edge.Cuts", "--check-zones"]
        for fmt, args in (("pdf", ["pdf", *L, "--mode-single"]), ("svg", ["svg", *L, "--mode-single", "--exclude-drawing-sheet"]), ("gbr", ["gerbers", *L])):
            names = {}
            try:
                b = run(cli, work, args, f"{work}/blood{'/' if fmt == 'gbr' else '.' + fmt}")
                if "unsupported" in b[1] or "not drawn" in b[1] or "nsupported" in b[1]:
                    rows.append(("BRIDGE", fmt, b[1].strip()[-150:]))
                    continue
                a = run(KICAD, work, args, f"{work}/kicad{'/' if fmt == 'gbr' else '.' + fmt}")
            except subprocess.TimeoutExpired:
                rows.append(("SLOW", fmt, ""))
                continue
            if a[0] != b[0]:
                rows.append(("DIFF", fmt, f"exit {a[0]} != {b[0]} {b[1][-150:]}"))
            elif a[0]: rows.append(("SAME", fmt, "both refuse"))
            elif fmt == "gbr":
                worst = 0.0
                for n in sorted(os.listdir(work + "/kicad")):
                    if n.endswith(".gbrjob"): continue
                    x, y = (gerber(f"{work}/{w}/{n}") for w in ("kicad", "blood"))
                    gap = x.symmetric_difference(y).area
                    worst = max(worst, gap - max(NEAR, SHARE * x.area) if gap else 0.0)
                    names[n] = round(gap, 5)
                rows.append(("DIFF" if worst > 0 else "SAME", fmt, str(names)))
            else:
                f = far(picture(f"{work}/kicad.{fmt}"), picture(f"{work}/blood.{fmt}"))
                rows.append(("DIFF" if f > 2e-5 else "SAME", fmt, f"{f:.2e}"))
    return board, kind, rows

def gerber(path):
    """The regions of a Gerber file, which is how zone fills are written."""
    text, at, ring, parts, on = open(path).read(), (0, 0), [], [], False
    for w in re.findall(r"[^*%]+", text):
        w = w.strip()
        if w == "G36": on, ring = True, []
        elif w == "G37":
            if len(ring) > 2: parts.append(Polygon(ring).buffer(0))
            on, ring = False, []
        elif on and (m := re.fullmatch(r"(?:G0[123])?(?:X(-?\d+))?(?:Y(-?\d+))?(?:I-?\d+)?(?:J-?\d+)?D0([12])", w)):
            at = (int(m[1]) if m[1] else at[0], int(m[2]) if m[2] else at[1])
            if m[3] == "2":
                if len(ring) > 2: parts.append(Polygon(ring).buffer(0))
                ring = []
            ring.append((at[0] / 1e6, at[1] / 1e6))
    return unary_union(parts)

if __name__ == "__main__":
    loud = "-v" in sys.argv
    cli, *boards = [a for a in sys.argv[1:] if a != "-v"]
    count = {}
    with ThreadPoolExecutor(int(os.environ.get("JOBS", "4"))) as pool:
        for board, kind, rows in pool.map(one, [(cli, b, k) for b in boards for k in ("as it is", "bare")]):
            for what, fmt, why in rows:
                count[what] = count.get(what, 0) + 1
                if loud or what != "SAME": print(what, os.path.basename(board), kind, fmt, why, flush=True)
    print(", ".join(f"{v} {k}" for k, v in sorted(count.items())))
    sys.exit(1 if count.get("DIFF") else 0)
