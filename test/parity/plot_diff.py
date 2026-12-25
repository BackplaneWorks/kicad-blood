#!/usr/bin/env python3
"""Compare plotted SVG and PDF files with kicad-cli's, shape by shape and as pictures.

    plot_diff.py BLOOD_CLI|kicad-cli [CASE ...] [-v] [--keep DIR] [BOARD ...]

SVG: every shape, with the style it is drawn in, must be in both files the same
number of times, to the last printed digit. A text counts as one shape, with its
hidden string and all its strokes. The order of shapes is KiCad's own R-tree order,
so it is checked by the picture instead: overlapping shapes in another order give
other pixels. Which of two crossing wires is on top follows from that order alone, so
up to ORDER pixels a page may differ when every shape matches; they are still reported.
A filled polygon without an edge may start at another of its points, since Clipper picks
that by the order of its sweep and it draws nothing. For the same reason points in the
middle of a straight side are skipped. All its corners must be the same, to the last
digit, in the same order and the same direction. PDF:
the same comparison on each page's drawing operators, with the glyphs they draw, and the
links, menus, bookmarks and document facts.
"""
import collections, concurrent.futures as cf, fractions, hashlib, os, re, shutil, subprocess, sys, tempfile, zlib
import itertools
from pathlib import Path

import numpy as np
from PIL import Image

