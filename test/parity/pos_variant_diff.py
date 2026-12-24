"""Compare position variants against the installed KiCad CLI on upstream QA boards."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from gerber_geometry import parse
from plot_diff import ORACLE


def export(cli, board, fmt, variants, output):
    args = [cli, "pcb", "export", "pos", "--format", fmt, "--side", "front",
            "--exclude-dnp", "--exclude-bom"]
    for name in variants:
        args.extend(["--variant", name])
    if output:
        args.extend(["-o", output])
    env = os.environ.copy()
    env.pop("BLOOD_KICAD_BRIDGE", None)
    with tempfile.TemporaryDirectory() as tmp:
        run = subprocess.run([*args, board], env=env, cwd=tmp, capture_output=True)
        data = {}
        for f in Path(tmp).iterdir():
            if fmt == "gerber":
                data[f.name] = parse(f)
            else:
                data[f.name] = [line for line in f.read_text().splitlines()
                                if not line.startswith("### ")]
        return run.returncode, run.stderr, data


def main():
    native = Path(sys.argv[1]).resolve()
    qa = Path(sys.argv[2]).resolve() / "qa/data/pcbnew"
    count = 0
    for rel, variant in [("variant_test/variant_test", "Variant A"),
                         ("issue24735/issue24735", "var2")]:
        board = (qa / rel).with_suffix(".kicad_pcb")
        for fmt in ("csv", "ascii", "gerber"):
            for names, output in [([], ""), ([variant], ""), ([variant.swapcase()], ""),
                                  (["unknown"], ""), ([variant, "unknown"], ""),
                                  ([variant, "unknown"], "out-${VARIANT}.pos"),
                                  ([variant, "unknown"], "conflict.pos")]:
                args = board, fmt, names, output
                expected = export(ORACLE, *args)
                actual = export(native, *args)
                assert expected[0] == int(output == "conflict.pos"), (args, expected[:2])
                assert expected == actual, (args, expected[:2], actual[:2],
                                            expected[2].keys(), actual[2].keys())
                count += 1
    print(f"{count} placement variant comparisons passed")


if __name__ == "__main__":
    main()
