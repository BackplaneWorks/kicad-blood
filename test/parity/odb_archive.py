"""Check ODB++ ZIP packaging independently of interchange_diff.py's content checks."""
import os
from pathlib import Path
import re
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
    # Until strict interchange parity, only the test opt-in may emit native ODB++.
    tree = work / "expanded"
    tgz = work / "new.tgz"
    existing = work / "existing.tgz"
    existing.write_bytes(b"keep")
    for value in (None, "", "0", "true"):
        denied = env.copy()
        if value is not None:
            denied["BLOOD_KICAD_UNVERIFIED"] = value
        for bridge in (None, ORACLE):
            if bridge is None:
                denied.pop("BLOOD_KICAD_BRIDGE")
            else:
                denied["BLOOD_KICAD_BRIDGE"] = bridge
            for target, options in ((dest, []), (dest, ["--compression", "zip"]),
                                    (tree, ["--compression", "none"]),
                                    (tgz, ["--compression", "tgz"]),
                                    (existing, ["--compression", "tgz"])):
                result = subprocess.run([cli, "pcb", "export", "odb", *options, "-o", target, board],
                                        env=denied, capture_output=True)
                assert result.returncode == 2, (value, bridge, result)
                assert not dest.exists() and not tree.exists() and not tgz.exists()
                assert existing.read_bytes() == b"keep"
                assert b"BLOOD_KICAD_UNVERIFIED=1" in result.stderr, result
    members = []
    for exe in [ORACLE, cli]:
        if exe == cli:
            env["BLOOD_KICAD_UNVERIFIED"] = "1"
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
                # The two runs may fall in different seconds.
                packed, plain = (re.sub(rb"\d{8}\.\d{6}|\d{4}-\d\d-\d\dT[\d:]+", b"DATE", x) for x in (z.read(member), path.read_bytes()))
                assert packed == plain, member.filename
    assert not list(work.glob("*.stage-*"))
    print(board.stem, len(members[0]), "members, paths and CRCs verified,", feature_ids(tree), "feature references")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("assertions required")
    for pcb in BOARDS:
        with tempfile.TemporaryDirectory() as tmp:
            check(sys.argv[1], pcb, Path(tmp))
