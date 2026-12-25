#!/usr/bin/env python3
"""Draws the test boards of this directory with KiCad's own headless server.

  make.py KICAD_CLI [NAME ...]     the boards have to be there, and to have an outline only
"""
import importlib.util
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("sheets", HERE.parent / "sch_shapes/make.py")
sheets = importlib.util.module_from_spec(spec)
spec.loader.exec_module(sheets)
from_sheets = "ellipse text shape rect circle arc bezier poly ends spot"
ellipse, text, shape, rect, circle, arc, bezier, poly, ends, spot = (getattr(sheets, n) for n in from_sheets.split())


def on(layer, what, mask=None):
    more = "solder_mask { solder_mask_margin { value_nm: %d } }" % (mask * 1e6) if mask is not None else ""
    return "kiapi.board.types.BoardGraphicShape", "%s layer: BL_%s %s" % (what, layer, more)


def written(layer, said, x, y):
    kind, what = text(said, x, y, h="LEFT")
    return "kiapi.board.types.BoardText", "%s layer: BL_%s" % (what, layer)


def part(name, value, x, y, nets, attributes, angle=0, items="", more=""):
    field = lambda what, said, dy: '%s_field { name: "%s" text { %s layer: BL_F_SilkS } visible: true }' % (
        what.lower(), what, text(said, x, y + dy)[1])
    pads = " ".join("""items { [type.googleapis.com/kiapi.board.types.Pad] { number: "%d" net { name: "%s" } type: PT_SMD %s symbol_pin { name: "%s" }
        pad_stack { type: PST_NORMAL layers: [BL_F_Cu, BL_F_Mask] copper_layers { layer: BL_F_Cu shape: PSS_RECTANGLE size { x_nm: 1000000 y_nm: 1000000 } } } } }""" % (
            i + 1, net, spot("position", x + 3 * i, y), pin) for i, (net, pin) in enumerate(nets))
    return "kiapi.board.types.FootprintInstance", """%s layer: BL_F_Cu orientation { value_degrees: %s } %s %s attributes { %s }
        definition { id { library_nickname: "Some" entry_name: "Part" } %s %s } %s""" % (
        spot("position", x, y), angle, field("Reference", name, -3), field("Value", value, 2), attributes, pads, items, more)


def variant(name, fields, *flags):
    """What the variant NAME changes about a part: its FIELDS, and FLAGS it sets."""
    return 'variants { name: "%s" %s %s }' % (
        name, " ".join("%s: true" % f for f in flags), " ".join('fields { key: "%s" value: "%s" }' % f for f in fields.items()))


def held(item):
    return "items { [type.googleapis.com/%s] { %s } }" % item


def line(a, b):
    return "segment { %s %s }" % (spot("start", *a), spot("end", *b))


# What the property manager knows of a part, and names it does not.
PROPERTIES = """Layer Orientation Scale_X Scale_Y Reference Value Library_Link Library_Description Keywords Height Component_Class Footprint_Type
    Not_in_Schematic Exclude_From_Position_Files Exclude_From_Bill_of_Materials Exclude_From_Simulation Do_not_Populate Exempt_From_Courtyard_Requirement
    Clearance_Override Solderpaste_Margin_Override Solderpaste_Margin_Ratio_Override Zone_Connection_Style Position_X Position_Y Locked Width layer Nothing""".split()
