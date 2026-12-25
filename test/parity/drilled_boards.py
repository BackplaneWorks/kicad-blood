#!/usr/bin/env python3
"""Boards for solid_layers.py with every kind of hole: countersinks, counterbores, second and third drills, blind vias.

usage: drilled_boards.py DIR
"""
import sys
from pathlib import Path

HEAD = """(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.99")
 (general (thickness 1.6)) (paper "A4")
 (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (7 "B.SilkS" user) (1 "F.Mask" user) (3 "B.Mask" user) (25 "Edge.Cuts" user))
 (setup (stackup (layer "F.SilkS" (type "Top Silk Screen")) (layer "F.Mask" (type "Top Solder Mask") (thickness 0.01))
  (layer "F.Cu" (type "copper") (thickness 0.035)) (layer "dielectric 1" (type "prepreg") (thickness 0.2) (material "FR4"))
  (layer "In1.Cu" (type "copper") (thickness 0.0175)) (layer "dielectric 2" (type "core") (thickness 1.055) (material "FR4"))
  (layer "In2.Cu" (type "copper") (thickness 0.0175)) (layer "dielectric 3" (type "prepreg") (thickness 0.2) (material "FR4"))
  (layer "B.Cu" (type "copper") (thickness 0.035)) (layer "B.Mask" (type "Bottom Solder Mask") (thickness 0.01)) (layer "B.SilkS" (type "Bottom Silk Screen"))))
"""


def machined(side, kind, size, depth=None, angle=None):
    return f' ({side}_post_machining {kind} (size {size})' + (f" (depth {depth})" if depth else "") + (f" (angle {angle})" if angle else "") + ")"


def pad(n, x, y, width, drill, more="", plated=True, shape="circle"):
    kind = "thru_hole" if plated else "np_thru_hole"
    return f'''(footprint "t:P{n}" (layer "F.Cu") (at {x} {y}) (attr through_hole)
 (pad "{n if plated else ''}" {kind} {shape} (at 0 0) (size {width} {width}) (drill {drill}) (layers "*.Cu" "*.Mask"){' (net "A")' if plated else ''}{more}))
'''


def via(x, y, size, drill, more="", layers='"F.Cu" "B.Cu"', kind=""):
    return f'(via {kind} (at {x} {y}) (size {size}) (drill {drill}){more} (layers {layers}) (net "B"))\n'


def track(x1, y1, x2, y2, layer, net="B", width=0.25):
    return f'(segment (start {x1} {y1}) (end {x2} {y2}) (width {width}) (layer "{layer}") (net "{net}"))\n'


def board(items, w=40, h=30):
    return HEAD + "".join(items) + f'(gr_rect (start 0 0) (end {w} {h}) (stroke (width 0.1) (type solid)) (fill none) (layer "Edge.Cuts"))\n)\n'


def crossed(x, y):
    return [track(x - 2.5, y, x, y, "In1.Cu"), track(x, y, x + 2.5, y, "In2.Cu"), track(x, y - 2.5, x, y, "F.Cu"), track(x, y, x, y + 2.5, "B.Cu")]


