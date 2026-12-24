"""Compare drill map map drawing operations, exact printed coordinates and labels."""
from pathlib import Path
import os
import io
import re
from collections import Counter, defaultdict
from PIL import Image
import gerber_geometry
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
    return {p.name: p for p in dest.glob("*-drl_map.*")}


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


def dxf_entities(path):
    """Entity coordinates to the nearest nm, independent of DXF handles and order."""
    lines = path.read_text().splitlines()
    groups = list(zip(map(int, lines[::2]), map(str.strip, lines[1::2]), strict=True))
    result = Counter()
    unit = groups[groups.index((9, "$INSUNITS"))+1][1]
    assert unit in ("1", "4")
    scale = 25400000 if unit == "1" else 1000000
    result["units", unit] = 1
    i = groups.index((2, "ENTITIES"))+1
    while groups[i] != (0, "ENDSEC"):
        kind = groups[i][1]
        j = i+1
        while groups[j][0] != 0:
            j += 1
        g = dict(groups[i+1:j])
        point = lambda k: tuple(round(float(g[n+k])*scale) for n in (10,20))
        row = kind, g[8], g[6]
        if kind == "LINE":
            row += tuple(sorted((point(0), point(1))))
        else:
            assert kind in ("CIRCLE", "ARC"), kind
            row += (point(0), round(float(g[40])*scale))
            if kind == "ARC":
                row += tuple(round(float(g[n])%360, 5)%360 for n in (50,51))
        result[row] += 1
        i = j
    return result


def gerber_map(path):
    # Compare integer ticks in the same mandatory 4.5 grid. The shared parser
    # expects 4.6, so adapt its format declaration for both sides equally.
    text = path.read_text()
    assert "%FSLAX45Y45*%" in text
    scratch = path.with_suffix(".ticks")
    scratch.write_text(text.replace("%FSLAX45Y45*%", "%FSLAX46Y46*%"))
    return sum(gerber_geometry.parse(scratch).values(), Counter())


def ps_pixels(path):
    proc = subprocess.run(["gs", "-dSAFER", "-dBATCH", "-dNOPAUSE", "-dEPSCrop", "-q",
                    "-sDEVICE=pnggray", "-r150", "-dGraphicsAlphaBits=4",
                    "-sOutputFile=-", "-"], input=path.read_bytes(), stdout=subprocess.PIPE, check=True)
    pix = np.asarray(Image.open(io.BytesIO(proc.stdout))).astype(int)
    assert pix.min() == 0
    return pix


def check(cli, board, args, root):
    expected = export(ORACLE, board, args, root/"oracle")
    actual = export(cli, board, args, root/"blood")
    assert expected and expected.keys() == actual.keys(), (expected.keys(), actual.keys())
    failed = 0
    for name, ref in expected.items():
        if ref.suffix in (".dxf", ".gbr"):
            decode = dxf_entities if ref.suffix == ".dxf" else gerber_map
            a,b = decode(ref),decode(actual[name])
            matched,count,extra = (a&b).total(),a.total(),(b-a).total()
            pixels = 0
            notes = [f"missing {list((a-b).keys())[:2]}, extra {list((b-a).keys())[:2]}"] if a!=b else []
        elif ref.suffix == ".ps":
            a,b = ps_pixels(ref),ps_pixels(actual[name])
            pixels = (abs(a-b)>plot_diff.LEVEL).sum()
            matched,count,extra,notes = int(not pixels),1,0,[]
        elif ref.suffix == ".pdf":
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
            for fmt in ([], *[["--map-format", f] for f in ("svg", "dxf", "gerberx2", "ps")]):
                with tempfile.TemporaryDirectory() as root:
                    errors += check(sys.argv[1], board.with_suffix(".kicad_pcb"), args + fmt, Path(root))
        for fmt in ("dxf", "gerberx2"):
            with tempfile.TemporaryDirectory() as root:
                args = ["--map-format", fmt, "--drill-origin", "plot", "-u", "in"]
                errors += check(sys.argv[1], board.with_suffix(".kicad_pcb"), args, Path(root))
    sys.exit(bool(errors))
