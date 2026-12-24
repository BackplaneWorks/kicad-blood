"""Check copper names, types and every routed line and arc in ODB++ exports."""
from collections import Counter, defaultdict
import os
from pathlib import Path
import sys
import tempfile

from interchange_diff import ORACLE, blocks, export, features


def tracks(folder):
    records = defaultdict(list)
    blocks("matrix/matrix", (folder / "matrix/matrix").read_text(), records)
    result = Counter()
    for tag, *attrs in records["matrix"]:
        layer = dict(attrs)
        if tag != "LAYER" or layer["TYPE"] not in ("SIGNAL", "POWER_GROUND", "MIXED"):
            continue
        name = layer["NAME"]
        result[name, layer["TYPE"]] += 1
        # Only read line/arc features and their symbol and attribute dictionaries.
        path = folder / "steps/pcb/layers" / name / "features"
        with path.open() as stream:
            data = "".join(line for line in stream if line.startswith(("A ", "L ", "$", "@", "&")))
        features(name, data, records)
        for kind in ("line", "arc"):
            result.update((name, item) for item in records[f"{name}: {kind}"])
    assert result
    return result


def check(cli, board):
    with tempfile.TemporaryDirectory(dir=os.getenv("BP_TMP")) as tmp:
        want, got = Path(tmp, "oracle"), Path(tmp, "blood")
        export(ORACLE, "odb", board, want)
        export(cli, "odb", board, got)
        expected, actual = tracks(want), tracks(got)
    print(board.stem, sum((expected & actual).values()), "/", sum(expected.values()))
    for label, diff in (("missing", expected - actual), ("extra", actual - expected)):
        if diff:
            print(label, sum(diff.values()), diff.most_common(2))
    return expected == actual


if __name__ == "__main__":
    demos = Path(os.getenv("KICAD_DEMOS", ".ref/Backplane_KiCad/demos"))
    boards = list(map(Path, sys.argv[2:])) or [
        next((demos / name).glob("*.kicad_pcb"))
        for name in ("stickhub", "complex_hierarchy", "constraints", "jetson-agx-thor-baseboard")
    ] + [demos.parent / "qa/data/pcbnew" / name / (name + ".kicad_pcb")
         for name in ("issue22010", "issue24875")]
    sys.exit(not all([check(sys.argv[1], board) for board in boards]))
