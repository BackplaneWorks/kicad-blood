"""Compare ODB++ profile contours, routes and slot chains with KiCad."""
from collections import defaultdict
import os
from pathlib import Path
import sys
import tempfile

from interchange_diff import BOARDS, ORACLE, export, features, ipc2581, leftovers


def geometry(cli, board, folder):
    export(cli, "odb", board, folder)
    data = defaultdict(list)
    for name in ("steps/pcb/profile", "steps/pcb/layers/rout/features"):
        features(name, (folder / name).read_text(), data)
    if board.stem.startswith("issue24875"):
        xml = folder.with_suffix(".xml")
        export(cli, "ipc2581", board, xml)
        data["IPC-2581 profile"] = ipc2581(xml)["profile"]
        assert data["IPC-2581 profile"]
    return data


def compare(cli, board):
    with tempfile.TemporaryDirectory(dir=os.getenv("BP_TMP")) as tmp:
        want = geometry(ORACLE, board, Path(tmp, "reference"))
        got = geometry(cli, board, Path(tmp, "native"))
    differences = [key for key in sorted(want.keys() | got.keys())
                   if any(leftovers(want[key], got[key])[:2])]
    print(board.stem, "differs " + ", ".join(differences) if differences else "OK")
    return not differences


if __name__ == "__main__":
    demos = Path(os.getenv("KICAD_DEMOS", ".ref/Backplane_KiCad/demos"))
    boards = list(map(Path, sys.argv[2:])) or [
        *BOARDS, demos / "constraints/constraints.kicad_pcb",
        demos / "stickhub/StickHub.kicad_pcb",
        *(demos.parent / "qa/data/pcbnew" / name / (name + ".kicad_pcb")
          for name in ("issue24875", "issue24875_capstraight", "issue24875_fullround")),
    ]
    sys.exit(not all([compare(sys.argv[1], board) for board in boards]))
