#!/usr/bin/env python3
"""Draws the test sheets of this directory with KiCad's own headless server.

  make.py KICAD_CLI [NAME ...]     the sheets have to be there, and to be empty
"""
import os
import struct
import subprocess
import sys
import tempfile
import time
import zlib
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[2] / "pkg/kicad_ipc/test"))
from kipc import Client, encode, ld, one, varint

C = "kiapi.common.commands."
SHAPE = "kiapi.schematic.types.SchematicGraphicShape"
SYMBOL = "kiapi.schematic.types.SchematicSymbolInstance"
TEXT = "kiapi.schematic.types.SchematicText"
BOX = "kiapi.schematic.types.SchematicTextBox"
TABLE = "kiapi.schematic.types.SchematicTable"
FLAG = "kiapi.schematic.types.DirectiveLabel"
IMAGE = "kiapi.schematic.types.SchematicImage"
PIN = "kiapi.schematic.types.SchematicPin"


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


def letters(h="LEFT", v="TOP", angle=0, gap=None, tall=1.27, more=""):
    return "attributes { horizontal_alignment: HA_%s vertical_alignment: VA_%s angle { value_degrees: %s } %s size { x_nm: %d y_nm: %d } visible: true multiline: true %s }" % (
        h, v, angle, "line_spacing: %s" % gap if gap else "", tall * 1e6, tall * 1e6, more)


def text(said, x, y, link="", **how):
    return TEXT, 'text { %s %s text: "%s" hyperlink: "%s" }' % (spot("position", x, y), letters(**how), said, link)


def box(said, x, y, wide, tall, pen=0.254, margins=None, fill="UNFILLED", paint=None, **how):
    edge = " ".join(size("margin_" + n, m) for n, m in zip(("left", "top", "right", "bottom"), margins or [1.1] * 4))
    return BOX, """textbox { %s %s %s text: "%s" border_enabled: true } %s
        graphic_attributes { stroke { %s style: SLS_SOLID } fill { fill_type: GFT_%s %s } }""" % (
        spot("top_left", x, y), spot("bottom_right", x + wide, y + tall), letters(**how), said, edge, size("width", pen), fill, color(paint) if paint else "")


def table(x, y, across, down, angle, said=None, wide=15):
    """Cells of 15 by 6 mm, or WIDE ones, turned as a whole. SAID has their texts, row by row."""
    cells = []
    for j in range(down):
        for i in range(across):
            at = {0: (x + wide * i, y + 6 * j, wide, 6), 90: (x + 6 * j, y + 15 * (across - 1 - i), 6, 15),
                  180: (x + 15 * (across - 1 - i), y + 6 * (down - 1 - j), 15, 6), 270: (x + 6 * (down - 1 - j), y + 15 * i, 6, 15)}[angle]
            cells.append("cells { text_box { %s } column_span: 1 row_span: 1 }" % box(said[j * across + i] if said else "R%dC%d" % (j, i), *at, angle=angle)[1])
    line = lambda name, pen, style: "%s { %s style: SLS_%s }" % (name, size("width", pen), style)
    long, short = "column_widths { value_nm: %d }" % (wide * 1e6), "row_heights { value_nm: 6000000 }"
    return TABLE, """column_count: %d %s %s %s external_border: TSM_ENABLED header_separator: TSM_ENABLED row_separators: TSM_ENABLED
        column_separators: TSM_ENABLED %s %s""" % (across, " ".join([long] * across), " ".join([short] * down), " ".join(cells),
                                                  line("border_stroke", 0.3, "SOLID"), line("separators_stroke", 0.15, "DASH"))


def pin(number, name, x, y, way, show="ALL", icon=False, long=5.08, tall=1.27):
    return PIN, """name: "%s" number: "%s" %s %s orientation: SPO_%s electrical_type: EPT_PASSIVE shape: SPS_LINE visible: true
        name_text_size { value_nm: 1270000 } number_text_size { value_nm: %d } number_display: SPND_%s stack_icon_on_name: %s""" % (
        name, number, spot("position", x, y), size("length", long), way, tall * 1e6, show, "true" if icon else "false")



