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

from interchange_diff import BOARDS, ORACLE, components, leftovers


def check_links(archive):
    """Resolve each TOP row to its package pin and the matching SNT TOP backlink."""
    nets, packages = [], []
    data = next(n for n in archive.namelist() if n.endswith("/eda/data"))
    for line in archive.read(data).decode().splitlines():
        if line.startswith("NET "):
            nets.append([])
        elif line.startswith("SNT "):
            nets[-1].append(line.split())
        elif line.startswith("PKG "):
            packages.append([])
        elif line.startswith("PIN "):
            packages[-1].append(line.split()[1])
    checked = 0
    for name in archive.namelist():
        if not name.endswith("/components"):
            continue
        side = "T" if "comp_+_top" in name else "B"
        component = -1
        for line in archive.read(name).decode().splitlines():
            if line.startswith("CMP "):
                component += 1
                package = packages[int(line.split()[1])]
            elif line.startswith("TOP "):
                _, pin, _, _, _, _, net, subnet, label = line.split()
                if package[int(pin)] != label:
                    raise ValueError(f"{name} component {component} pin {pin} has wrong package label {label}")
                if nets[int(net)][int(subnet)] != ["SNT", "TOP", side, str(component), pin]:
                    raise ValueError(f"{name} component {component} pin {pin} has wrong subnet {net}/{subnet}")
                checked += 1
    print(checked, "package pins and subnet backlinks verified")


def heights(cli, board, dest):
    env = dict(os.environ, BLOOD_KICAD_BRIDGE="/nonexistent")
    env.pop("BLOOD_KICAD_UNVERIFIED", None)
    if cli != ORACLE:
        env["BLOOD_KICAD_UNVERIFIED"] = "1"
    env.setdefault("KICAD10_3DMODEL_DIR", str(Path(ORACLE).parent.parent / "share/kicad/3dmodels"))
    subprocess.run([cli, "pcb", "export", "odb", "-o", dest, board], check=True, env=env)
    rows = defaultdict(list)
    with ZipFile(dest) as archive:
        if cli != ORACLE:
            check_links(archive)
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
    return result, rows


def check(cli, board):
    with tempfile.TemporaryDirectory() as tmp:
        want, expected = heights(ORACLE, board, Path(tmp)/"oracle.zip")
        have, actual_rows = heights(cli, board, Path(tmp)/"actual.zip")
    if not want or want.keys() != have.keys():
        raise ValueError(f"component keys differ: {list(want.keys() ^ have.keys())[:5]}")
    bad = []
    for key, target in want.items():
        actual = have[key]
        if actual != target and (actual is None or target is None or abs(actual-target) > 0.0000025):
            bad.append((key[1], target, actual))
    print(board.stem, len(want)-len(bad), "/", len(want), "match,", sum(v is not None for v in want.values()),
          "with height. First differences (ref, KiCad, Blood)", bad[:10])
    for side in expected.keys() | actual_rows.keys():
        missing, extra, _, _ = leftovers(expected[side], actual_rows[side])
        if missing or extra:
            raise ValueError(f"{side}: {missing} missing, {extra} extra component records")
    return len(bad)


if __name__ == "__main__":
    boards = list(BOARDS)
    demos = Path(os.environ.get("KICAD_DEMOS", ".ref/Backplane_KiCad/demos"))
    stick = demos / "stickhub" / "StickHub.kicad_pcb"
    if stick.is_file():
        # Legacy model variables, project-relative paths and artwork-only footprints.
        boards.extend([Path(os.path.relpath(stick)), stick.resolve()])
    # Tall VRML parts and STEP coordinates offset by -128 mm expose
    # rounding differences when projecting in metres instead of mm.
    for name in ("ecc83/ecc83-pp", "ecc83/ecc83-pp_v2", "cm5_minima/CM5_MINIMA_3"):
        board = demos / (name + ".kicad_pcb")
        if board.is_file():
            boards.append(board)
    sys.exit(int(sum(check(sys.argv[1], pcb) for pcb in boards) > 0))