Image.MAX_IMAGE_PIXELS = None
ORACLE = os.environ.get("KICAD_CLI") or str(Path.home() / ".backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli")
J = Path(os.environ.get("KICAD_BOARDS") or Path.home() / "Documents/kicad-boards")
BOARDS = {
    "QPP": J / "Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler",
    "FCC": J / "usb-test-board/usb-test-board",
    "FM1": J / "MVAVE_FM1/boards/fm1_main/fm1_main",
}
LAYERS = "F.Cu,B.Cu,F.Silkscreen,F.Mask,F.Fab,Edge.Cuts"
MORE = "In1.Cu,B.Silkscreen,B.Mask,F.Paste,B.Paste,B.Fab,F.Courtyard,User.Drawings,User.Comments,Edge.Cuts"
CASES = {
    "sch-svg": lambda b, out: ["sch", "export", "svg", "-o", f"{out}/", f"{b}.kicad_sch"],
    "sch-pdf": lambda b, out: ["sch", "export", "pdf", "-o", f"{out}/sch.pdf", f"{b}.kicad_sch"],
    "sch-svg-bare": lambda b, out: ["sch", "export", "svg", "-e", "-n", "-o", f"{out}/", f"{b}.kicad_sch"],
    "sch-pdf-bare": lambda b, out: ["sch", "export", "pdf", "-e", "-n", "--exclude-pdf-property-popups", "--exclude-pdf-hierarchical-links",
                                    "--exclude-pdf-metadata", "-o", f"{out}/sch.pdf", f"{b}.kicad_sch"],
    "sch-svg-variant": lambda b, out: ["sch", "export", "svg", "-e", "--variant", "B", "-o", f"{out}/", f"{b}.kicad_sch"],
    "sch-pdf-variant": lambda b, out: ["sch", "export", "pdf", "--exclude-pdf-hierarchical-links", "--variant", "B", "-o", f"{out}/sch.pdf", f"{b}.kicad_sch"],
    "sch-pdf-menus": lambda b, out: ["sch", "export", "pdf", "--exclude-pdf-hierarchical-links", "-o", f"{out}/sch.pdf", f"{b}.kicad_sch"],
    "pcb-svg": lambda b, out: ["pcb", "export", "svg", "--mode-multi", "-l", LAYERS, "-o", f"{out}/", f"{b}.kicad_pcb"],
    "pcb-svg-back": lambda b, out: ["pcb", "export", "svg", "--mode-multi", "-l", MORE, "-o", f"{out}/", f"{b}.kicad_pcb"],
    "pcb-pdf": lambda b, out: ["pcb", "export", "pdf", "--mode-single", "--no-property-popups", "-l", "F.Cu,F.Mask,F.Silkscreen,Edge.Cuts",
                               "-o", f"{out}/pcb.pdf", f"{b}.kicad_pcb"],
    "pcb-pdf-pages": lambda b, out: ["pcb", "export", "pdf", "--mode-multipage", "--no-property-popups", "--ibt", "-l", MORE,
                                     "--cl", "Edge.Cuts", "-o", f"{out}/pcb.pdf", f"{b}.kicad_pcb"],
    "pcb-svg-fit": lambda b, out: ["pcb", "export", "svg", "--mode-single", "--page-size-mode", "2", "--exclude-drawing-sheet", "-l", "F.Cu,B.Cu,F.Mask,F.SilkS,Edge.Cuts", "-o", f"{out}/{b.name if hasattr(b, 'name') else 'fit'}.svg", f"{b}.kicad_pcb"],
    "pcb-svg-clear": lambda b, out: ["pcb", "export", "svg", "--mode-multi", "--subtract-soldermask", "--exclude-drawing-sheet", "-l", "F.SilkS,B.SilkS",
                                     "-o", f"{out}/", f"{b}.kicad_pcb"],
    "pcb-pdf-clear": lambda b, out: ["pcb", "export", "pdf", "--mode-multipage", "--layers", "F.Cu,F.Mask,F.SilkS,B.Cu,B.Mask,B.SilkS", "--black-and-white",
                                     "--subtract-soldermask", "--drill-shape-opt", "2", "-o", f"{out}/pcb.pdf", f"{b}.kicad_pcb"],
    "pcb-pdf-top": lambda b, out: ["pcb", "export", "pdf", "--mode-single", "-l", "F.Fab,F.Courtyard,Edge.Cuts", "--black-and-white",
                                   "--sketch-pads-on-fab-layers", "--crossout-DNP-footprints-on-fab-layers", "--drill-shape-opt", "0", "--scale", "0", "-o", f"{out}/pcb.pdf", f"{b}.kicad_pcb"],
    "pcb-pdf-bottom": lambda b, out: ["pcb", "export", "pdf", "--mode-single", "-l", "B.Fab,B.Courtyard,Edge.Cuts", "--mirror", "--black-and-white",
                                      "--sketch-pads-on-fab-layers", "--crossout-DNP-footprints-on-fab-layers", "--drill-shape-opt", "0", "--scale", "0", "-o", f"{out}/pcb.pdf", f"{b}.kicad_pcb"],
    "pcb-pdf-numbers": lambda b, out: ["pcb", "export", "pdf", "--mode-multipage", "--ibt", "-l", "F.Fab,B.Fab,F.Silkscreen", "--mirror", "--sketch-DNP-footprints-on-fab-layers",
                                       "--sketch-pads-on-fab-layers", "--crossout-DNP-footprints-on-fab-layers", "--sketch-pad-numbers", "--scale", "1.5", "-o", f"{out}/pcb.pdf", f"{b}.kicad_pcb"],
    "pcb-svg-fab": lambda b, out: ["pcb", "export", "svg", "--mode-multi", "-l", "F.Fab,B.Fab", "--sketch-pads-on-fab-layers", "--crossout-DNP-footprints-on-fab-layers", "--sketch-pad-numbers",
                                   "-o", f"{out}/", f"{b}.kicad_pcb"],
    "pcb-svg-variant": lambda b, out: ["pcb", "export", "svg", "--mode-multi", "-l", "F.Fab,F.Silkscreen,F.Mask", "--variant", "B", "-o", f"{out}/", f"{b}.kicad_pcb"],
    "pcb-pdf-variant": lambda b, out: ["pcb", "export", "pdf", "--mode-single", "-l", "F.Fab,F.Silkscreen,Edge.Cuts", "--crossout-DNP-footprints-on-fab-layers", "--variant", "B",
                                       "-o", f"{out}/pcb.pdf", f"{b}.kicad_pcb"],
    "pcb-pdf-menus": lambda b, out: ["pcb", "export", "pdf", "--mode-separate", "--black-and-white", "-l", LAYERS, "-o", f"{out}/", f"{b}.kicad_pcb"],
}
DPI = 100
# A pixel differs when a channel is off by more than this, out of 255.
LEVEL = 24
# Pixels a page may differ through drawing order alone.
ORDER = 64

