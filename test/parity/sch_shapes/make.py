#!/usr/bin/env python3
"""Draws the test sheets of this directory with KiCad's own headless server.

  make.py KICAD_CLI [NAME ...]     the sheets have to be there, and to be empty
"""
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[2] / "pkg/kicad_ipc/test"))
from kipc import Client, encode, ld, one, varint

C = "kiapi.common.commands."
SHAPE = "kiapi.schematic.types.SchematicGraphicShape"
SYMBOL = "kiapi.schematic.types.SchematicSymbolInstance"


def spot(name, x, y):
    return "%s { x_nm: %d y_nm: %d }" % (name, x * 1e6, y * 1e6)


def size(name, mm):
    return "%s { value_nm: %d }" % (name, mm * 1e6)


def color(rgba):
    return "color { r: %s g: %s b: %s a: %s }" % rgba


def shape(geometry, width=0.0, style="SOLID", ink=None, fill="UNFILLED", paint=None, more=""):
    stroke = "stroke { %s style: SLS_%s %s }" % (size("width", width), style, color(ink) if ink else "")
    inner = "fill { fill_type: GFT_%s %s }" % (fill, color(paint) if paint else "")
    return "shape { attributes { %s %s } %s %s }" % (stroke, inner, geometry, more)


def rect(x, y, w, h, r=0):
    return "rectangle { %s %s %s }" % (spot("top_left", x, y), spot("bottom_right", x + w, y + h), size("corner_radius", r))


def circle(x, y, r):
    return "circle { %s %s }" % (spot("center", x, y), spot("radius_point", x + r, y))


def segment(a, b):
    return poly([a, b], False)    # KiCad saves no segment of a schematic


def arc(a, m, b):
    return "arc { %s %s %s }" % (spot("start", *a), spot("mid", *m), spot("end", *b))


def bezier(a, c, d, b):
    return "bezier { %s %s %s %s }" % (spot("start", *a), spot("control1", *c), spot("control2", *d), spot("end", *b))


def poly(points, closed):
    nodes = " ".join("nodes { %s }" % spot("point", *p) for p in points)
    return "polygon { polygons { outline { %s closed: %s } } }" % (nodes, "true" if closed else "false")


def ellipse(x, y, a, b, turn, span=None):
    ends = " start_angle { value_degrees: %s } end_angle { value_degrees: %s }" % span if span else ""
    return "%s { %s %s %s rotation { value_degrees: %s }%s }" % (
        "ellipse_arc" if span else "ellipse", spot("center", x, y), size("major_radius", a), size("minor_radius", b), turn, ends)


def ends(start=None, end=None, length=None, width=None, pen=None):
    def one(name, style):
        if not style:
            return ""
        return "%s { style: LES_%s %s %s %s }" % (name, style, size("length", length) if length else "", size("width", width) if width else "",
                                                  "stroke { %s style: SLS_SOLID }" % size("width", pen) if pen else "")
    return one("start_ending", start) + " " + one("end_ending", end)


RED, GREEN, BLUE = (1, 0, 0, 1), (0, 1, 0, 0.5), (0, 0, 1, 1)

def symbol(ref, x, y, way, mirror, items, dnp=False):
    """A symbol with a body of its own, placed one way round."""
    kids = " ".join("items { item { [type.googleapis.com/%s] { %s } } }" % (SHAPE, i) for i in items)
    label = lambda name, said: '%s_field { name: "%s" text { %s attributes { %s } text: "%s" } visible: true }' % (
        name.lower(), name, spot("position", x, y), "size { x_nm: 1270000 y_nm: 1270000 }", said)
    return SYMBOL, """%s transform { orientation: SSO_%d %s } unit { unit: 1 } %s %s attributes { do_not_populate: %s }
        definition { id { library_nickname: "shapes" entry_name: "Shapes" } %s unit_count: 1 }""" % (
        spot("position", x, y), way, mirror, label("Reference", ref), label("Value", "Shapes"), "true" if dnp else "false", kids)


