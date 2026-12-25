#!/usr/bin/env python3
"""The schematics of variable_oracle.py plotted to SVG by kicad-cli and by our kicad_cli.

usage: plot_oracle.py KICAD_CLI OURS [SCHEMATICS] [SEED]      env: DUMP=folder keeps the files, SHOW=examples of each kind,
     FRAME=1 plots the drawing sheet too, FRAME=2 one that asks for everything a page knows, CENTRED=1 leaves every field at the origin, in the middle of its text,
     FORMAT=pdf, ps or dxf plots that instead
A page is a row of shapes and texts. Counts the pages that differ and what differs on them: a text, how a text stands
(anchor, size), a shape that only one of them has, the order, and coordinates by how far they are off."""
import collections, json, os, random, re, subprocess, sys, glob
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import variable_oracle as v

FLAGS = [] if os.environ.get("FRAME") else ["--exclude-drawing-sheet"]
SHOW = int(os.environ.get("SHOW", 2))


def shapes(path):
    """Every shape as (what it is, its numbers), in the order drawn. A text's strokes go with it."""
    s = open(path).read()
    s = re.sub(r"<title>.*?</title>", "", s, flags=re.S)
    out, style = [], ""
    for m in re.finditer(r'<g class="stroked-text"><desc>(.*?)</desc>(.*?)</g>|<g [^>]*style="([^"]*)"|<text ([^>]*)>|<(path|rect|circle|polyline|polygon|ellipse|g transform)\b([^>]*)>', s, re.S):
        if m[1] is not None: kind, body = "strokes " + m[1], m[2]
        elif m[3] is not None: style = " ".join(m[3].split()); continue
        elif m[4] is not None: kind, body = "text " + " ".join(re.findall(r'(?:text-anchor|lengthAdjust|opacity)="[^"]*"', m[4])), m[4]
        else: kind, body = m[5] + " " + style, m[6]
        n = [float(x) for x in re.findall(r"-?\d+\.?\d*", body)]
        if m[1] is None: kind += " " + " ".join(re.sub(r"-?\d+\.?\d*", "#", re.sub(r'(?:text-anchor|lengthAdjust|opacity)="[^"]*"', "", body)).split())
        out.append((kind, n))
    return out


def moved(k, d):
    """Gives the fields of the symbols places, angles and justifications of their own."""
    r = random.Random(v.SEED * 7919 + k)
    def one(m):
        at = "(at %.2f %.2f %d)" % (25.4 * r.randint(1, 6) + 1.27 * r.randint(-4, 4), 50.8 + 1.27 * r.randint(-6, 6), r.choice([0, 0, 90]))
        way = [w for w in (r.choice(["", "left", "right"]), r.choice(["", "top", "bottom"])) if w]
        return "%s%s (effects (font (size 1.27 1.27))%s%s)" % (m[1], at, " (justify %s)" % " ".join(way) if way else "", " (hide yes)" if r.random() < .1 else "")
    for f in "ab":
        p = d + "/%s.kicad_sch" % f
        s = open(p).read()
        at = s.index("(symbol (lib_id")
        open(p, "w").write(s[:at] + re.sub(r'(\(property "(?:[^"\\]|\\.)*" "(?:[^"\\]|\\.)*" )\(at 0 0 0\) \(effects \(font \(size 1.27 1.27\)\)\)', one, s[at:]))


ASKED = ["#", "##", "SHEETNAME", "SHEETPATH", "FILENAME", "PAPER", "LAYER", "VARIANT", "VARIANT_DESC", "TITLE", "ISSUE_DATE", "REVISION", "COMPANY", "COMMENT1", "COMMENT4",
         "COMMENT5", "COMMENT0", "TV", "TV2", "SELF", "LOOP", "NOPE", "PROJECTNAME", "", "KICAD_VERSION", "SHEETFILE", "DNP"]


def framed(k, d):
    """A drawing sheet of its own, with texts that ask for everything a page knows."""
    r = random.Random(v.SEED * 104729 + k)
    def text():
        n = lambda: "${%s}" % r.choice(ASKED)
        return r.choice([n, n, n, lambda: n() + r.choice([" ", "", "{slash}", "@{1+1}"]) + n(), lambda: "\\" + n() + " " + n(), lambda: "${${TV2}}", lambda: "@{2*${TV}}", lambda: "${" + r.choice(ASKED), lambda: "@{\"" + n() + "\"}"])()
    rows = ["(tbtext %s (name \"\") (pos 150 %d) (font (size 1.5 1.5)))" % (v.q(text()), 10 + 5 * i) for i in range(24)]
    open(d + "/f.kicad_wks", "w").write('(kicad_wks (version 20231118) (generator "pl_editor") (generator_version "10.0") (setup (textsize 1.5 1.5) (linewidth 0.15) (textlinewidth 0.15) '
                                        '(left_margin 10) (right_margin 10) (top_margin 10) (bottom_margin 10)) %s)' % "\n".join(rows))
    p = json.load(open(d + "/a.kicad_pro"))
    p["schematic"]["page_layout_descr_file"] = "f.kicad_wks"
    json.dump(p, open(d + "/a.kicad_pro", "w"))


