"""Check the flat material regions, mechanical drawings, manifest and job against KiCad."""
from collections import Counter
from decimal import Decimal
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

from compare_parity import ORACLE_CLI


def geometry(path):
    out = Counter()
    widths = {}
    dark, pos, width, obj, region = True, None, None, "", None
    for line in path.read_text().splitlines():
        if m := re.fullmatch(r"%ADD(\d+)C,([\d.]+)\*%", line):
            widths[m[1]] = Decimal(m[2])
        elif m := re.fullmatch(r"D(\d+)\*", line):
            width = widths[m[1]]
        elif line.startswith(("%TF.GenerationSoftware", "%TF.CreationDate", "G04 ")):
            continue
        elif line.startswith("%TF"):
            out[line] += 1
        elif line.startswith("%TO"):
            obj = line
        elif line == "%TD*%":
            obj = ""
        elif line in ("%LPC*%", "%LPD*%"):
            dark = line == "%LPD*%"
        elif line == "G36*":
            region = []
        elif line == "G37*":
            assert len(region) >= 4 and region[0] == region[-1]
            out[dark, obj, tuple(region)] += 1
            region = None
        elif m := re.fullmatch(r"X(-?\d+)Y(-?\d+)D0([12])\*", line):
            dest = int(m[1]), int(m[2])
            if region is not None:
                region.append(dest)
            elif m[3] == "1":
                assert pos and width
                out[dark, obj, width, tuple(sorted((pos, dest)))] += 1
            pos = dest
        elif line not in ("G01*", "G75*", "M02*", "%MOMM*%", "%FSLAX46Y46*%", ""):
            raise ValueError((path, line))
    assert region is None
    return out


def compare(a,b,standalone):
    bad = 0
    want, got = [json.loads((p/"board-construction.json").read_bytes()) for p in (a,b)]
    for k in want.keys() | got.keys():
        if want.get(k) != got.get(k):
            print(a.name, "different", k)
            bad += 1
    assert {p.name for p in a.iterdir()} == {p.name for p in b.iterdir()}
    if not standalone:
        jobs = [json.loads(next(p.glob("*.gbrjob")).read_bytes()) for p in (a,b)]
        left, right = [sorted(job["FilesAttributes"], key=lambda x: x["Path"]) for job in jobs]
        assert left == right
    for row in want["files"]:
        name = row["path"]
        w, g = [geometry(p/name) for p in (a,b)]
        if w != g:
            bad += 1
            print(name, "missing",sum((w-g).values()),next(iter(w-g),None),"extra",sum((g-w).values()),next(iter(g-w),None))
        else:
            print(name,sum(w.values()),"records match")
    return bad


if __name__ == "__main__":
    demos = Path(os.environ.get("KICAD_DEMOS",".ref/Backplane_KiCad/demos"))/"backplane-structure"
    boards = list(demos.glob("*.kicad_pcb"))
    if not boards or not __debug__:
        sys.exit("requires the Backplane structure demos and assertions")
    bad = 0
    env = dict(os.environ)
    env.pop("BLOOD_KICAD_BRIDGE",None)
    for board in boards:
        for flags in (["export","gerbers"], ["export","gerbers","--board-plot-params"],
                      ["structure","--export-fabrication"]):
            with tempfile.TemporaryDirectory() as root:
                dirs = Path(root)/"ref",Path(root)/"got"
                for exe,dest in zip((ORACLE_CLI,sys.argv[1]),dirs):
                    subprocess.run([exe,"pcb",*flags,"-o",dest,board],check=True,env=env,stdout=subprocess.DEVNULL)
                bad += compare(*dirs,flags[0] == "structure")
    sys.exit(bool(bad))