def picture(kind, w, h, dots=11811):
    """A PNG file of its own: red to the right, green downwards, with a blue corner. KIND is "rgb", "rgba" or "list"."""
    chunk = lambda name, data: struct.pack(">I", len(data)) + name + data + struct.pack(">I", zlib.crc32(name + data))
    rows = b""
    for j in range(h):
        rows += b"\0"
        for i in range(w):
            corner = i < w // 3 and j < h // 3
            if kind == "list":
                rows += bytes([0 if corner else 1 + (i + j) % 3])
            else:
                rows += bytes([255 * i // w, 255 * j // h, 255 if corner else 40]) + (bytes([255 - 200 * i // w]) if kind == "rgba" else b"")
    lists = chunk(b"PLTE", bytes([0, 0, 255, 255, 200, 0, 0, 128, 0, 200, 0, 0])) if kind == "list" else b""
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, {"rgb": 2, "rgba": 6, "list": 3}[kind], 0, 0, 0)) + lists
            + chunk(b"pHYs", struct.pack(">IIB", dots, dots, 1)) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


def photo(w, h, unit, dots, *how):
    """The first kind of picture with some grain, as a JPEG file made with cjpeg's options HOW."""
    seed, rows = 1, b""
    for j in range(h):
        for i in range(w):
            seed = (seed * 1103515245 + 12345) & 0x7fffffff
            grain = seed >> 24
            corner = i < w // 3 and j < h // 3
            rows += bytes([255 * i // w, max(0, 255 * j // h - grain // 4), 255 if corner else 40 + grain // 2])
    d = subprocess.run(["cjpeg", *how], input=b"P6 %d %d 255\n" % (w, h) + rows, stdout=subprocess.PIPE, check=True).stdout
    return d if unit is None or d[6:10] != b"JFIF" else d[:13] + struct.pack(">BHH", unit, dots, dots) + d[18:]


def image(x, y, data, angle=0, dense=None, scale=2.0):
    return IMAGE, '%s image_scale { value: %s } image_data: "%s" orientation { value_degrees: %s } %s' % (
        spot("position", x, y), scale, "".join("\\%03o" % b for b in data), angle, "opacity: %s" % dense if dense is not None else "")



def flag(said, x, y, way, form, long=2.54, tall=1.27):
    return FLAG, '%s text { %s text: "%s" } spin_style: SLSS_%s shape: SLSH_%s %s' % (
        spot("position", x, y), letters("RIGHT" if way in ("LEFT", "BOTTOM") else "LEFT", "BOTTOM", 90 if way in ("UP", "BOTTOM") else 0, None, tall), said, way, form,
        size("pin_length", long))


RED, GREEN, BLUE = (1, 0, 0, 1), (0, 1, 0, 0.5), (0, 0, 1, 1)

def told(name, said, x, y):
    """A field that shows."""
    return '{ name: "%s" text { %s %s text: "%s" } visible: true }' % (name, spot("position", x, y), letters("LEFT", "BOTTOM"), said)


def label(kind, said, x, y, fields, shape="", more="", way="RIGHT"):
    """A label of KIND Local, Global, Hierarchical or Directive, with its FIELDS below it."""
    return "kiapi.schematic.types.%sLabel" % kind, '%s text { %s text: "%s" } spin_style: SLSS_%s %s %s %s' % (
        spot("position", x, y), letters("LEFT", "BOTTOM"), said, way, "shape: SLSH_" + shape if shape else "",
        " ".join("fields " + told("F%d" % i, f, x, y + 2.54 * (i + 1)) for i, f in enumerate(fields)), more)


def wire(*pts):
    return [("kiapi.schematic.types.SchematicLine", "%s %s type: SLT_WIRE" % (spot("start", *a), spot("end", *b))) for a, b in zip(pts, pts[1:])]


def symbol(ref, x, y, way, mirror, items, dnp=False, more="", keywords=""):
    """A symbol with a body of its own, placed one way round."""
    kids = " ".join("items { item { [type.googleapis.com/%s] { %s } } }" % (i if isinstance(i, tuple) else (SHAPE, i)) for i in items)
    label = lambda name, said: '%s_field { name: "%s" text { %s attributes { %s } text: "%s" } visible: true }' % (
        name.lower(), name, spot("position", x, y), "size { x_nm: 1270000 y_nm: 1270000 }", said)
    return SYMBOL, """%s transform { orientation: SSO_%d %s } unit { unit: 1 } %s %s attributes { do_not_populate: %s }
        definition { id { library_nickname: "shapes" entry_name: "Shapes" } %s unit_count: 1 keywords: "%s" } %s""" % (
        spot("position", x, y), way, mirror, label("Reference", ref), label("Value", "Shapes"), "true" if dnp else "false", kids, keywords, more)


def variant(name, fields, **flags):
    """What the variant NAME changes about a symbol: its FIELDS, and any FLAGS."""
    return 'variants { variants { name: "%s" attributes { %s } %s } }' % (
        name, " ".join("%s: true" % f for f in flags), " ".join('fields { key: "%s" value: "%s" }' % f for f in fields.items()))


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

WAYS = [(w, m) for m in ("", "mirror_x: true") for w in (0, 90, 180, 270)] + [(90, "mirror_y: true")]
TWO = "First of two\\nand the last"

TEXTED = [
    box(TWO, -17.78, -15.24, 20.32, 7.62, gap=1.5, fill="FILLED_WITH_COLOR", paint=GREEN),
    box("Words that have to be broken to fit in", 5.08, -15.24, 12.7, 12.7, h="RIGHT", v="BOTTOM", more='italic: true'),
    box("Up the side of a symbol", -17.78, -5.08, 7.62, 20.32, angle=90, h="CENTER", v="CENTER", gap=0.8),
    box("Down", -7.62, -2.54, 5.08, 12.7, angle=270, pen=0),
    box("Round", 0, 0, 15.24, 5.08, angle=180, margins=[0.5, 1, 1.5, 2]),
    text(TWO, 0, 7.62, gap=1.4),
    text(TWO, 12.7, 17.78, gap=0.75, angle=90, h="RIGHT", v="BOTTOM"),
]

STACKED = [
    pin("[1,2,3]", "A", -12.7, -10.16, "RIGHT"),
    pin("[4,5,6,7]", "B", -12.7, 0, "RIGHT", "FIRST"),
    pin("[8-11,3]", "C", -12.7, 5.08, "RIGHT", "FIRST_AND_ICON"),
    pin("[12-15,A9]", "D", 12.7, -10.16, "LEFT", "FIRST_AND_COUNT"),
    pin("[16,17]", "E", 12.7, 0, "LEFT", "ICON_ONLY"),
    pin("[1\\\\,8,19\\\\-20,A\\\\\\\\B]", "F", 12.7, 7.62, "LEFT"),
    pin("[21,22]", "G", -5.08, 15.24, "UP", "FIRST_AND_COUNT"),
    pin("[23,24]", "H", 0, 15.24, "UP", "FIRST_AND_ICON", True),
    pin("[25,26]", "J", 5.08, 15.24, "UP", "ICON_ONLY", False, 2.54),
    pin("[27-29]", "K", -5.08, -17.78, "DOWN", "FIRST_AND_COUNT", True),
    pin("[30,31]", "L", 0, -17.78, "DOWN", "FIRST_AND_ICON", False, 7.62, 0),
    pin("[32]", "M", 5.08, -17.78, "DOWN", "ICON_ONLY", True),
]

PICTURES = [picture("rgb", 60, 37), picture("rgba", 45, 60), picture("list", 40, 31)]

# Ways to write a JPEG file: colours at full and at less detail, in one go or finer and finer, with its size named or not.
PHOTOS = [
    (60, 37, 1, 96, "-sample", "1x1"), (61, 37, 1, 72, "-sample", "2x1"), (61, 39, 1, 150, "-sample", "2x2"), (60, 37, 2, 40, "-sample", "1x2"),
    (67, 41, 1, 96, "-sample", "4x1"), (64, 48, None, 0, "-sample", "2x2", "-quality", "20"), (50, 33, 1, 96, "-grayscale"), (47, 35, 0, 72, "-rgb"),
    (61, 39, 1, 96, "-progressive", "-sample", "2x2"), (70, 45, 2, 38, "-progressive", "-sample", "1x1", "-quality", "95"), (60, 37, 1, 1, "-restart", "1"),
    (53, 37, 1, 300, "-progressive", "-restart", "3B", "-sample", "2x1", "-optimize"), (3, 5, 1, 20, "-sample", "2x2"), (4, 1, 1, 20, "-sample", "2x1"),
    (90, 60, 1, 96, "-quality", "3", "-sample", "2x2"), (33, 50, 1, 96, "-quality", "100", "-sample", "2x2,1x2,2x1"),
]

OF_PARTS = ["DNP", "UNIT", "VARIANT", "EXCLUDE_FROM_BOM", "EXCLUDE_FROM_BOARD", "EXCLUDE_FROM_SIM", "SYMBOL_NAME", "SYMBOL_LIBRARY", "SYMBOL_DESCRIPTION",
            "SYMBOL_KEYWORDS", "SHORT_REFERENCE", "NET_NAME(1)", "SHORT_NET_NAME(1)", "NET_CLASS(1)", "PIN_NAME(2)", "NET_NAME(9)", "UNIT(1)", "REFERENCE(1)"]
WITH_VARIANT = ["VALUE", "DNP", "EXCLUDE_FROM_BOM", "EXCLUDE_FROM_BOARD", "EXCLUDE_FROM_SIM", "VARIANT", "VARIANT_DESC"]
OF_NETS = ["NET_NAME", "SHORT_NET_NAME", "NET_CLASS", "CONNECTION_TYPE", "DNP", "EXCLUDE_FROM_BOM", "OP", "SHEETNAME"]
TWO_PINS = [shape(rect(-5.08, -5.08, 10.16, 10.16), 0.254), pin("1", "A", -10.16, 0, "RIGHT"), pin("2", "B", 10.16, 0, "LEFT")]


def asks(names, of=""):
    return ["%s: ${%s%s}" % (n.replace("(", " ").replace(")", ""), of, n) for n in names]


CELLS = [
    "${ADDR}", "${ROW}/${COL}", "@{${ROW}*10+${COL}}", "${TITLE}",
    '${CELL(\\"A0\\")}', "${CELL(0, 1)}", "${CELL( 0 , 2 )} mm", '${CELL(\\"b1\\")}',
    '${CELL(\\"Z9\\")}', "${CELL(9, 9)}", "${CELL(1)}", "${CELL(a, b)}",
    '${CELL(\\"9\\")}', '${CELL(\\"C3\\")}', '${CELL(\\"D3\\")}', "${CELL(${ROW}, 0)}",
    "${row}", "${NOTHING}", "${SHEETNAME} ${#}", '${CELL(\\"D0\\")} ${ADDR}',
    "\\\\${ROW}", "${CELL(5, 0)} ${COL}", "@{1+2}", "${CELL(-1, 0)}",
]
WORDS = "${REFERENCE} ${VALUE} ${SYMBOL_NAME} ${SYMBOL_LIBRARY} ${DESCRIPTION} ${SYMBOL_IS_POWER} ${NOTHING} @{1+2} ${DNP} ${FOOTPRINT_NAME}"


SHEETS = {
    # What parts, labels of every kind, flags and texts say of themselves and of each other.
    "names": [
        *[symbol(ref, x, 50.8, 0, "", TWO_PINS + [text("${REFERENCE} ${VALUE} ${DNP}", -5.08, -10.16)], dnp,
                 " ".join("user_fields " + told("F%d" % i, f, x - 5.08, 63.5 + 2.54 * i) for i, f in enumerate(asks(OF_PARTS))))
          for ref, x, dnp in (("X1", 50.8, False), ("X2", 111.76, True))],
        *wire((60.96, 50.8), (101.6, 50.8)), *wire((121.92, 50.8), (165.1, 50.8)), *wire((40.64, 50.8), (25.4, 50.8)),
        label("Local", "MIDDLE", 66.04, 50.8, asks(OF_NETS)),
        label("Global", "RIGHT", 165.1, 50.8, asks(OF_NETS), "OUTPUT"),
        label("Hierarchical", "LEFT", 25.4, 50.8, asks(OF_NETS), "INPUT"),
        label("Directive", "", 139.7, 50.8, asks(OF_NETS), "DOT", size("pin_length", 2.54)),
        *[text(said, 25.4, 127 + 3.81 * i) for i, said in enumerate(asks(OF_PARTS[:12]) + asks(OF_NETS[:4]))],
        *[text(said, 101.6, 127 + 3.81 * i) for i, said in enumerate(asks(OF_PARTS, "X2:"))],
        box("\\n".join(asks(["VARIANT", "DNP", "NET_NAME", "SHEETNAME"]) + asks(OF_PARTS[:12], "X1:")), 177.8, 127, 76.2, 50.8),
    ],
    "cells": [
        table(25.4, 25.4, 4, 6, 0, CELLS, 50),
        *[label("Directive", said, 38.1 + 63.5 * i, 101.6, fields, "DOT", size("pin_length", 2.54))
          for i, (said, fields) in enumerate([("F ${NET_NAME}", ["one"]), ("G ${SHORT_NET_NAME} @{2*3}", []), ("H ${F0} ${SHEETNAME}", ["two"])])],
        *wire((25.4, 101.6), (190.5, 101.6)), label("Local", "NET", 30.48, 101.6, []),
        symbol("X1", 63.5, 139.7, 0, "", TWO_PINS, keywords=WORDS),
    ],
    "escapes": [
        *[f(said, i) for i, said in enumerate(["\\\\${TITLE}", "\\\\${TITLE} ${#}", "\\\\@{1+2} @{1+2}", "a\\\\b ${#}"]) for f in (
            lambda said, i: text(said, 25.4, 25.4 + 5.08 * i), lambda said, i: box(said, 76.2, 25.4 + 10.16 * i, 50.8, 7.62),
            lambda said, i: label("Hierarchical", "H%d " % i + said, 25.4, 76.2 + 15.24 * i, [said], "INPUT"),
            lambda said, i: label("Global", "G%d " % i + said, 101.6, 76.2 + 15.24 * i, [said], "INPUT"),
            lambda said, i: label("Directive", "F " + said, 177.8, 76.2 + 15.24 * i, ["x " + said], "DOT", size("pin_length", 2.54)))],
        symbol("X1", 203.2, 38.1, 0, "", TWO_PINS + [text("\\\\${DNP} ${REFERENCE}", -5.08, -10.16)],
               more="user_fields " + told("F0", "\\\\${VALUE} ${VALUE}", 200, 50.8)),
    ],
    # What version control says, in every kind of text.
    "words": [
        *[f(said, i) for i, said in enumerate(["${VCSSHORTHASH}", "of ${VCSHASH}", "\\\\${VCSHASH} ${VCSSHORTHASH}", "${VCSHASHES} ${VCSSHORTHASH}${VCSSHORTHASH}"]) for f in (
            lambda said, i: text(said, 25.4, 25.4 + 5.08 * i), lambda said, i: box(said, 101.6, 25.4 + 10.16 * i, 76.2, 7.62),
            lambda said, i: label("Global", "G%d " % i + said, 25.4, 76.2 + 15.24 * i, [said], "INPUT"))],
        symbol("X1", 203.2, 38.1, 0, "", TWO_PINS + [text("${VCSSHORTHASH} ${REFERENCE}", -5.08, -10.16)], more="user_fields " + told("F0", "${VCSSHORTHASH}", 200, 50.8)),
    ],
    "variants": [
        *[symbol(ref, x, 50.8, 0, "", TWO_PINS + [text("${REFERENCE} ${VALUE} ${DNP}${EXCLUDE_FROM_BOM}", -5.08, -10.16)], dnp,
                 " ".join("user_fields " + told("F%d" % i, f, x - 5.08, 63.5 + 2.54 * i) for i, f in enumerate(asks(WITH_VARIANT + ["F9"]) + ["plain"] * 2
                          + asks(["VALUE", "DNP"], "X1:"))) + " " + more)
          for ref, x, dnp, more in (("X1", 50.8, False, variant("B", {"Value": "Other", "F9": "changed"}, do_not_populate=1, exclude_from_bill_of_materials=1)),
                                    ("X2", 111.76, True, variant("B", {"F9": "too"}, exclude_from_board=1, exclude_from_simulation=1)), ("X3", 172.72, True, ""))],
        *[text(said, x, 116.84 + 3.81 * i) for x, of, how in ((25.4, "", ""), (76.2, "X1:", ""), (127, "X2:", ""), (177.8, "X1:", ":B"), (228.6, "X3:", ":none"))
          for i, said in enumerate(asks([n + how for n in WITH_VARIANT + ["F9", "REFERENCE"]], of))],
        *wire((60.96, 50.8), (101.6, 50.8)), label("Local", "NET ${X1:VALUE}", 66.04, 50.8, ["${X1:VALUE} ${X1:DNP}", "${VARIANT} ${DNP}"]),
        box("${X1:VALUE} ${VARIANT} ${VARIANT_DESC}", 25.4, 160.02, 50.8, 7.62),
    ],
    "spins": [label("Global", "WAY%d" % i, 50.8 + 50.8 * i, 50.8 + 63.5 * j, ["first", "${SHORT_NET_NAME}", "a longer third"], shape, way=way)
              for j, shape in enumerate(["OUTPUT", "BIDI"]) for i, way in enumerate(["LEFT", "UP", "RIGHT", "BOTTOM"])],
    "photos": lambda: [
        *[image(33.02 + 27.94 * (i % 8), 33.02 + 33.02 * (i // 8), photo(*how), 0, None, 1.0) for i, how in enumerate(PHOTOS)],
        *[image(33.02 + 33.02 * i, 109.22, photo(*PHOTOS[n]), angle, dense, 1.0) for i, (n, angle, dense) in enumerate([(2, 90, None), (3, 30, None), (8, 0, 0.5), (6, 270, 0.25)])],
    ],
    "flags": [flag(said, 30.48 + 25.4 * i, 30.48 + 25.4 * j, way, form, 2.54 + 1.27 * i)
              for j, (said, form) in enumerate([("", "DOT"), ("Flag", "CIRCLE"), ("A{slash}B ~{C}", "DIAMOND"), ("Two words", "RECTANGLE")])
              for i, way in enumerate(["LEFT", "UP", "RIGHT", "BOTTOM"])],
    "images": [
        *[image(33.02 + 27.94 * i, 33.02 + 33.02 * j, data, angle, dense)
          for j, data in enumerate(PICTURES)
          for i, (angle, dense) in enumerate([(0, 0.5), (90, None), (180, None), (270, 0.25), (30, None), (-45, 0.75), (201.5, None), (0, 0)])],
        image(45.72, 139.7, PICTURES[0], 60, None, 3.7),
        shape(rect(76.2, 127, 25.4, 25.4), 0.254, fill="FILLED_WITH_COLOR", paint=GREEN),
        image(88.9, 139.7, PICTURES[2], 0, None),
    ],
    "texts": [
        text(TWO, 25.4, 20.32, gap=1.5),
        text(TWO, 63.5, 27.94, gap=0.75, h="RIGHT", v="BOTTOM", link="https://example.com"),
        text(TWO, 76.2, 38.1, gap=2, angle=90, h="CENTER", v="CENTER"),
        text(TWO, 101.6, 25.4, gap=1.25, angle=180),
        text("One\\nTwo\\nThree", 111.76, 25.4, gap=1.1, tall=2.54, more='font_name: "Liberation Sans"'),
        *[box("Broken words\\nin a box", 25.4 + 25.4 * i, 48.26, 20.32, 17.78, angle=a, h=h, v=v, gap=1.3, margins=[0.5, 1, 1.5, 2])
          for i, (a, h, v) in enumerate([(0, "LEFT", "TOP"), (90, "LEFT", "TOP"), (180, "LEFT", "TOP"), (270, "LEFT", "TOP"),
                                         (180, "RIGHT", "BOTTOM"), (270, "RIGHT", "CENTER"), (30, "CENTER", "CENTER")])],
        box("Seen in a mirror", 205.74, 48.26, 20.32, 17.78, more="mirrored: true"),
        *[symbol("U%d" % (i + 1), 38.1 + 45.72 * (i % 5), 96.52 + 48.26 * (i // 5), way, mirror, TEXTED, i == 8) for i, (way, mirror) in enumerate(WAYS)],
        table(236.22, 15.24, 3, 2, 0), table(236.22, 33.02, 3, 2, 90), table(256.54, 33.02, 3, 2, 270), table(236.22, 83.82, 3, 2, 180),
    ],
    "pins": [symbol("U%d" % (i + 1), 38.1 + 45.72 * (i % 5), 45.72 + 50.8 * (i // 5), way, mirror, STACKED, i == 8) for i, (way, mirror) in enumerate(WAYS)],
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


# The variants of the sheets that have any.
VARIANTS = {"variants": [("B", "the second one")]}


def draw(cli, name):
    path = HERE / name / (name + ".kicad_sch")
    fill(cli, path, 1, [i if isinstance(i, tuple) else (SHAPE, i) for i in (SHEETS[name]() if callable(SHEETS[name]) else SHEETS[name])], VARIANTS.get(name, []))


def fill(cli, path, kind, items, variants=(), classes=None):
    """Puts ITEMS on an empty document: a schematic is of KIND 1, a board of 3."""
    name = path.stem
    if kind == 1 and "(uuid" in path.read_text().split("(lib_symbols", 1)[-1]:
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
            doc = one(ask("OpenDocument", varint(8) + varint(kind) + ld(2, str(path))), 1)
            head = ld(1, ld(1, doc))
            for v in variants:
                ask("AddVariant", ld(1, doc) + ld(2, v[0]) + ld(3, v[1]))
            if classes:
                names, nets = classes
                ask("SetNetClasses", b"".join(ld(1, encode("kiapi.common.project.NetClass", 'name: "%s" type: NCT_EXPLICIT board { clearance { value_nm: %d } }' % (n, 300000 + k)))
                                              for k, n in enumerate(names)) + varint(3 << 3) + varint(1))
                ask("SetNetClassAssignments", ld(1, ld(1, name) + ld(2, str(path.parent))) + varint(2 << 3) + varint(1) + b"".join(
                    ld(4, encode("kiapi.common.project.NetClassPatternAssignment", 'pattern: "%s" netclass: "%s"' % n)) for n in nets))
            made = ask("CreateItems", head + b"".join(ld(2, ld(1, "type.googleapis.com/" + k) + ld(2, encode(k, t))) for k, t in items))
            ask("SaveDocument", ld(1, doc))
            print(name, len(items), "shapes,", len(made), "bytes of answer")
        finally:
            proc.terminate()
            proc.wait(timeout=10)


if __name__ == "__main__":
    for n in sys.argv[2:] or SHEETS:
        draw(sys.argv[1], n)
