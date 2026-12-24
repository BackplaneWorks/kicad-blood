"""Compare PDF and SVG map drawing operations, exact printed coordinates and labels."""
from pathlib import Path
import os
import re
from collections import defaultdict
import numpy as np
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
    subprocess.run([cli, "pcb", "export", "drill", "--generate-map",
                    *args, "-o", str(dest)+"/", board], check=True, env=env, stdout=subprocess.DEVNULL)
    return {p.name: p for p in dest.iterdir() if p.suffix in (".svg", ".pdf")}


def pdf_paths(path):
    """Ignore redundant black ink selection and compare coordinates numerically."""
    groups = defaultdict(list)
    for op, count in plot_diff.pdf_shapes(path).items():
        # Both writers start pages with black stroke and fill. PCBNEW sets both again.
        op = op.replace("('RG', '0 0 0 RG'), ", "").replace("('rg', '0 0 0 rg'), ", "")
        values = []
        def param(m):
            values.append(float(m[0]))
            return "#"
        key = re.sub(r"(?<!\S)-?\d+(?:\.\d+)?(?=\s)", param, op) if op.startswith("1 [") else op
        groups[key].extend([values] * count)
    return groups


def check_pdf(ref, got, work):
    a, b = pdf_paths(ref), pdf_paths(got)
    assert a.keys() == b.keys(), list(a.keys() ^ b.keys())[:2]
    for key in a:
        assert len(a[key]) == len(b[key]), key
        # KiCad writes some points with six significant digits. One plot unit
        # is 2.54 um, so allow one last-place difference of 0.1 unit.
        np.testing.assert_allclose(sorted(a[key]), sorted(b[key]), rtol=0, atol=0.100001)
    left, right = work/"left", work/"right"
    left.mkdir(exist_ok=True)
    right.mkdir(exist_ok=True)
    p, = plot_diff.pictures(ref, left)
    q, = plot_diff.pictures(got, right)
    pixels = (abs(p-q).max(axis=2) > plot_diff.LEVEL).sum()
    n = sum(map(len, a.values()))
    return n, n, 0, pixels, []


def check(cli, board, args, root):
    expected = export(ORACLE, board, args, root/"oracle")
    actual = export(cli, board, args, root/"blood")
    assert expected and expected.keys() == actual.keys(), (expected.keys(), actual.keys())
    failed = 0
    for name, ref in expected.items():
        if ref.suffix == ".pdf":
            matched, count, extra, pixels, notes = check_pdf(ref, actual[name], root)
        else:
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
            for fmt in ([], ["--map-format", "svg"]):
                with tempfile.TemporaryDirectory() as root:
                    errors += check(sys.argv[1], board.with_suffix(".kicad_pcb"), args + fmt, Path(root))
    sys.exit(bool(errors))