SINK, BORE = "countersink", "counterbore"
BOARDS = {
    "sunk_pads": [
        pad(1, 5, 5, 6.5, 3.2, machined("front", SINK, 6, None, 90)), pad(2, 14, 5, 5, 3.2, machined("front", SINK, 6, 1.2, 82)),
        pad(3, 23, 5, 6.5, 3.2, machined("back", SINK, 6, None, 90)), pad(4, 32, 5, 6.5, 3, machined("front", SINK, 5, 0.7, 100) + machined("back", SINK, 5, 0.7, 100)),
        pad(5, 5, 15, 3.2, 3.2, machined("front", SINK, 6, None, 90), plated=False), pad(6, 14, 15, 3.2, 3.2, machined("back", SINK, 7, None, 120), plated=False),
        pad(7, 23, 15, 6, 1, machined("front", SINK, 4, 0.5, 90)), pad(8, 32, 15, 6.5, 1, machined("front", SINK, 3.5, None, 90) + machined("back", SINK, 3.5, None, 90)),
        pad(9, 5, 24, 7, 3, machined("front", SINK, 5, None, 90), shape="rect"), pad(10, 14, 24, 7, 3, machined("front", BORE, 5, 0.6) + machined("back", SINK, 5, None, 90)),
        pad(11, 23, 24, 8, 2, machined("front", SINK, 6, None, 60)),
    ],
    "sunk_vias": [i for x, y, more in [
        (5, 5, machined("front", SINK, 1.2, None, 90)), (12, 5, machined("front", SINK, 1.5, 0.3, 90)), (19, 5, machined("back", SINK, 1.2, None, 90)),
        (26, 5, machined("front", SINK, 1.6, None, 90) + machined("back", SINK, 1.6, None, 90)), (5, 15, machined("front", SINK, 0.9, 0.9, 60)), (12, 15, machined("front", SINK, 3, None, 120)),
    ] for i in [via(x, y, 1.0, 0.5, more), *crossed(x, y)]],
    "bored": [i for x, y, more in [
        (5, 5, machined("front", BORE, 1.4, 0.3)), (12, 5, machined("back", BORE, 1.4, 0.5)), (19, 5, machined("front", BORE, 1.4, 0.2) + machined("back", BORE, 1.2, 0.2)), (26, 5, machined("front", BORE, 0.8, 0.02)),
    ] for i in [via(x, y, 1.0, 0.5, more), *crossed(x, y)]] + [
        pad(1, 5, 15, 7, 3.2, machined("front", BORE, 6, 0.8)), pad(2, 15, 15, 5, 3.2, machined("back", BORE, 6, 0.8)), pad(3, 25, 15, 3.2, 3.2, machined("front", BORE, 6, 1.0), plated=False)],
    "redrilled": [
        *[i for x, y, more in [
            (5, 5, ' (backdrill (size 0.8) (layers "B.Cu" "In2.Cu"))'), (12, 5, ' (backdrill (size 0.8) (layers "F.Cu" "In1.Cu"))'),
            (19, 5, ' (backdrill (size 0.8) (layers "B.Cu" "In2.Cu")) (tertiary_drill (size 0.7) (layers "F.Cu" "In1.Cu"))'), (26, 5, ' (backdrill (size 1.3) (layers "B.Cu" "In1.Cu"))'),
        ] for i in [via(x, y, 1.0, 0.5, more), *crossed(x, y)]],
        pad(1, 5, 15, 2, 1, ' (backdrill (size 1.4) (layers "B.Cu" "In2.Cu"))'), pad(2, 12, 15, 2, 1, ' (backdrill (size 1.4) (layers "B.Cu" "In1.Cu"))' + machined("front", SINK, 1.8, None, 90))],
    "blind": [
        via(5, 5, 0.6, 0.3, layers='"F.Cu" "In1.Cu"', kind="blind"), via(9, 5, 0.6, 0.3, layers='"In1.Cu" "In2.Cu"', kind="buried"), via(13, 5, 0.5, 0.2, layers='"In2.Cu" "B.Cu"', kind="micro"),
        via(17, 5, 0.6, 0.3, layers='"F.Cu" "In1.Cu"', kind="blind"), via(17, 5, 0.6, 0.3, layers='"In2.Cu" "B.Cu"', kind="blind"),
        track(5, 5, 9, 5, "In1.Cu"), track(9, 5, 13, 5, "In2.Cu"), track(13, 5, 17, 5, "B.Cu"), track(5, 5, 5, 9, "F.Cu")],
}


def main():
    out = Path(sys.argv[1])
    for name, items in BOARDS.items():
        own = out / name
        own.mkdir(parents=True, exist_ok=True)
        (own / f"{name}.kicad_pcb").write_text(board(items))


if __name__ == "__main__": main()
