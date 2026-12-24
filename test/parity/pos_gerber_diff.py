"""Gerber placement geometry and X2 attributes, including optional board edges."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from gerber_geometry import parse
from plot_diff import BOARDS, ORACLE


def export(cli, board, args, dest):
    env = os.environ.copy()
    env.pop("BLOOD_KICAD_BRIDGE", None)
    subprocess.run([cli, "pcb", "export", "pos", "--format", "gerber",
                    "--side", *args.split(), board], env=env, check=True,
                   cwd=dest, stdout=subprocess.DEVNULL)
    path = dest / board.with_suffix(".gbr").name
    data = parse(path)
    path.unlink()
    return data


def main():
    failed = count = 0
    boards = [b.with_suffix(".kicad_pcb") for b in BOARDS.values()]
    boards.extend(Path(p).resolve() for p in sys.argv[2:])
    with tempfile.TemporaryDirectory() as tmp:
        for board in boards:
            for side in ("front", "back"):
                for flags in ("", " --exclude-dnp --exclude-bom --gerber-board-edge"):
                    args = side + flags
                    ref = export(ORACLE, board, args, Path(tmp))
                    result = export(Path(sys.argv[1]).resolve(), board, args, Path(tmp))
                    count += 1
                    failed += int(ref != result)
                    for kind in ref:
                        if ref[kind] != result[kind]:
                            missing = ref[kind] - result[kind]
                            extra = result[kind] - ref[kind]
                            print(board.stem, args, kind, missing.total(), extra.total(),
                                  next(iter(missing), None), next(iter(extra), None))
    print(f"{count-failed}/{count} component files matched")
    return int(bool(failed))


if __name__ == "__main__":
    sys.exit(main())
