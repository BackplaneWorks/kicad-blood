"""Gerber placement files line by line against KiCad's, both sides, with and without the board's outline."""
from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

from plot_diff import BOARDS, ORACLE

# Who made the file, and when.
OWN = re.compile(rb"TF\.(GenerationSoftware|CreationDate)|G04 Created by")
FLAGS = ([], ["--exclude-dnp", "--exclude-bom", "--gerber-board-edge"])


def export(cli, board, args, dest):
    env = {k: v for k, v in os.environ.items() if k != "BLOOD_KICAD_BRIDGE"}
    r = subprocess.run([cli, "pcb", "export", "pos", "--format", "gerber", *args, "-o", dest, board],
                       env=env, capture_output=True)
    if r.returncode or not os.path.exists(dest):
        return [b"status %d: %s" % (r.returncode, r.stderr.strip()[-200:])]
    return [s for s in Path(dest).read_bytes().split(b"\n") if not OWN.search(s)]


def compare(job):
    board, args = job
    with tempfile.TemporaryDirectory(dir=os.environ.get("BP_TMP")) as tmp:
        ref = export(ORACLE, board, args, f"{tmp}/kicad.gbr")
        own = export(str(Path(sys.argv[1]).resolve()), board, args, f"{tmp}/ours.gbr")
    if ref == own and len(ref) > 5:
        return ""
    k = next((i for i, (a, b) in enumerate(zip(ref, own)) if a != b), min(len(ref), len(own)))
    a, b = (s[k] if k < len(s) else b"end" for s in (ref, own))
    return f"line {k}: KiCad {a!r}, ours {b!r}"


def main():
    boards = [b.with_suffix(".kicad_pcb") for b in BOARDS.values()] + [Path(p).resolve() for p in sys.argv[2:]]
    jobs = [(b, ["--side", side, *more]) for b in boards for side in ("front", "back") for more in FLAGS]
    failed = 0
    with ThreadPoolExecutor(int(os.environ.get("P", "3"))) as pool:
        for (board, args), said in zip(jobs, pool.map(compare, jobs)):
            if said:
                failed += 1
                print("FAIL", board.name, *args, said)
    print(f"{len(jobs) - failed}/{len(jobs)} placement files the same")
    return int(bool(failed))


if __name__ == "__main__":
    sys.exit(main())
