"""Compare lands, padstack offsets and holes separately on KiCad's demo boards."""
from collections import Counter
import os
from pathlib import Path
import sys
import tempfile

from interchange_diff import ORACLE, export, ipc2581, odb


def canonical(x):
    if isinstance(x, tuple):
        return tuple(map(canonical, x))
    if isinstance(x, str):
        return x.replace("top_copper", "f.cu").replace("bottom_copper", "b.cu").replace("F.Cu", "f.cu").replace("B.Cu", "b.cu")
    return x


def geometry(path, fmt):
    records = (ipc2581 if fmt == "ipc2581" else odb)(path)
    result = Counter()
    for name, items in records.items():
        if ".fab:" in name:
            continue
        if not name.endswith((": pad", ": hole")) and not (name.startswith("drill_") and name.endswith(": line")):
            continue
        for item in items:
            if fmt == "odb":
                # The feature's resolved symbol includes width, height and corner radius.
                shape = item[0]
            else:
                # Skip net/set attributes. Keep the full padstack in each pad.
                shape = item[2]
            result[canonical((name, shape))] += 1
    return result


def check(cli, board, fmt):
    with tempfile.TemporaryDirectory() as tmp:
        dest = Path(tmp)
        suffix = ".xml" if fmt == "ipc2581" else ""
        want, got = (dest / (name + suffix) for name in ("oracle", "blood"))
        export(ORACLE, fmt, board, want)
        export(cli, fmt, board, got)
        expected, actual = geometry(want, fmt), geometry(got, fmt)
        assert expected, board
        print(board.stem, fmt, sum((expected & actual).values()), "/", sum(expected.values()))
        for side, diff in (("missing", expected - actual), ("extra", actual - expected)):
            if diff:
                print(side, Counter(k for k, x in diff.elements()), str(next(iter(diff)))[-350:])
        return expected == actual


if __name__ == "__main__":
    demos = Path(os.getenv("KICAD_DEMOS", ".ref/Backplane_KiCad/demos"))
    checks = [check(sys.argv[1], next((demos / name).glob("*.kicad_pcb")), fmt)
              for name in ("complex_hierarchy", "stickhub") for fmt in ("ipc2581", "odb")]
    sys.exit(not all(checks))
