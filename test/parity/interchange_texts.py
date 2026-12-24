#!/usr/bin/env python3
"""Compare expressions and variables in the texts of IPC-2581 exports with kicad-cli.

One board per kind of text holds a grid of texts, each in a cell of its own;
the strokes in a cell must be the same to 3 nm. The boards lie in a Git
repository made for them, so version control answers too.

usage: interchange_texts.py BLOOD_CLI
"""
import collections, concurrent.futures, os, re, subprocess, sys, tempfile
from pathlib import Path

ORACLE = os.environ.get("KICAD_ORACLE_CLI", str(Path.home() / ".backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli"))
TEXTS = [
    "@{1+2}", "a @{1/3} b", "@{${N}*2}", "@{${N}+${M}}", "@{upper('${TITLE}')}", "${N}@{1}", "@{1}${N}", "@{${NONE}+1}",
    "@{1+}", "@{x} @{2}", "@{1+2", "a @{1+2", "a @{${N}+2", "@{1} @{2", "@{1+2 b", "@{", "a @{ b", "@{}", "@", "@ {1}", "\\\\@{1+2}",
    "@{'a{b'}", "@{'${REVISION}'+1}", "@{if(${N}>2,'big','small')}", "${EXPR}", "@{${EXPR}}", "${OPEN}", "${OPEN} b", "@{\\\"q\\\"+1}",
    "@{format(${N}/3,2)}", "@{1 mm + 1 in}", "~{@{1+2}}", "@{'~{x}'}", "@{1}{slash}@{2}", "@{'{slash}'}", "@{'a\\nb'}", "@{1+2}\\n@{3}",
    "@{vcsidentifier(7)}", "@{vcsidentifier()}", "@{vcsbranch()}", "@{vcsidentifier(7", "r@{vcsidentifier(7)} ${REVISION}", "@{vcsnearestlabel()}",
    "@{vcslabeldistance()}", "@{vcsauthor()}", "@{vcsauthoremail()}", "@{vcsdirty()}", "@{vcscommitdate()}", "@{vcsfileidentifier('t.kicad_pcb')}",
    "@{vcsbranch(1)}", "@{vcsidentifier(${N})}", "@{dateformat(20000,'long')}", "@{dateformat(20000,'US')}", "@{currency(5)}",
    "${LAYER}@{1}", "@{'${LAYER}'}", "@{'${CURRENT_DATE}'}", "@{dateformat(today())}", "%%@{1}", "${N", "@{${N", "@{1}@{2}@{3", "}@{1}{", "@{(1}", "@{(1",
    "x ${N", "${N b", "${NONE", "${NONE b", "@{${N}", "@{${NONE", "${LAYER", "{slash", "@{1+2} {", "a ${N} ${M", "@{'{'}", "@{'}'}", "@{'{}'}",
    "@{'x{y}z'}", "~{@{1", "~{a", "~{${N", "@{'a{b'} @{1}", "@{'a{'+'b}'}", "\\\\@{1", "\\\\${N}", "\\\\${N", "%%${N}%%", "@{2${N",
    "${${N}}", "${${KEY}}", "${N}}", "@{1}}", "@{vcsidentifier(${N}", "@{upper(vcsbranch())}", "@{'@{1}'}", "@{'${OPEN}'}",
]
ON_PART = ["${REFERENCE}@{1}", "@{'${REFERENCE}'}", "@{upper('${VALUE}')}", "@{${VALUE}+1}", "${REFERENCE", "@{'${REFERENCE}'", "%R@{1}", "@{'%V'}"]
WIDE, HIGH, ROW = 120, 12, 3  # KiCad loses its way in boxes further than half a metre out
FONT = '(effects (font (size 0.5 0.5) (thickness 0.08)))'
HEAD = '''(kicad_pcb (version 20260206) (generator "pcbnew") (general (thickness 1.6)) (paper "A4")
(title_block (title "Some title") (rev "B2")) (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user "F.Silkscreen") (35 "F.Fab" user) (25 "Edge.Cuts" user))
(gr_rect (start -90 -40) (end 340 480) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))
'''


