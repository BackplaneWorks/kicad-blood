"""Check ODB++ drill layer presence, physical spans, tools and EDA hole references."""
from collections import Counter, defaultdict
from pathlib import Path
import os
import sys
import tempfile
import xml.etree.ElementTree as ET

from interchange_diff import ORACLE, blocks, export, features


def inspect(folder):
    step = folder / "steps/pcb"
    kinds = ("drill_", "filling_", "capping_")
    layers = {p.name: p for p in (step / "layers").iterdir() if p.name.startswith(kinds)}
    data = defaultdict(list)
    blocks("matrix/matrix", (folder / "matrix/matrix").read_text(), data)
    matrix = {}
    for kind, *items in data["matrix"]:
        row = dict(items)
        if kind == "LAYER" and row["NAME"].startswith(kinds):
            assert row["TYPE"] == ("DRILL" if row["NAME"].startswith("drill_") else "DOCUMENT")
            assert row["NAME"] not in matrix
            matrix[row["NAME"]] = row["START_NAME"], row["END_NAME"]
    stack = {}
    for layer in ET.parse(folder / "matrix/stackup.xml").iter():
        if layer.get("LayerName", "").startswith(kinds):
            name = layer.attrib["LayerName"]
            assert name not in stack
            if name.startswith("drill_"):
                assert layer.get("LayerType") == "DRILL"
                stack[name] = layer.attrib["MechStartLayerName"], layer.attrib["MechEndLayerName"]
            else:
                assert layer.get("LayerType") == "DOCUMENT"
                stack[name] = matrix[name]
    assert matrix == stack and layers.keys() == matrix.keys(), (matrix, stack, layers.keys())

    counts = {}
    for name, directory in layers.items():
        text = (directory / "features").read_text()
        features(name, text, data)
        # IPC-4761 protection attributes reference strings by index.
        strings = dict(line[1:].split(" ", 1) for line in text.splitlines() if line.startswith("&"))
        for feature in ("pad", "line"):
            key = f"{name}: {feature}"
            data[key] = [(body, tuple((k, strings[str(int(v))] if k.startswith(".ipc_via_type_") else v)
                                     for k, v in attrs)) for body, attrs in data[key]]
        if name.startswith("drill_"):
            blocks(name + "/tools", (directory / "tools").read_text(), data)
        counts[name] = sum(line.startswith(("P ", "L ")) for line in text.splitlines())

    refs = set()
    # Verify the copper layers linked to each drilled via independently of
    # generated layer IDs, net numbers and per-layer feature order.
    vias = []
    via = None
    names = []
    for line in (step / "eda/data").read_text().splitlines():
        if line == "SNT VIA":
            via = []
            vias.append(via)
        elif line.startswith(("SNT ", "NET ")):
            via = None
        elif via is not None and line.startswith("FID "):
            via.append(names[int(line.split()[2])])
        if line.split()[:1] == ["LYR"]:
            names = line.split()[1:]
            assert all(n in layers for n in names if n.startswith(kinds)), names
        elif line.startswith("FID H "):
            layer, index = map(int, line.split()[2:4])
            name = names[layer]
            assert 0 <= index < counts[name] and (name, index) not in refs
            refs.add((name, index))
    records = {k: Counter(v) for k, v in data.items() if k != "matrix"}
    records["EDA layers"] = Counter(names)
    records["via spans"] = Counter(tuple(sorted(via)) for via in vias)
    points = (step / "netlists/cadnet/netlist").read_text().splitlines()
    records["via access"] = Counter(tuple(map(float, p[1:4])) + (p[4], p[6])
                                    for line in points if line.endswith(" v") for p in [line.split()])
    return matrix, records, refs


def check(cli, board):
    with tempfile.TemporaryDirectory(dir=os.getenv("BP_TMP")) as tmp:
        want, got = Path(tmp, "oracle"), Path(tmp, "blood")
        export(ORACLE, "odb", board, want)
        export(cli, "odb", board, got)
        expected, actual = inspect(want), inspect(got)
        print(board.stem, list(expected[0]), len(expected[2]), "hole references")
        for key in sorted(expected[1].keys() | actual[1].keys()):
            if expected[1].get(key) != actual[1].get(key):
                print("  differs", key)
        if expected[0] != actual[0]:
            print("  actual layers", actual[0])
        if expected[2] != actual[2]:
            print("  reference differences", len(expected[2] ^ actual[2]))
        return expected == actual


if __name__ == "__main__":
    demos = Path(os.getenv("KICAD_DEMOS", ".ref/Backplane_KiCad/demos"))
    boards = list(map(Path, sys.argv[2:])) or [
        next((demos / name).glob("*.kicad_pcb"))
        for name in ("stickhub", "complex_hierarchy", "constraints")
    ] + [demos.parent / "qa/data/pcbnew" / name / (name + ".kicad_pcb")
         for name in ("issue22010", "issue24735", "issue24875")]
    if len(sys.argv) == 2:
        qa = demos.parent / "qa/data/pcbnew"
        boards.extend([qa / "issue18142.kicad_pcb", qa / "via_stacks.kicad_pcb"])
        boards.extend(sorted((qa / "drc_via_stack").glob("*.kicad_pcb")))
    results = [check(sys.argv[1], board) for board in boards]
    sys.exit(not all(results))