TOKEN = re.compile(r'<g style="(?P<style>[^"]*)"[^>]*>|(?P<text><g class="stroked-text">.*?</g>)'
                   r'|(?P<hidden>(?:<g transform="[^"]*">\n)?<text .*?</text>\n(?:</g>\n)?)'
                   r'|(?P<image><image .*?/>)|(?P<shape><(?:path|circle|rect|line) .*?/>)', re.S)


RING = re.compile(r'(<path style="fill:#[^"]*stroke:none;[^"]*"\s*d="M )([^A-Za-z"]*?)(\s*Z" />)')


def corners(points):
    """The points of a closed ring that are not in the middle of a straight side."""
    p = [tuple(fractions.Fraction(v) for v in q.split(",")) for q in points]
    keep = [i for i in range(len(p)) if p[i] != p[i - 1]]
    p, points = [p[i] for i in keep], [points[i] for i in keep]
    out = []
    for i, (x, y) in enumerate(p):
        (a, b), (c, d) = p[i - 1], p[(i + 1) % len(p)]
        if (x - a) * (d - y) != (y - b) * (c - x) or (x - a) * (c - x) + (y - b) * (d - y) < 0:
            out.append(points[i])
    return out or points or ["0,0"]


def from_first(points):
    """The same closed ring, starting where that gives the smallest list."""
    points = corners(points)
    low = min(points)
    return min(points[i:] + points[:i] for i, p in enumerate(points) if p == low)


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
            # KiCad leaves out the padding at the end.
            data = re.sub(r"[\s=]", "", re.search(r"base64,([^\"]*)", m[0])[1])
            data += "=" * (-len(data) % 4)
            pixels = Image.open(io.BytesIO(base64.b64decode(data))).convert("RGBA")
            out[re.sub(r"base64,[^\"]*", hashlib.sha1(pixels.tobytes()).hexdigest(), m[0])] += 1
        else:
            # A polygon carries its whole style, so the group around it means nothing.
            ring = RING.fullmatch(m[0])
            shape = ring[1] + "\n".join(from_first(ring[2].split())) + ring[3] if ring else m[0]
            out[shape if 'style="' in shape else f"{style}\n{shape}"] += 1
    return out


def pdf_objects(path):
    """Every object of the file by number, as (dictionary text, stream bytes)."""
    data = path.read_bytes()
    start = int(re.search(rb"startxref\n(\d+)", data)[1])
    count = int(re.match(rb"xref\n0 (\d+)\n", data[start:])[1])
    table = data[data.index(b"\n", start + 5) + 1:]
    out = {}
    for n in range(1, count):
        at = int(table[20 * n:20 * n + 10])
        head = b"%d 0 obj\n" % n
        if data[at:at + len(head)] != head:
            raise ValueError(f"{path}: the table is wrong about object {n}")
        at += len(head)
        end = data.index(b"endobj", at)
        mark = data.find(b"stream\n", at, end)
        if mark >= 0:
            text = data[at:mark].decode("latin1")
            size, ref = re.search(r"/Length (\d+)( 0 R)?", text).groups()
            size = int(data[int(table[20 * int(size):][:10]):][:40].split(b"\n", 2)[1]) if ref else int(size)
            body = data[mark + 7:mark + 7 + size]
            out[n] = text, zlib.decompress(body) if "FlateDecode" in text else body
        else:
            out[n] = data[at:end].decode("latin1"), b""
    return out, re.search(rb"/Root (\d+)", data)[1], re.search(rb"/Info (\d+)", data)[1]


