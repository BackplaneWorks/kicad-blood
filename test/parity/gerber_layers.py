"""Compare Gerber layer selection, filenames, job entries and X2 file roles."""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

from compare_parity import ORACLE_CLI


def inspect(cli, board, flags, dest):
    env = dict(os.environ)
    env.pop("BLOOD_KICAD_BRIDGE", None)
    subprocess.run([cli, "pcb", "export", "gerbers", *flags, "-o", dest, board],
                   stdout=subprocess.DEVNULL, env=env, check=True)
    result = {}
    for path in dest.iterdir():
        if path.suffix == ".json":
            result[path.name] = json.loads(path.read_bytes())
        elif path.suffix == ".gbrjob":
            result[path.name] = sorted(json.loads(path.read_bytes())["FilesAttributes"],
                                       key=lambda item: item["Path"])
        else:
            with path.open("rb") as plot:
                result[path.name] = re.findall(rb"%TF\.(?:FileFunction|FilePolarity),[^*]+", plot.read(4096))
    return result


def check(cli, board, flags):
    with tempfile.TemporaryDirectory(prefix="gerber-layers-") as tmp:
        want = inspect(ORACLE_CLI, board, flags, Path(tmp) / "want")
        got = inspect(cli, board, flags, Path(tmp) / "got")
    bad = [key for key in sorted(set(want) | set(got)) if want.get(key) != got.get(key)]
    print(board.stem, flags, len(want), "files, mismatches", bad)
    for key in bad[:2]:
        print(key, str(want.get(key))[:220], str(got.get(key))[:220])
    return bool(bad)


if __name__ == "__main__":
    demos = Path(os.environ.get("KICAD_DEMOS", ".ref/Backplane_KiCad/demos"))
    boards = list(map(Path, sys.argv[2:])) or [next((demos / name).glob("*.kicad_pcb"))
                                             for name in ("stickhub", "complex_hierarchy", "pic_programmer")]
    results = [check(sys.argv[1], board, flags) for board in boards
               for flags in ([], ["--board-plot-params"], ["-l", "F.Cu,B.Cu,F.Silkscreen,Edge.Cuts"])]
    sys.exit(any(results))
