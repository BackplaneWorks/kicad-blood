"""Compare ODB++ EDA track and via net assignments by feature geometry."""

from collections import Counter, defaultdict
import os
from pathlib import Path
import sys
import tempfile

from interchange_diff import ORACLE, export


def connections(root):
    step = root / "steps/pcb"
    ids = defaultdict(dict)
    with (step / "eda/data").open() as source:
        for line in source:
            if line.startswith("LYR "):
                layers = line.split()[1:]
            elif line.startswith("NET "):
                net = line.split()[1]
            elif line.startswith("SNT "):
                kind = line.split()[1]
            elif line.startswith("FID C ") and kind in ("TRC", "VIA"):
                layer, index = map(int, line.split()[2:4])
                table = ids[layers[layer]]
                assert index not in table, (layer, index)
                table[index] = (kind, net)

    result = Counter()
    for layer, table in ids.items():
        with (step / "layers" / layer / "features").open() as stream:
            features = (s for s in stream if s[:2] in ("P ", "L ", "A ", "S ", "T "))
            for index, record in enumerate(features):
                if index not in table:
                    continue
                kind, net = table.pop(index)
                tag = record[0]
                assert tag in ("LA" if kind == "TRC" else "P"), (layer, index, kind, tag)
                fields = record.split()
                start = tuple(map(float, fields[1:3]))
                geometry = (start,)
                if kind == "TRC":
                    end = tuple(map(float, fields[3:5]))
                    geometry = tuple(sorted((start, end)))
                    if tag == "A":
                        geometry += (tuple(map(float, fields[5:7])),)
                result[layer, tag, geometry, net] += 1
        assert not table, (layer, len(table))
    assert result
    return result


def compare(want, got):
    missing, extra = want - got, got - want
    print(f"{want.total()} track/via references, {missing.total()} missing, {extra.total()} extra")
    for diff in (missing, extra):
        for row in list(diff)[:3]:
            print(row)
    return bool(missing or extra)


if __name__ == "__main__":
    demos = Path(os.getenv("KICAD_DEMOS", ".ref/Backplane_KiCad/demos"))
    board = demos.parent / "qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb"
    with tempfile.TemporaryDirectory(dir=os.getenv("BP_TMP")) as tmp:
        ref, native = Path(tmp, "ref"), Path(tmp, "native")
        export(ORACLE, "odb", board, ref)
        export(sys.argv[1], "odb", board, native)
        sys.exit(compare(connections(ref), connections(native)))