def pdf_fonts(objects):
    """Resource name -> what each code draws and which text it stands for."""
    out = {}
    for text, _ in objects.values():
        name = re.search(r"/Subtype /Type3\n/Name /(\w+)", text)
        if not name:
            continue
        procs = dict(re.findall(r"/([.\w]+) (\d+) 0 R", objects[int(re.search(r"/CharProcs (\d+)", text)[1])][0]))
        names = re.search(r"/Differences \[ 0 (.*?) \]", text)[1].split()
        widths = re.search(r"/Widths \[(.*?)\]", text)[1].split()
        chars = dict(re.findall(r"<(\w\w)> <(\w+)>", objects[int(re.search(r"/ToUnicode (\d+)", text)[1])][1].decode()))
        out[name[1]] = [(chars.get(f"{k:02X}"), widths[k], objects[int(procs[g[1:]])][1].decode())
                        for k, g in enumerate(names)]
    # Fonts put in whole: each code is a letter of the font file.
    names = {k: int(n) for t, _ in objects.values() for k, n in re.findall(r"/(KiCadOutline\d+) (\d+) 0 R", t)}
    for name, n in names.items():
        part = lambda key, text: objects[int(re.search(rf"/{key} (?:\[ )?(\d+)", text)[1])]
        top = objects[n][0]
        kid = part("DescendantFonts", top)[0]
        about = part("FontDescriptor", kid)[0]
        # The six letters before the name count the fonts, in no fixed order.
        plain = re.sub(r"[A-Z]{6}\+", "", re.sub(r"/FontFile2 \d+ 0 R", "", about))
        font = hashlib.sha1((plain + re.sub(r"[A-Z]{6}\+|\d+ 0 R|/W .*", "", top + kid)).encode() + part("FontFile2", about)[1]).hexdigest()
        gids = part("CIDToGIDMap", kid)[1]
        widths = re.search(r"/W \[ 1 \[(.*?)\]", kid)[1].split()
        chars = dict(re.findall(r"<(\w{4})> <(\w+)>", part("ToUnicode", top)[1].decode()))
        out[name] = [("", "0", font)] + [(chars.get(f"{k:04X}"), w, f"{int.from_bytes(gids[2 * k:2 * k + 2], 'big')} {font}")
                                         for k, w in enumerate(widths, 1)]
    return out


def pdf_ring(line):
    """A filled outline without an edge, starting at its smallest point."""
    m = re.fullmatch(r"((?:\S+ \S+ [ml] ){3,})h f", line)
    if not m:
        return line
    points = [p.replace(" ", ",") for p in re.findall(r"(\S+ \S+) [ml] ", m[1])]
    return " ".join(from_first(points)) + " h f"


def pdf_words(line, fonts):
    """The line with every shown byte replaced by its character and drawing."""
    def shown(m):
        raw = re.sub(rb"\\([0-7]{3}|.)", lambda e: bytes([int(e[1], 8)]) if len(e[1]) == 3 else e[1], m[3].encode("latin1"))
        glyphs = [fonts[m[1]][k] for k in raw]
        return f"{m[2]} Tf {''.join(chr(int(g[0], 16)) for g in glyphs)!r} {hashlib.sha1(repr(glyphs).encode()).hexdigest()[:12]}"
    def whole(m):
        glyphs = [fonts[m[1]][int(m[3][k:k + 4], 16)] for k in range(0, len(m[3]), 4)]
        return f"{m[2]} Tf {[g[0] for g in glyphs]} {hashlib.sha1(repr(glyphs).encode()).hexdigest()[:12]}"
    line = re.sub(r"/(KiCadOutline\d+) (\S+) Tf <(\w+)> Tj", whole, line)
    return re.sub(r"/(KiCadStroke\d+) (\S+) Tf \(((?:\\.|[^\\)])*)\) Tj", shown, line)


def without_drive_colons(shapes):
    """Our links to a file on a Windows drive as KiCad 17.4 writes them. It leaves the colon out, file:///C/a, and
    ours has it on purpose. Only our side is changed, so a colon that only KiCad has still differs."""
    out = collections.Counter()
    for item, n in shapes.items():
        out[re.sub(r"(?<=file:///)([A-Za-z]):/", r"\1/", item) if re.match(r"\d+ note ", item) else item] += n
    return out