def unlike(form, ours, kicad):
    """What differs between two PDF, PostScript or DXF files, as test/parity's own comparisons see them."""
    sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../test/parity"))
    if form == "ps":
        import ps_diff
        said = ps_diff.compare(ours, kicad)
        return [("ps", said)] if said else []
    if form == "dxf":
        import sch_dxf_diff
        a, b = (sch_dxf_diff.drawing(Path(f)) for f in (kicad, ours))
    else:
        import plot_diff
        a, b = plot_diff.pdf_shapes(Path(kicad)), plot_diff.without_drive_colons(plot_diff.pdf_shapes(Path(ours)))
        # KiCad writes the points of a curve on lines of their own.
        a, b = ([" ".join(x.split()) for x in y.elements()] for y in (a, b))
        a, b = collections.Counter(a), collections.Counter(b)
    return [("%s: only %s" % (form, who), str(x)[:400].replace("\n", " ")) for who, more in (("KiCad has", a - b), ("we have", b - a)) for x in more.elements()]


def other(d, form):
    """The rows of one schematic in another format."""
    said = {}
    for tool, out in ((v.K, "k"), (v.O, "o")):
        r = subprocess.run([tool, "sch", "export", form, *FLAGS, "-o", d + "/" + out + ("/a.pdf" if form == "pdf" else ""), d + "/a.kicad_sch"], capture_output=True, text=True,
                           timeout=60, preexec_fn=v.small, env=dict(os.environ, BLOOD_KICAD_NO_BRIDGE="1"))
        said[out] = " ".join(r.stderr.split())[:200]
    rows = []
    for f in sorted(glob.glob(glob.escape(d) + "/k/*." + form)):
        g, name = d + "/o/" + os.path.basename(f), os.path.basename(d) + " " + os.path.basename(f)
        rows.append((name, unlike(form, g, f) if os.path.exists(g) else [("no page of ours", said["o"])]))
    return rows or [(os.path.basename(d), [("KiCad plots nothing", d)])]


def plot(k):
    d = v.write(k)
    if os.environ.get("FRAME") == "2": framed(k, d)
    if not os.environ.get("CENTRED"): moved(k, d)
    if os.environ.get("FORMAT"):
        for out in "ko": os.makedirs(d + "/" + out, exist_ok=True)
        return other(d, os.environ["FORMAT"])
    for tool, out in ((v.K, "k"), (v.O, "o")):
        subprocess.run([tool, "sch", "export", "svg", *FLAGS, "-o", d + "/" + out, d + "/a.kicad_sch"], capture_output=True, timeout=60,
                       preexec_fn=v.small, env=dict(os.environ, BLOOD_KICAD_NO_BRIDGE="1"))
    rows = []
    for f in sorted(glob.glob(glob.escape(d) + "/k/*.svg")):
        g = d + "/o/" + os.path.basename(f)
        name = "%d %s" % (k, os.path.basename(f))
        if not os.path.exists(g): rows.append((name, [("no page of ours", "")])); continue
        a, b = shapes(f), shapes(g)
        why = []
        if a != b:
            near = lambda x: (x[0], tuple(round(n, 2) for n in x[1]))
            A, B = collections.Counter(map(near, a)), collections.Counter(map(near, b))
            lost, more = list((A - B).elements()), list((B - A).elements())
            for x in lost: why.append(("only KiCad has: " + x[0].split(" ")[0], x[0][:110] + " " + str(x[1][:4])))
            for x in more: why.append(("only we have: " + x[0].split(" ")[0], x[0][:110] + " " + str(x[1][:4])))
            if not lost and not more:
                if [near(x) for x in a] != [near(x) for x in b]:
                    i = next(i for i in range(len(a)) if near(a[i]) != near(b[i]))
                    why.append(("order", "at %d of %d: %s | %s" % (i, len(a), a[i][0][:60], b[i][0][:60])))
                else:
                    off = max(abs(p - q) for x, y in zip(a, b) for p, q in zip(x[1], y[1]))
                    why.append(("coordinates up to %.4f" % off, ""))
        rows.append((name, why))
    return rows or [("%d" % k, [("KiCad plots nothing", d)])]


same, bad, kinds, example = 0, 0, collections.Counter(), {}
with ThreadPoolExecutor(2) as pool:
    for rows in pool.map(plot, range(v.N)):
        for name, why in rows:
            if not why: same += 1; continue
            bad += 1
            for kind, about in why:
                kinds[kind] += 1
                example.setdefault(kind, []).append(name + ": " + about)
for kind, n in kinds.most_common():
    print(n, "x", kind)
    for e in example[kind][:SHOW]: print("     ", e)
print("%d pages the same, %d differ" % (same, bad))