def item(kind, i, text):
    x, y = i % ROW * WIDE, i // ROW * HIGH
    if kind == "text": return f'(gr_text "{text}" (at {x} {y} 0) (layer "F.SilkS") {FONT})'
    if kind == "box": return f'(gr_text_box "{text}" (start {x - 40} {y - 4}) (end {x + 40} {y + 4}) (margins 0.5 0.5 0.5 0.5) (layer "F.SilkS") {FONT} (border no))'
    part = f'(footprint "L:P" (layer "F.Cu") (at {x} {y}) (property "Reference" "R{i}" (at 0 0) (layer "F.Fab") (hide yes) {FONT}) (property "Value" "4" (at 0 0) (layer "F.Fab") (hide yes) {FONT}) '
    if kind == "field": return part + f'(property "Note" "{text}" (at 0 0 0) (layer "F.SilkS") {FONT}))'
    return part + f'(fp_text user "{text}" (at 0 0 0) (layer "F.SilkS") {FONT}))'


def cells(cli, board, out):
    env = {k: v for k, v in os.environ.items() if not k.startswith("BLOOD_KICAD")}
    done = subprocess.run([cli, "pcb", "export", "ipc2581", "-o", out, board], capture_output=True, text=True, env=env)
    if done.returncode: sys.exit(f"{cli}: {done.stdout[-300:]}{done.stderr[-300:]}")
    got = collections.defaultdict(list)
    for body in re.findall(r"<LayerFeature .*?</LayerFeature>", Path(out).read_text(), re.S):
        if not re.search(r'layerRef="F\.Silk', body[:80]): continue
        for f in re.findall(r"<Features>.*?</Features>", body, re.S):
            at = re.search(r'<Location x="([^"]+)" y="([^"]+)"', f)
            dx, dy = (float(at[1]), float(at[2])) if at else (0, 0)
            for x, y in re.findall(r'<Poly\w+ x="([^"]+)" y="([^"]+)"', f):
                x, y = float(x) + dx, float(y) + dy
                got[round(x / WIDE) + round(-y / HIGH) * ROW].append((x, y))
    return {k: sorted(v) for k, v in got.items()}


def alike(a, b):
    return len(a) == len(b) and all(abs(p[0] - q[0]) < 3e-6 and abs(p[1] - q[1]) < 3e-6 for p, q in zip(a, b))


def main():
    cli = str(Path(sys.argv[1]).resolve())
    bad = total = 0
    with tempfile.TemporaryDirectory() as tmp, concurrent.futures.ThreadPoolExecutor(8) as pool:
        env = dict(os.environ, GIT_CONFIG_GLOBAL="/dev/null", GIT_CONFIG_SYSTEM="/dev/null", GIT_AUTHOR_DATE="2024-05-06T07:08:09Z", GIT_COMMITTER_DATE="2024-05-06T07:08:09Z")
        git = lambda *a: subprocess.run(["git", "-C", tmp, "-c", "user.name=Some One", "-c", "user.email=some@one.test", *a], check=True, capture_output=True, env=env)
        git("init", "-b", "main")
        kinds = {"text": TEXTS, "box": TEXTS, "part": TEXTS + ON_PART, "field": TEXTS + ON_PART}
        for kind, texts in kinds.items():
            Path(tmp, f"{kind}.kicad_pcb").write_text(HEAD + "\n".join(item(kind, i, t) for i, t in enumerate(texts)) + ")\n")
            Path(tmp, f"{kind}.kicad_pro").write_text('{"text_variables": {"N": "4", "M": "2.5", "EXPR": "@{2*3}", "OPEN": "@{2*3", "KEY": "M"}}')
        Path(tmp, "t.kicad_pcb").write_text("x")
        git("add", "."); git("commit", "-m", "One"); git("tag", "v1"); git("commit", "--allow-empty", "-m", "Two")
        jobs = {(k, w): pool.submit(cells, c, f"{tmp}/{k}.kicad_pcb", f"{tmp}/{k}-{w}.xml") for k in kinds for w, c in (("kicad", ORACLE), ("ours", cli))}
        for kind, texts in kinds.items():
            a, b = jobs[kind, "kicad"].result(), jobs[kind, "ours"].result()
            for i, t in enumerate(texts):
                total += 1
                if not alike(a.get(i, []), b.get(i, [])):
                    bad += 1
                    print(f"FAIL {kind} {t!r}: {len(a.get(i, []))} points, ours {len(b.get(i, []))}")
            if not any(a.values()): sys.exit(f"{kind}: kicad-cli drew no texts")
    print(f"{total - bad}/{total} texts the same")
    sys.exit(bad > 0)


main()