def pdf_shapes(path):
    """Each page's drawing operators, every one with the graphics state it is drawn in,
    and what the file holds besides: links, menus, bookmarks and what it says about itself."""
    objects, root, info = pdf_objects(path)
    fonts = pdf_fonts(objects)
    alpha = {str(n): re.search(r"/ca (\S+)", t)[1] for n, (t, _) in objects.items() if "/ExtGState /ca" in t}
    images = {}
    for n, (t, body) in objects.items():
        if "/Subtype /Image" in t:
            mask = re.search(r"/SMask (\d+)", t)
            parts = [re.search(r"/Width \d+\n/Height \d+", t)[0], body, objects[int(mask[1])][1] if mask else b""]
            images[f"/Im{n} Do"] = "Do " + hashlib.sha1(repr(parts).encode()).hexdigest()
    out = collections.Counter()
    tree = objects[int(re.search(r"/Pages (\d+)", objects[int(root)][0])[1])][0]
    pages = [int(n) for n in re.findall(r"(\d+) 0 R", tree)]
    order = {str(p): f"page {n}" for n, p in enumerate(pages, 1)}
    target = lambda t: re.sub(r"(\d+) 0 R", lambda m: order[m[1]], t)
    for n, page in enumerate(pages, 1):
        dic = objects[page][0]
        out[f"page {n} " + re.search(r"/MediaBox \[.*?\]", dic)[0]] += 1
        state, points = {"d": "[] 0 d", "gs": "1", "rg": "0 0 0 rg", "RG": "0 0 0 RG"}, []
        for line in objects[int(re.search(r"/Contents (\d+)", dic)[1])][1].decode("latin1").splitlines():
            op = line.rsplit(None, 1)[-1] if line.strip() else ""
            if op == "gs":
                state[op] = alpha[line[3:-3]]
            elif op in ("w", "RG", "rg", "d", "J", "j", "cm", "Tr"):
                if op == "RG" and " rg " in line:
                    state["rg"], line = line.split(" rg ")[0] + " rg", line.split(" rg ")[1]
                state[op] = line
            elif op and not line.startswith("% "):
                points.append(images[line] if op == "Do" else pdf_words(line, fonts))
            if op in ("S", "s", "f", "f*", "B", "b", "B*", "b*", "n", "ET", "Do", "Q", "h"):
                out[f"{n} {sorted(state.items())}\n" + "\n".join(pdf_ring(l) if op == "f" else l for l in points)] += 1
                points = []
            if op == "Q":
                state.pop("cm", None)
        notes = re.search(r"/Annots (\d+)", dic)
        for k in re.findall(r"(\d+) 0 R", objects[int(notes[1])][0]) if notes else []:
            note = objects[int(k)][0]
            out[f"{n} note {re.sub(r'(?<=/Dest .)(.*?)(?= /)', lambda m: target(m[0]), note)}"] += 1
    out["about " + re.sub(r"/CreationDate \(D:\d{4}(:\d\d){5}\)", "/CreationDate", objects[int(info)][0])] += 1
    catalog = objects[int(root)][0]
    out["catalog " + re.sub(r"\d+ 0 R", "", catalog)] += 1
    out["script " + objects[int(re.search(r"/Names (\d+)", catalog)[1])][0]] += 1

    def walk(n, above):
        prev = None
        while n:
            t = objects[n][0]
            link = {k: int(v) for k, v in re.findall(r"/(\w+) (\d+) 0 R", t)}
            count = re.search(r"/Count (\S+)", t)
            title = re.search(r"/Title (.*)", t)[1]
            if link.get("Prev") != prev:
                raise ValueError(f"{path}: bookmark {n} is chained wrongly")
            goal = target(objects[link["A"]][0])
            # A group of bookmarks opens whatever the bookmark before it does, so where it
            # leads depends on the drawing order alone.
            if count and "/FitR" in goal:
                goal = "the bookmark drawn last"
            out[f"bookmark {above + [title]} {count and count[1]} {goal}"] += 1
            titles.append((len(above), title))
            walk(link.get("First"), above + [title])
            prev, n = n, link.get("Next")
    titles = []
    top = objects[int(re.search(r"/Outlines (\d+)", catalog)[1])][0]
    out["outline " + re.search(r"/Count \d+", top)[0]] += 1
    walk(int(re.search(r"/First (\d+)", top)[1]), [])
    out["bookmarks in order " + hashlib.sha1(repr(titles).encode()).hexdigest()] += 1
    return out