BODY = [
    shape(rect(-12.7, -10.16, 10.16, 7.62, 1.905), 0.254, fill="FILLED_WITH_BACKGROUND_BODY_COLOR"),
    shape(rect(0, -10.16, 7.62, 5.08, 1.27), 0, fill="HATCH"),
    shape(ellipse(-6.35, 3.81, 5.08, 2.54, 20), 0, fill="CROSS_HATCH", paint=RED),
    shape(ellipse(5.08, 3.81, 5.08, 2.54, 35, (10, 200)), 0.254, more=ends("ARROW", "ARROW_OPEN", 1.27)),
    shape(poly([(-12.7, 8.89), (-5.08, 8.89), (-2.54, 11.43)], False), 0.254, more=ends("ARROW", "CIRCLE")),
    shape(arc((0, 11.43), (3.81, 7.62), (7.62, 11.43)), 0, more=ends("SQUARE", "ARROW", 1.27)),
    shape(arc((10.16, 5.08), (12.7, 0), (10.16, -5.08)), 0.254, more=ends(None, "ARROW_OPEN", 1.27)),
    shape(bezier((-12.7, 13.97), (-5.08, 11.43), (0, 17.78), (7.62, 13.97)), 0.254, more=ends("ARROW", "ARROW_OPEN", 1.27)),
]

