"""Compare SVG map drawing operations, exact printed coordinates and labels."""
from pathlib import Path
import os
import subprocess
import sys
import tempfile

import plot_diff
from plot_diff import BOARDS, ORACLE, compare

plot_diff.LIMIT = 2


def export(cli, board, args, dest):
    dest.mkdir()
    env = os.environ.copy()
    env.pop("BLOOD_KICAD_BRIDGE", None)
    subprocess.run([cli, "pcb", "export", "drill", "--generate-map", "--map-format", "svg",
                    *args, "-o", str(dest)+"/", board], check=True, env=env, stdout=subprocess.DEVNULL)
    return {p.name: p for p in dest.glob("*.svg")}


def check(cli, board, args, root):
    expected = export(ORACLE, board, args, root/"oracle")
    actual = export(cli, board, args, root/"blood")
    assert expected and expected.keys() == actual.keys(), (expected.keys(), actual.keys())
    failed = 0
    for name, ref in expected.items():
        matched, count, extra, pixels, notes = compare(name, ref, actual[name], root/name)
        print(name, matched, "of", count, "extra", extra, "pixels", pixels)
        if matched != count or extra or pixels or notes:
            failed += 1
            print(*notes, sep="\n")
    return failed


if __name__ == "__main__":
    errors = 0
    for board in BOARDS.values():
        for args in ([], ["--excellon-separate-th"], ["--format", "gerber"]):
            with tempfile.TemporaryDirectory() as root:
                errors += check(sys.argv[1], board.with_suffix(".kicad_pcb"), args, Path(root))
    sys.exit(bool(errors))
