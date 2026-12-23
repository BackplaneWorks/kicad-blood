"""Draw a scene from the C ABI as SVG, to compare by eye with KiCad's own export.
Usage: draw.py LIB FILE OUT.svg [LAYER_NAME...]"""
import ctypes as C, math, sys
from xml.sax.saxutils import escape

class Info(C.Structure):
    _fields_ = [("kind", C.c_uint32), ("dirty", C.c_uint32), ("version", C.c_int64)] + [(n, C.c_uint64) for n in
        ("revision", "items", "prims", "points", "strings", "layers", "undo", "redo", "pending")] + [(n, C.c_int64) for n in ("x0", "y0", "x1", "y1")]
class Prim(C.Structure):
    _fields_ = [("kind", C.c_uint32), ("layer", C.c_int32), ("item", C.c_uint32), ("flags", C.c_uint32)] + [(n, C.c_int64) for n in
        ("x0", "y0", "x1", "y1", "x2", "y2", "width")] + [("first", C.c_uint32), ("count", C.c_uint32)]
class Pt(C.Structure): _fields_ = [("x", C.c_int64), ("y", C.c_int64)]
class Layer(C.Structure): _fields_ = [("id", C.c_int32), ("kind", C.c_uint32), ("off", C.c_uint32), ("len", C.c_uint32)]

lib = C.CDLL(sys.argv[1])
doc, n = C.c_uint64(), C.c_uint64()
name = sys.argv[2].encode()
assert lib.kb_doc_open(name, C.c_size_t(len(name)), C.byref(doc)) == 1
i = Info()
assert lib.kb_doc_info(doc, C.byref(i)) == 1

def get(fn, ty, count):
    a = (ty * max(count, 1))()
    assert fn(doc, a, C.c_size_t(count), C.byref(n)) == 1
    return a[:count] if ty is not C.c_uint8 else bytes(a)[:count]

prims, pts = get(lib.kb_scene_prims, Prim, i.prims), get(lib.kb_scene_points, Pt, i.points)
s, layers = get(lib.kb_scene_strings, C.c_uint8, i.strings), get(lib.kb_scene_layers, Layer, i.layers)
names = {l.id: s[l.off:l.off + l.len].decode() for l in layers}
want = set(sys.argv[4:])
colors = ["#c83434", "#7fc87f", "#ce7d2c", "#4d7fc4", "#b0b000", "#8040a0", "#208080", "#606060", "#a04040", "#208040"]
m = 1e6
x0, y0, x1, y1 = i.x0 / m - 2, i.y0 / m - 2, i.x1 / m + 2, i.y1 / m + 2
out = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{x0} {y0} {x1-x0} {y1-y0}" width="{(x1-x0)*8}" height="{(y1-y0)*8}"><rect x="{x0}" y="{y0}" width="100%" height="100%" fill="white"/>']
for p in prims:
    if want and names.get(p.layer) not in want: continue
    col = "#ffffff" if p.flags & 2 else colors[p.layer % len(colors)]
    fill = ("#ffffe0" if p.flags & 2048 else col) if p.flags & 1 else "none"
    w = p.width / m
    st = f'fill="{fill}" stroke="{col}" stroke-width="{w}" stroke-linecap="round" stroke-linejoin="round"'
    a, b, c, d, e, f = (v / m for v in (p.x0, p.y0, p.x1, p.y1, p.x2, p.y2))
    if p.kind == 1: out.append(f'<path d="M{a} {b}L{c} {d}" {st}/>')
    elif p.kind == 2:
        det = 2 * ((c - a) * (f - b) - (d - b) * (e - a))
        if abs(det) < 1e-9: out.append(f'<path d="M{a} {b}L{e} {f}" {st}/>'); continue
        u, v = c - a, d - b; g, h = e - a, f - b
        r = math.hypot((h * (u*u + v*v) - v * (g*g + h*h)) / det, (u * (g*g + h*h) - g * (u*u + v*v)) / det)
        # Large when the chord separates the midpoint from the short side.
        mid = math.hypot(c - (a + e) / 2, d - (b + f) / 2)
        out.append(f'<path d="M{a} {b}A{r} {r} 0 {int(mid > r)} {int(det > 0)} {e} {f}" {st}/>')
    elif p.kind == 3: out.append(f'<circle cx="{a}" cy="{b}" r="{c}" {st}/>')
    elif p.kind in (4, 7):
        q = " ".join(f"{t.x/m},{t.y/m}" for t in pts[p.first:p.first + p.count])
        out.append(f'<{"polygon" if p.kind == 4 else "polyline"} points="{q}" {st}/>')
    elif p.kind == 6:
        q = [f"{t.x/m} {t.y/m}" for t in pts[p.first:p.first + p.count]]
        out.append(f'<path d="M{q[0]}C{" ".join(q[1:])}" {st}/>')
    elif p.kind == 5:
        t = escape(s[p.first:p.first + p.count].decode())
        anchor = "start" if p.flags & 8 else "end" if p.flags & 16 else "middle"
        dy = d if p.flags & 32 else 0 if p.flags & 64 else d / 2
        flip = " scale(-1 1)" if p.flags & 4 else ""
        out.append(f'<text transform="translate({a} {b}) rotate({-e}){flip}" y="{dy}" font-size="{d*1.35}" font-family="monospace" text-anchor="{anchor}" textLength="{c*0.9*max(len(l) for l in t.split(chr(10)))}" lengthAdjust="spacingAndGlyphs" fill="{col}">{t}</text>')
open(sys.argv[3], "w").write("\n".join(out) + "</svg>")
print(len(out), "shapes")
