"""Compare native Excellon, Gerber drill, tenting and report files line for line, excluding producer and timestamps."""
import difflib
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from compare_parity import BOARDS, ORACLE_CLI


SPAN_CASES = ("issue10697", "issue18142", "padstacks", "via_stacks")


def export(cli, board, options, dest):
    dest.mkdir()
    env = os.environ.copy()
    env.pop("BLOOD_KICAD_BRIDGE", None)
    report = [] if Path(board).stem in SPAN_CASES else ["--generate-report"]
    if "--excellon-separate-th" in options:
        report += ["--report-path", dest/"custom.rpt"]
    subprocess.run([cli, "pcb", "export", "drill", *options, *report, "-o", str(dest) + "/", board],
                   check=True, stdout=subprocess.DEVNULL, env=env)
    return {p.name: [line for line in p.read_bytes().splitlines(keepends=True)
                     if not line.startswith((b"; DRILL file ", b"; #@! TF.CreationDate,", b"Created on ",
                                             b"%TF.CreationDate,", b"G04 Created by "))]
            for p in dest.iterdir()}


def check(cli, board, options):
    with tempfile.TemporaryDirectory() as tmp:
        expected = export(ORACLE_CLI, board, options, Path(tmp)/"oracle")
        actual = export(cli, board, options, Path(tmp)/"native")
        assert expected and expected.keys() == actual.keys(), (expected.keys(), actual.keys())
        for name, lines in expected.items():
            if lines != actual[name]:
                diff = difflib.diff_bytes(difflib.unified_diff, lines, actual[name], n=1)
                print(name, options, b"".join(diff).decode()[:550])
                return False
    return True


if __name__ == "__main__":
    failures = 0
    for name, board, _ in BOARDS:
        passed = 0
        for units in ("mm", "in"):
            for zeros in ("decimal", "keep", "suppressleading", "suppresstrailing"):
                for split in (False, True):
                    args = ["--excellon-units", units, "--excellon-zeros-format", zeros]
                    if split:
                        args.extend(["--excellon-separate-th", "--drill-origin", "plot",
                                     "--excellon-mirror-y", "--excellon-oval-format", "route"])
                    if zeros == "keep" and split:
                        args.append("--excellon-min-header")
                    passed += check(sys.argv[1], board, args)
        for precision in ("5", "6"):
            for tent in (False, True):
                args = ["--format", "gerber", "--gerber-precision", precision]
                if tent:
                    args.extend(["--generate-tenting", "--drill-origin", "plot"])
                passed += check(sys.argv[1], board, args)
        print(name, passed, "/ 20")
        failures += 20 - passed
    fixtures = Path(__file__).resolve().parents[2]/".ref/Backplane_KiCad/qa/data/pcbnew"
    if not fixtures.exists():
        fixtures = Path(__file__).resolve().parents[4]/".ref/Backplane_KiCad/qa/data/pcbnew"
    for stem in SPAN_CASES:
        for fmt in ("excellon", "gerber"):
            ok = check(sys.argv[1], fixtures/f"{stem}.kicad_pcb", ["--format", fmt])
            print(stem, fmt, ok)
            failures += not ok
    sys.exit(bool(failures))
