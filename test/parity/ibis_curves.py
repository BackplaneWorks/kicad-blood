"""Check standalone IBIS waveform export. Usage: ibis_curves.py BLOOD_CLI KICAD_SOURCE

Requires ngspice and symlink support. Keep the demo sheet untouched and use
a local copy of the QA model with matched rising and falling test fixtures.
"""
import math
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile


def curves(deck):
    rows = {}
    for name, body in re.findall(r"\.SUBCKT (\S+) GND PIN (.*?)\.ENDS DRIVER", deck, re.S):
        for node, values in re.findall(r"^V(k[ud]) \w+ GND pwl \( (.*?)\)", body, re.M):
            sample = list(map(float, values.split()))
            assert len(sample) >= 4 and len(sample) % 2 == 0 and all(map(math.isfinite, sample)), name
            assert sample[0] == 0 and sample[-2] > 0, name
            rows[name, node] = sample
    assert len(rows) == 10, rows.keys()
    for name, node in rows:
        if node == "ku":
            assert rows[name, node][::2] == rows[name, "kd"][::2]
    return rows


def main(cli, source, root):
    sheet = root / "ibis.kicad_sch"
    sheet.symlink_to(source / "demos/simulation/ibis/ibis.kicad_sch")
    model = (source / "qa/tools/ibis/ibis_v2_1.ibs").read_text()
    start = model.index("[Rising Waveform]") + len("[Rising Waveform]")
    end = model.index("[Falling Waveform]") + len("[Falling Waveform]")
    model = model[:end] + model[start:model.index("#Time", start)] + model[model.index("#Time", end):]
    (root / "ibis_v1_1.ibs").write_text(model)
    env = dict(os.environ, HOME=str(root), BLOOD_KICAD_NO_BRIDGE="1", TMPDIR=str(root))

    def export(fmt):
        out = root / (fmt + ".cir")
        out.unlink(missing_ok=True)
        return subprocess.run([cli, "sch", "export", "netlist", "--format", fmt, "-o", out, sheet],
                              cwd=root, env=env, capture_output=True, text=True, timeout=120)

    decks = []
    for fmt in ("spice", "spicemodel"):
        result = export(fmt)
        assert result.returncode == 0, (result.stdout, result.stderr)
        decks.append(curves((root / (fmt + ".cir")).read_text()))
    assert decks[0] == decks[1]
    env["KICAD_NGSPICE"] = str(root / "missing")
    result = export("spice")
    assert result.returncode == 2 and "ngspice program was not found" in result.stdout + result.stderr
    print("Matched", len(decks[0]), "curves in both formats and refused a missing solver")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="ibis curves ") as temp:
        main(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve(), Path(temp))