SHEETS = {
    "bodies": [symbol("U%d" % (i + 1), 45.72 + 50.8 * (i % 4), 45.72 + 50.8 * (i // 4), way, mirror, BODY, i == 8)
               for i, (way, mirror) in enumerate([(w, m) for m in ("", "mirror_x: true") for w in (0, 90, 180, 270)] + [(90, "mirror_y: true")])],
    "rare": [
        shape(ellipse(45.72, 45.72, 15.24, 7.62, 25, (30, 280)), 0.254, more=ends("ARROW", "SQUARE", 2.54)),
        shape(ellipse(88.9, 45.72, 7.62, 15.24, 10, (300, 80)), 0, more=ends("ARROW_OPEN", "CIRCLE")),
        shape(ellipse(127, 45.72, 7.62, 12.7, 0, (0, 200)), 0.254, fill="CROSS_HATCH", paint=BLUE),
        shape(ellipse(160.02, 45.72, 10.16, 5.08, 0), 0.254, fill="FILLED"),
        shape(segment((30.48, 71.12), (55.88, 71.12)), 0.254, more=ends("ARROW", "CIRCLE", 3.81, 1.27, 0.254)),
        shape(segment((30.48, 78.74), (55.88, 83.82)), 0.254, "DASH", RED, more=ends("ARROW_OPEN", "SQUARE", None, 2.54, 0.508)),
        shape(poly([(66.04, 71.12), (67.31, 72.39), (81.28, 72.39), (81.28, 73.66)], False), 0.254, more=ends("ARROW", "ARROW", 2.54)),
        shape(poly([(66.04, 81.28), (78.74, 81.28), (78.74, 91.44)], False), 0.254, fill="FILLED_WITH_COLOR", paint=GREEN, more=ends("ARROW", "ARROW_OPEN", 2.54)),
        shape(poly([(91.44, 71.12), (104.14, 71.12), (104.14, 83.82)], False), 0.254, fill="REVERSE_HATCH", more=ends("ARROW", None, 2.54)),
        shape(arc((116.84, 83.82), (129.54, 71.12), (142.24, 83.82)), 0.254, fill="FILLED_WITH_COLOR", paint=GREEN, more=ends("ARROW", "CIRCLE")),
        shape(arc((142.24, 91.44), (129.54, 104.14), (116.84, 91.44)), 0.254, "DASH", more=ends("CIRCLE", "ARROW", 2.54)),
        shape(arc((154.94, 71.12), (155.448, 70.612), (155.956, 71.12)), 0.254, more=ends("ARROW", "ARROW", 2.54)),
        shape(bezier((30.48, 101.6), (43.18, 91.44), (55.88, 114.3), (68.58, 101.6)), 0.254, fill="FILLED_WITH_COLOR", paint=GREEN),
        shape(bezier((30.48, 121.92), (43.18, 111.76), (55.88, 134.62), (68.58, 121.92)), 0.508, fill="HATCH", more=ends("ARROW_OPEN", "ARROW_OPEN", 5.08)),
        shape(bezier((81.28, 121.92), (81.28, 121.92), (106.68, 104.14), (106.68, 121.92)), 0, "DOT", more=ends("ARROW", "SQUARE", 2.54)),
        shape(bezier((114.3, 121.92), (114.808, 121.92), (114.808, 122.428), (115.316, 122.428)), 0.254, more=ends("ARROW", "ARROW", 5.08)),
        shape(circle(160.02, 91.44, 7.62), 0.254, "DASH", fill="CROSS_HATCH"),
        shape(rect(149.86, 109.22, 25.4, 10.16, 5.08), 0.254, fill="FILLED"),
        shape(rect(182.88, 109.22, 10.16, 10.16, 5.08), 0.254, fill="HATCH"),
        shape(rect(200.66, 101.6, 7.62, 25.4, 3.81), 0, fill="REVERSE_HATCH", paint=RED),
    ],

    "rects": [
        shape(rect(30.48, 30.48, 25.4, 12.7, 2.54), 0.254),
        shape(rect(60.96, 30.48, 25.4, 12.7, 6.35), 0, "DASH", RED, "FILLED_WITH_COLOR", GREEN),
        shape(rect(91.44, 30.48, 25.4, 12.7, 1.27), 0.1524, "DOT", None, "FILLED"),
        shape(rect(30.48, 50.8, 25.4, 12.7), 0.254, fill="HATCH"),
        shape(circle(73.66, 57.15, 6.35), 0, fill="REVERSE_HATCH", paint=BLUE),
        shape(rect(93.98, 50.8, 25.4, 12.7, 3.81), 0.508, fill="CROSS_HATCH"),
        shape(poly([(30.48, 71.12), (55.88, 73.66), (43.18, 88.9)], True), 0.254, fill="CROSS_HATCH", paint=RED),
        shape(arc((60.96, 83.82), (73.66, 71.12), (86.36, 83.82)), 0.254, fill="HATCH"),
        shape(rect(127, 30.48, 101.6, 76.2), 0.0508, fill="REVERSE_HATCH"),
    ],
    "ellipses": [
        shape(ellipse(45.72, 45.72, 15.24, 7.62, 0), 0.254),
        shape(ellipse(88.9, 45.72, 15.24, 7.62, 30), 0, "DASH", RED, "FILLED_WITH_COLOR", GREEN),
        shape(ellipse(132.08, 45.72, 12.7, 5.08, 115), 0.1524, fill="HATCH"),
        shape(ellipse(45.72, 86.36, 15.24, 7.62, 0, (20, 250)), 0.254),
        shape(ellipse(88.9, 86.36, 15.24, 10.16, 45, (-60, 90)), 0.508, "DOT", BLUE),
    ],
    "endings": [
        shape(segment((30.48, 30.48), (60.96, 30.48)), 0.254, more=ends("ARROW", "ARROW_OPEN")),
        shape(segment((30.48, 40.64), (60.96, 50.8)), 0.508, "DASH", RED, more=ends("CIRCLE", "SQUARE")),
        shape(segment((30.48, 60.96), (30.48, 81.28)), 0, more=ends(None, "ARROW", 5.08, 2.54)),
        shape(poly([(71.12, 30.48), (83.82, 43.18), (101.6, 43.18)], False), 0.254, more=ends("ARROW", "ARROW")),
        shape(arc((71.12, 71.12), (83.82, 58.42), (96.52, 71.12)), 0.254, more=ends("ARROW_OPEN", "ARROW")),
        shape(bezier((111.76, 30.48), (127, 30.48), (111.76, 60.96), (137.16, 60.96)), 0.254, more=ends("CIRCLE", "ARROW")),
        shape(segment((111.76, 71.12), (112.268, 71.12)), 0.254, more=ends("ARROW", "ARROW")),
    ],
}


def draw(cli, name):
    path = HERE / name / (name + ".kicad_sch")
    if "(uuid" in path.read_text().split("(lib_symbols", 1)[-1]:
        raise SystemExit("%s: there is something on this sheet already" % name)
    with tempfile.TemporaryDirectory(dir=os.environ.get("BP_TMP")) as tmp:
        sock = os.path.join(tmp, "s")
        proc = subprocess.Popen([cli, "api-server", "--socket", sock, "--parent-pid", str(os.getpid())],
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            c = Client(sock, "agent:shapes")

            def ask(command, payload):
                for _ in range(400):
                    r = c.send(C + command, payload)
                    if r[0] != "AS_NOT_READY":
                        break
                    time.sleep(0.05)
                if r[0] != "AS_OK":
                    raise SystemExit("%s %s: %s" % (name, command, r[:2]))
                return r[3]
            doc = one(ask("OpenDocument", varint(8) + varint(1) + ld(2, str(path))), 1)
            head = ld(1, ld(1, doc))
            items = b"".join(ld(2, ld(1, "type.googleapis.com/" + kind) + ld(2, encode(kind, t)))
                             for kind, t in (i if isinstance(i, tuple) else (SHAPE, i) for i in SHEETS[name]))
            made = ask("CreateItems", head + items)
            ask("SaveDocument", ld(1, doc))
            print(name, len(SHEETS[name]), "shapes,", len(made), "bytes of answer")
        finally:
            proc.terminate()
            proc.wait(timeout=10)


if __name__ == "__main__":
    for n in sys.argv[2:] or SHEETS:
        draw(sys.argv[1], n)
