"""Compare each ODB++ component's physical height to KiCad, including absent attributes.

Usage: BACKPLANE_STEP2GLB=/path/to/helper python3 test/parity/odb_heights.py BLOOD_CLI
"""
from collections import defaultdict
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from zipfile import ZipFile

from interchange_diff import BOARDS, ORACLE, components


def heights(cli, board, dest):
    env = dict(os.environ, BLOOD_KICAD_BRIDGE="/nonexistent")
    env.pop("BLOOD_KICAD_UNVERIFIED", None)
    env.setdefault("KICAD10_3DMODEL_DIR", str(Path(ORACLE).parent.parent / "share/kicad/3dmodels"))
    subprocess.run([cli, "pcb", "export", "odb", "-o", dest, board], check=True, env=env)
    rows = defaultdict(list)
    with ZipFile(dest) as archive:
        for name in archive.namelist():
            if name.endswith("/components"):
                components(name, archive.read(name).decode(), rows)
    result = {}
    for side, parts in rows.items():
        for body, attrs, _ in parts:
            key = (side, body[4], *body[:2])
            if key in result:
                raise ValueError(f"ambiguous placement {key}")
            result[key] = dict(attrs).get(".comp_height")
    return result


def check(cli, board):
    with tempfile.TemporaryDirectory() as tmp:
        want = heights(ORACLE, board, Path(tmp)/"oracle.zip")
        have = heights(cli, board, Path(tmp)/"actual.zip")
    if not want or want.keys() != have.keys():
        raise ValueError(f"component keys differ: {list(want.keys() ^ have.keys())[:5]}")
    bad = []
    for key, target in want.items():
        actual = have[key]
        if actual != target and (actual is None or target is None or abs(actual-target) > 0.0000025):
            bad.append((key[1], target, actual))
    print(board.stem, len(want)-len(bad), "/", len(want), "match,", sum(v is not None for v in want.values()),
          "with height. First differences (ref, KiCad, Blood)", bad[:10])
    return len(bad)


if __name__ == "__main__":
    sys.exit(int(sum(check(sys.argv[1], pcb) for pcb in BOARDS) > 0))
