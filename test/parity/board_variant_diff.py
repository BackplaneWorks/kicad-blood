#!/usr/bin/env python3
"""Compare board exports with --variant, --define-var and --drawing-sheet with KiCad's.

usage: board_variant_diff.py CLI BOARD.kicad_pcb... [-v]
KICAD_CLI names KiCad's kicad-cli, WKS a drawing sheet to use. The files, their names, the exit code and
what is said about an error all have to be the same; dates and who wrote a file are left out.
"""
import os, re, shutil, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
from jobset_settings import KICAD, TMP, plain, same

L = ["-l", "F.Cu,F.SilkS,B.SilkS,F.Fab,B.Fab,F.Paste,Edge.Cuts"]
FAB = ["--cdnp", "--sdnp"]

def names(board):
    text = open(board, encoding="utf-8", errors="replace").read()
    i = text.find("(variants")
    if i < 0: return []
    depth = 0
    for j in range(i, len(text)):
        depth += {"(": 1, ")": -1}.get(text[j], 0)
        if depth == 0: break
    return re.findall(r'\(name "([^"]*)"\)', text[i:j])

def cases(board, sheet):
    own = names(board)
    some = [["--variant", v] for v in own[:2]] + ([["--variant", own[0].upper()]] if own else []) + [["--variant", "None such"], ["--variant", "Default"]]
    more = [["-D", "TITLE=Mine", "--define-var", "REV=x"], ["-D", "LONE"], ["-D", "A=b=c"], ["--drawing-sheet", sheet], ["--drawing-sheet", "/none.kicad_wks"],
            ["--variant", own[0] if own else "A", "--variant", "B"]]
    out = []
    for e in some + more:
        out.append(["svg", *L, *FAB, "--mode-single", *e, "-o", "a.svg"])
        out.append(["pdf", *L, *FAB, "--mode-single", "--ibt", *e, "-o", "a.pdf"])
        out.append(["dxf", *L, *FAB, "--mode-single", "--ibt", *e, "-o", "a.dxf"])
        out.append(["gerbers", *L, *FAB, *e, "-o", "g/"])
    v = own[0] if own else "A"
    for f in ("svg", "pdf", "dxf", "gerbers", "pos"):
        end = "/" if f == "gerbers" else "." + f
        lay = [] if f == "pos" else L + ([] if f == "gerbers" else ["--mode-single"])
        out.append([f, *lay, "--variant", v, "-o", "a-${VARIANT}" + end])
        out.append([f, *lay, "--variant", v, "--variant", "B", "-o", "a-${VARIANT}" + end])
        if f != "pos": out.append([f, *lay, "-D", "X=Y", "-o", "a-${X}-${NO}" + end])
    for e in some: out.append(["pos", "--format", "csv", "--units", "mm", "--side", "both", *e, "-o", "a.csv"])
    for e in some: out.append(["pos", "--exclude-dnp", "--exclude-bom", *e, "-o", "a.pos"])
    return out

def run(exe, board, args):
    with tempfile.TemporaryDirectory(dir=TMP) as tmp:
        work = os.path.join(tmp, "p")
        os.mkdir(work)
        stem = board[:-len(".kicad_pcb")]
        for end in (".kicad_pcb", ".kicad_pro", ".kicad_prl", ".kicad_dru"):
            if os.path.exists(stem + end): shutil.copy(stem + end, work)
        r = subprocess.run([exe, "pcb", "export", *args, os.path.basename(board)], cwd=work, capture_output=True, timeout=300,
                           env={**os.environ, "BLOOD_KICAD_NO_BRIDGE": "1", "KICAD_RUNTIME": os.path.dirname(os.path.dirname(KICAD))})
        files = {}
        for d, _, all in os.walk(work):
            for n in all:
                p = os.path.join(d, n)
                if not n.startswith(os.path.basename(stem) + ".kicad_"): files[os.path.relpath(p, work)] = open(p, "rb").read().replace(tmp.encode(), b"TMP")
        return r.returncode, files, r.stderr.decode(errors="replace"), r.stdout.decode(errors="replace")

def one(job):
    cli, board, args = job
    b = run(cli, board, args)
    said = b[2] + b[3]
    if "unsupported command or options" in said or "not drawn natively" in said: return "BRIDGE", board, args, said.strip().split("\n")[0]
    a = run(KICAD, board, args)
    if a[0] != b[0]: return "DIFF", board, args, f"exit {a[0]} != {b[0]}"
    if a[0] and a[2].strip() != b[2].strip(): return "DIFF", board, args, f"says {a[2][-90:]!r} != {b[2][-90:]!r}"
    if a[1].keys() != b[1].keys(): return "DIFF", board, args, f"files {sorted(a[1].keys() ^ b[1].keys())}"
    for n in a[1]:
        x, y = plain(a[1][n]), plain(b[1][n])
        if same(x, y): continue
        if isinstance(x, bytes):
            d = [(p, q) for p, q in zip(x.split(b"\n"), y.split(b"\n")) if p != q]
            return "DIFF", board, args, f"{n} {d[0] if d else 'length'}"[:300]
        return "DIFF", board, args, n
    return "SAME", board, args, ""

if __name__ == "__main__":
    loud = "-v" in sys.argv
    cli, *boards = [a for a in sys.argv[1:] if a != "-v"]
    sheet = os.path.abspath(os.environ["WKS"])
    count = {}
    with ThreadPoolExecutor(6) as pool:
        for what, board, args, why in pool.map(one, [(cli, b, a) for b in boards for a in cases(b, sheet)]):
            count[what] = count.get(what, 0) + 1
            if loud or what != "SAME": print(what, os.path.basename(board), " ".join(args), why)
    print(", ".join(f"{v} {k}" for k, v in sorted(count.items())))
    sys.exit(1 if count.get("DIFF") else 0)