def pictures(path, work):
    # The plot of an empty board fitted to it has no size and cannot be drawn.
    if path.suffix == ".svg" and 'width="0.0000mm" height="0.0000mm"' in path.read_text(errors="replace")[:900]:
        return
    pattern = work / f"{path.stem}-%d.png"
    subprocess.run(["mutool", "draw", "-q", "-r", str(DPI), "-o", str(pattern), str(path)], capture_output=True, check=True)
    n = 1
    while (work / f"{path.stem}-{n}.png").exists():
        page = work / f"{path.stem}-{n}.png"
        yield np.asarray(Image.open(page).convert("RGB")).astype(np.int16)
        page.unlink()
        n += 1


def pair_rings(x, y):
    """Rewrites rings of y that are rings of x but for points within one printed digit of a
    straight side, which rounding alone puts there or leaves out."""
    def loose(shape):
        m = RING.fullmatch(shape)
        if not m:
            return None
        p = [tuple(int(v.replace(".", "")) for v in q.split(",")) for q in m[2].split()]
        return m[1], p

    def beside(q, ring):
        for i, (cx, cy) in enumerate(ring):
            ax, ay = ring[i - 1]
            dx, dy = cx - ax, cy - ay
            long2 = dx * dx + dy * dy
            t = (q[0] - ax) * dx + (q[1] - ay) * dy
            if long2 and 0 <= t <= long2 and abs((q[0] - ax) * dy - (q[1] - ay) * dx) <= long2 ** .5:
                return True
        return False

    def keep(p, q):
        """p without the points it does not share with q, or nothing when one of them matters."""
        both = set(p) & set(q)
        if len(both) < 3 or any(a not in both and not beside(a, q) for a in p):
            return None
        return from_first_points([a for a in p if a in both])

    def from_first_points(p):
        low = min(p)
        return min(p[i:] + p[:i] for i, a in enumerate(p) if a == low)

    for a in list((x - y).elements()):
        u = loose(a)
        for b in (list((y - x).elements()) if u else []):
            v = loose(b)
            if v and v[0] == u[0] and abs(len(v[1]) - len(u[1])) <= 4 + len(u[1]) // 20:
                k = keep(u[1], v[1])
                if k and k == keep(v[1], u[1]):
                    y[b] -= 1
                    y[a] += 1
                    break
    return +y


def compare(name, ref, got, work):
    """(matching, wanted, extra, differing pixels, notes); a note in brackets is no failure"""
    if not got.exists():
        return 0, 1, 0, 0, [f"{name}: not written"]
    (work / "a").mkdir(parents=True); (work / "b").mkdir()
    pixels, notes, small = 0, [], []
    # One page at a time: they are large.
    for k, (p, q) in enumerate(itertools.zip_longest(pictures(ref, work / "a"), pictures(got, work / "b")), 1):
        if p is None or q is None:
            notes.append(f"{name}: page {k} is {'extra' if p is None else 'missing'}")
            continue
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
        y = pair_rings(x, y)
    else:
        x, y = pdf_shapes(ref), without_drive_colons(pdf_shapes(got))
    for title, only in (("missing", x - y), ("extra", y - x)):
        for item, n in list(only.items())[:LIMIT]:
            notes.append(f"{name}: {title} x{n}: {item[:20000 if LIMIT > 2 else 400]}")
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
    # Drawn otherwise than KiCad on purpose, and said so: no match, whatever the shapes say. A font
    # taken in place of a missing one is KiCad's own choice, which the shapes below have to bear out.
    notes += [f"not drawn natively: {n[9:]}" for n in b.stderr.splitlines()
              if n.startswith("warning: ") and not n.endswith(", as KiCad does")]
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
    # Not in /tmp, which may be kept in memory.
    disk = os.environ.get("BP_TMP") or Path.home() / ".cache/bp-tmp"
    os.makedirs(disk, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=disk) as tmp, cf.ThreadPoolExecutor(4) as pool:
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
