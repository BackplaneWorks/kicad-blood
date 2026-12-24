"""Check ODB++ ZIP packaging independently of interchange_diff.py's content checks."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from zipfile import ZipFile

from interchange_diff import BOARDS, ORACLE


def feature_ids(tree):
    pcb = tree / "steps/pcb"
    refs = set()
    layers = {}
    for file in (pcb/"eda/data", pcb/"eda/shortf"):
        if not file.exists():
            continue
        names = []
        for line in file.read_text().splitlines():
            if line.startswith("LYR "):
                names = line.split()[1:]
            if not line.startswith("FID "):
                continue
            _, kind, layer, index = line.split()
            name = names[int(layer)]
            if name not in layers:
                features = (pcb/"layers"/name/"features").read_text().splitlines()
                layers[name] = [f.split()[0] for f in features if f.startswith(("P ", "L ", "A ", "S "))]
            key = name, int(index)
            assert key not in refs, key
            refs.add(key)
            feature = layers[name][int(index)]
            if file.name == "shortf":
                assert feature == "S"
            if kind == "H":
                if name.startswith(("plugging_", "filling_", "capping_")):
                    assert feature == "P", key
                else:
                    assert name.startswith("drill_") and feature in ("P", "L")
    assert refs
    return len(refs)


def check(cli, board, work):
    dest = work / "out name.zip"
    env = dict(os.environ, BLOOD_KICAD_BRIDGE="/nonexistent")
    env.pop("BLOOD_KICAD_UNVERIFIED", None)
    tree = work / "expanded"
    # Unsupported compression must leave an existing destination intact
    # when no companion CLI is configured.
    existing = work / "existing.tgz"
    existing.write_bytes(b"keep")
    native = env.copy()
    native.pop("BLOOD_KICAD_BRIDGE", None)
    result = subprocess.run([cli, "pcb", "export", "odb", "--compression", "tgz",
                             "-o", existing, board], env=native, capture_output=True)
    assert result.returncode == 2 and existing.read_bytes() == b"keep", result
    members = []
    for exe in [ORACLE, cli]:
        dest.unlink(missing_ok=True)
        subprocess.run([exe, "pcb", "export", "odb", "-o", dest, board], env=env, check=True)
        with ZipFile(dest) as z:
            assert z.testzip() is None
            names = z.namelist()
            assert len(set(names)) == len(names)
            assert all(name.startswith(board.stem + "/") and ".." not in name.split("/") for name in names)
            members.append(set(names))
    assert members[0] == members[1], sorted(members[0] ^ members[1])
    subprocess.run([cli, "pcb", "export", "odb", "--compression", "none", "-o", tree, board],
                   env=env, check=True)
    with ZipFile(dest) as z:
        for member in z.infolist():
            if not member.is_dir():
                path = tree / member.filename.split("/", 1)[1]
                assert z.read(member) == path.read_bytes(), member.filename
    assert not list(work.glob("*.stage-*"))
    print(board.stem, len(members[0]), "members, paths and CRCs verified,", feature_ids(tree), "feature references")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("assertions required")
    for pcb in BOARDS:
        with tempfile.TemporaryDirectory() as tmp:
            check(sys.argv[1], pcb, Path(tmp))