KINDS = ["ARROW", "ARROW_OPEN", "CIRCLE", "SQUARE"]
FORMS = [
    lambda x, y: line((x, y), (x + 14, y + 6)),
    lambda x, y: arc((x, y + 5), (x + 7, y), (x + 14, y + 6)),
    lambda x, y: arc((x + 14, y), (x + 7, y + 5), (x, y)),
    lambda x, y: bezier((x, y), (x + 9, y - 1), (x + 3, y + 8), (x + 14, y + 6)),
    lambda x, y: poly([(x, y), (x + 14, y + 1), (x + 10, y + 6), (x + 3, y + 5)], True),
]
BOARDS = {
    "endings": [
        *[on(layer, shape(form(26 + 20 * i, 26 + 10 * j), pen, style, more=ends(a, b, *big)))
          for j, (layer, pen, style, big) in enumerate([
              ("F_SilkS", 0.2, "SOLID", (2, 1.2)), ("F_Fab", 0.12, "SOLID", ()), ("F_SilkS", 0.3, "DASH", (2.5, 2, 0.4)), ("F_Cu", 0.25, "SOLID", (1.5, None, 0.2)),
              ("F_Cu", 0.4, "DOT", (None, 3)), ("Edge_Cuts", 0.1, "SOLID", (1, 1))])
          for i, (form, a, b) in enumerate(zip(FORMS + FORMS[:3], KINDS * 2, KINDS[1:] + [None] + KINDS[2:] + ["ARROW"]))],
        # Too short for its arrows, without a line of its own, and round shapes, which have no ends.
        on("F_SilkS", shape(line((26, 90), (27, 90)), 0.2, more=ends("ARROW", "ARROW", 2, 1))),
        on("F_Fab", shape(arc((36, 90), (36.6, 89.8), (37.2, 90)), 0.2, more=ends("ARROW", "SQUARE", 2, 1))),
        on("F_SilkS", shape(bezier((46, 90), (46.2, 90), (46.6, 90.2), (47, 90.2)), 0.2, more=ends("CIRCLE", "ARROW", 2, 1))),
        on("F_Fab", shape(line((56, 90), (66, 90)), 0, more=ends("ARROW", "CIRCLE"))),
        on("F_Cu", shape(rect(76, 88, 10, 6), 0.2, more=ends("ARROW", "ARROW"))),
        on("F_Cu", shape(poly([(96, 88), (106, 88), (101, 95)], True), 0.2, fill="FILLED", more=ends("ARROW", "ARROW_OPEN", 2, 1))),
        on("F_Cu", shape(line((116, 90), (126, 94)), 0.5, more=ends("ARROW", "CIRCLE", 3, 2)), 0.1),
    ],
    "escapes": [written("F_Fab", r"Only \\@{2+3}", 25, 25), written("F_Cu", r"\\${TITLE} ${TITLE}", 25, 30)],
    # Whole and in part, turned, higher than wide, filled, hatched, dashed, with arrows, on every kind of layer, and in turned parts.
    "ellipses": [
        *[on(layer, shape(ellipse(28 + 15 * i, 28 + 12 * j, a, b, turn, span), pen, style, fill=fill, more=ends(*tips) if tips else ""))
          for j, (layer, pen, style, fill) in enumerate([
              ("F_SilkS", 0.2, "SOLID", "UNFILLED"), ("F_Cu", 0.25, "SOLID", "FILLED"), ("F_Fab", 0.15, "DASHDOT", "UNFILLED"),
              ("F_SilkS", 0.3, "DOT", "UNFILLED"), ("F_Cu", 0.3, "SOLID", "HATCH"), ("Edge_Cuts", 0.1, "SOLID", "UNFILLED")])
          for i, (a, b, turn, span, tips) in enumerate([
              (6, 3, 0, None, None), (6, 3, 30, None, None), (2, 5, 20, None, None), (6, 4, -25, (20, 200), None),
              (3, 5, 40, (300, 100), ("ARROW", "CIRCLE", 1.5, 1)), (5, 2, 90, (-30, 170), (None, "ARROW_OPEN", 2)), (4, 4, 0, (0, 360), None)])],
        *[part("E%d" % (i + 1), "", 40 + 30 * i, 110, [], "exempt_from_courtyard_requirement: true", angle, " ".join(held(on(*s)) for s in [
            ("F_SilkS", shape(ellipse(40 + 30 * i, 110, 8, 4, 10), 0.2)),
            ("F_Fab", shape(ellipse(40 + 30 * i, 110, 6, 3, 0, (10, 220)), 0.2, more=ends("ARROW", "SQUARE", 2, 1))),
            ("F_SilkS", shape(line((34 + 30 * i, 116), (46 + 30 * i, 118)), 0.2, more=ends("ARROW", "ARROW_OPEN", 2, 1))),
            ("F_Fab", shape(arc((34 + 30 * i, 104), (40 + 30 * i, 101), (46 + 30 * i, 103)), 0.2, more=ends("CIRCLE", "ARROW", 2, 1)))]))
          for i, angle in enumerate([0, 30, 90])],
    ],
    # What parts say of themselves and of their pads.
    "parts": [
        part("R1", "10k ${DNP}", 90, 30, [("/power/VCC", "A"), ("GND", "B")], "do_not_populate: true exclude_from_bill_of_materials: true"),
        part("R2", "${PIN_NAME(1)}/${NET_NAME(1)}", 90, 45, [("/power/VCC", "K"), ("", "")], "exclude_from_position_files: true"),
        *[written("F_Fab", said, 25, 25 + 5 * j) for j, said in enumerate([
            "${R1:DNP}, ${R1:EXCLUDE_FROM_BOM}, ${R1:EXCLUDE_FROM_POS_FILES}.", "${R2:DNP}, ${R2:EXCLUDE_FROM_BOM}, ${r2:EXCLUDE_FROM_POS_FILES}.",
            "${R1:NET_NAME(1)} ${R1:SHORT_NET_NAME(1)} ${R1:PIN_NAME(2)} ${R2:NET_NAME(2)}.", "${R1:NET_NAME(7)} ${R1:PAPER} ${R1:TITLE} ${R1:NOBODY}",
            "${R1:VALUE} ${R2:VALUE} ${R1:LAYER} ${R1:FOOTPRINT_NAME} ${R1:FOOTPRINT_LIBRARY}"])],
    ],
    # Drill counts, version control, net classes and the properties of parts.
    "answers": [
        part("R1", "10k", 90, 30, [("/power/VCC", "A"), ("GND", "B")], """mounting_style: FMS_SMD do_not_populate: true exclude_from_bill_of_materials: true
            description: "A part" keywords: "some words" """, 12.345, more="""overrides { copper_clearance { value_nm: 254000 } solder_paste { solder_paste_margin { value_nm: -50000 }
            solder_paste_margin_ratio { value: -0.125 } } zone_connection: ZCS_THERMAL }"""),
        part("R2", "4k7", 90, 45, [("/power/VCC", "K"), ("", "")], "exclude_from_position_files: true not_in_schematic: true exclude_from_simulation: true"),
        *[written("F_Fab", said, 105, 25 + 4 * j) for j, said in enumerate([
            "${DRILL_OPERATIONS} ${DRILL_SITES} ${DRILL_GROUPS}", "${R1:NET_CLASS(1)} ${R1:NET_CLASS(2)} ${R2:NET_CLASS(2)} ${R2:NET_CLASS(9)}",
            "${VCSSHORTHASH}", "${VCSHASH}"])],
        *[written("F_Fab", "%s: ${R1:PROPERTY.%s}, ${R2:PROPERTY.%s}." % (n, n, n), 25, 25 + 3.5 * j) for j, n in enumerate(PROPERTIES)],
        *[("kiapi.board.types.Via", """%s net { name: "GND" } type: VT_THROUGH pad_stack { type: PST_NORMAL layers: [BL_F_Cu, BL_B_Cu] drill { start_layer: BL_F_Cu end_layer: BL_B_Cu
            diameter { x_nm: %d y_nm: %d } } copper_layers { layer: BL_F_Cu shape: PSS_CIRCLE size { x_nm: 900000 y_nm: 900000 } } }""" % (spot("position", 110 + 4 * i, 50), d, d))
          for i, d in enumerate([300000, 300000, 400000])],
    ],
    # What two variants say of parts.
    "choices": [
        part("R1", "10k", 90, 30, [("A", "A"), ("B", "B")], "do_not_populate: true", more=variant("A", {"Value": "22k"}, "exclude_from_bill_of_materials")
             + variant("B", {}, "do_not_populate", "exclude_from_position_files", "exclude_from_simulation")),
        part("R2", "4k7 ${DNP}", 90, 45, [("A", "A"), ("B", "B")], "", more=variant("B", {"Value": "${VARIANT} ${EXCLUDE_FROM_BOM}"}, "exclude_from_bill_of_materials")),
        *[written("F_Fab", "${%s:DNP}, ${%s:EXCLUDE_FROM_BOM}, ${%s:EXCLUDE_FROM_POS_FILES}, ${%s:EXCLUDE_FROM_SIM}, ${%s:VALUE}, ${%s:PROPERTY.Do_not_Populate}, ${%s:PROPERTY.Value}." % ((r,) * 7),
                  25, 25 + 5 * j) for j, r in enumerate(["R1", "R2"])],
        written("F_Fab", "${VARIANT}: ${VARIANT_DESC}", 25, 35),
    ],
    # What the checks say, escaped variables and one inside another.
    "words": [
        written(layer, said, 25, 25 + 5 * j) for j, (layer, said) in enumerate([
            ("F_SilkS", "Said: ${DRC_ERROR too thin} ${ERC_WARNING odd}."), ("F_SilkS", r"\\${DRC_ERROR kept} \\@{1+2} @{1+2}"),
            ("F_SilkS", "${FILENAME} of ${PROJECTNAME} on ${LAYER}"), ("F_Fab", "${${TITLE}} and ${NOBODY:${TITLE}}"),
            ("F_Fab", "${NOBODY} ${NOBODY:VALUE} ${open"), ("F_Cu", "${COMPANY}: ${CURRENT_DAY} ${PAPER} ${##} ${KICAD_VERSION} ${}{slash}${TITLE}")])
    ],
}
# Net classes, and the patterns of nets that are in them.
CLASSES = {"answers": (["Power", "Quiet"], [("/power/*", "Power"), ("/power/V*", "Quiet")])}
VARIANTS = {"choices": [("A", "The first"), ("B", "")]}

if __name__ == "__main__":
    for n in sys.argv[2:] or BOARDS:
        sheets.fill(sys.argv[1], HERE / n / (n + ".kicad_pcb"), 3, BOARDS[n], VARIANTS.get(n, ()), CLASSES.get(n))
