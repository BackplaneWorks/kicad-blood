"""Compare IDF board and library records against KiCad, ignoring header time and row order.

For boards with STEP models, set KICAD10_3DMODEL_DIR to the same library as
the oracle and BACKPLANE_STEP2GLB to the model converter.

Usage: python3 test/parity/idf_diff.py BLOOD_CLI BOARD... [--units mm|mils] [--user-origin]
"""
import argparse
from collections import Counter
import os
from pathlib import Path
import shlex
import subprocess
import tempfile


def number(word):
    return round(float(word), 5)


def records(base):
    result = Counter()
    for suffix in (".emn", ".emp"):
        lines = iter(base.with_suffix(suffix).read_text().splitlines())
        for line in lines:
            if not line.startswith("."):
                continue
            rows = []
            for row in lines:
                if row == ".END_" + line[1:].split()[0]:
                    break
                if row.strip():
                    rows.append(shlex.split(row))
            else:
                raise ValueError(f"Unclosed {line}")
            if line == ".HEADER":
                if suffix == ".emn":
                    result["board", *rows[1]] += 1
            elif line == ".DRILLED_HOLES":
                for r in rows:
                    result["hole", *map(number, r[:3]), *r[3:]] += 1
            elif line == ".PLACEMENT":
                for i in range(0, len(rows), 2):
                    r = rows[i + 1]
                    result["place", *rows[i], *map(number, r[:4]), *r[4:]] += 1
            else:
                kind = (line, *rows[0])
                result[kind] += 1
                # Keep direction and sweep. Compare directed edges as a multiset
                # so rotating the start vertex does not count as a difference.
                previous = {}
                for loop, x, y, angle in rows[1:]:
                    point = (number(x), number(y))
                    if loop in previous:
                        result["edge", kind, loop == "0", previous[loop], point, number(angle)] += 1
                    previous[loop] = point
    return result


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("cli")
    parser.add_argument("boards", nargs="+", type=Path)
    parser.add_argument("--units", choices=["mm", "mils"], default="mm")
    parser.add_argument("--user-origin", action="store_true",
                        help="exercise user offsets and repeated output variable overrides")
    args = parser.parse_args()
    bad = 0
    for board in args.boards:
        with tempfile.TemporaryDirectory() as tmp:
            outputs = []
            for label, exe in (("oracle", os.environ.get("KICAD_ORACLE_CLI", "kicad-cli")),
                               ("blood", args.cli)):
                base = Path(tmp) / label
                options = ["--units", args.units]
                target = base.with_suffix(".out")
                if args.user_origin:
                    target = base / "${SUBDIR}" / "${PROJECTNAME}.out"
                    base = base / "export" / board.stem
                    options = ["--origin", "user", "--user-origin-x", "25400",
                               "--user-origin-y", "-50800", "-D", "SUBDIR=ignored",
                               "--define-var", "SUBDIR=export", *options]
                subprocess.run([exe, "pcb", "export", "idf", *options,
                                "-o", target, board], check=True,
                               env=dict(os.environ, BLOOD_KICAD_NO_BRIDGE="1",
                                        BLOOD_KICAD_BRIDGE="/nonexistent"),
                               stdout=subprocess.DEVNULL)
                outputs.append(records(base))
            want, got = outputs
            bad += want != got
            print(board.stem, "PASS" if want == got else "FAIL", want.total(), "records")
            for label, delta in (("missing", want - got), ("extra", got - want)):
                if delta:
                    print(label, Counter(k[0] for k in delta.elements()), next(iter(delta)))
    return int(bool(bad))


if __name__ == "__main__":
    raise SystemExit(main())
