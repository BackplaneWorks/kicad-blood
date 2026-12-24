"""Compare English mm DRC item labels and positions to live KiCad.

Build with blood build router_probe.drc_item.main -o PROBE.
Usage: python3 drc_items.py PROBE KICAD_CLI BOARD... [--schematic-parity]
Only participants listed by KiCad are checked. This does not test which
violations Blood emits, their marker coordinates, or CLI serialization.
"""

import argparse
from collections import Counter
import json
import os
from pathlib import Path
import subprocess
import tempfile


def compare(probe, cli, board, extra):
    data = subprocess.check_output([probe, board], text=True)
    by_id = {}
    for line in data.split("\n"):
        if not line:
            continue
        uid, x, y, description = line.split("\t", 3)
        by_id[uid] = (json.loads(description), int(x), int(y))

    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp) / "report.json"
        subprocess.run([cli, "pcb", "drc", "--format", "json", "--units", "mm",
                        "--severity-all", "--all-track-errors", *extra, "-o", out, board],
                       check=True, stdout=subprocess.DEVNULL,
                       env=dict(os.environ, KICAD_CONFIG_HOME=tmp, LC_ALL="C"))
        report = json.loads(out.read_bytes())

    counts = Counter()
    for section in ("violations", "unconnected_items", "schematic_parity"):
        for finding in report[section]:
            for item in finding["items"]:
                uid = item["uuid"]
                # KiCad generates the board UUID anew each time it opens.
                if finding["type"] == "invalid_outline" and item["description"] == "PCB":
                    uid = "PCB"
                want = (item["description"], *(round(item["pos"][k] * 1_000_000) for k in ("x", "y")))
                got = by_id.get(uid)
                counts[section] += 1
                if got == want:
                    continue
                counts["different"] += 1
                if counts["different"] <= 5:
                    print(f"{board.name} {finding['type']} {uid}: expected {want!r}, got {got!r}")
    return counts


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("probe")
    parser.add_argument("cli")
    parser.add_argument("boards", nargs="+", type=Path)
    parser.add_argument("--schematic-parity", action="store_true")
    args = parser.parse_args()
    extra = ["--schematic-parity"] if args.schematic_parity else []
    total = Counter()
    for board in args.boards:
        counts = compare(args.probe, args.cli, board, extra)
        print(board.name, dict(counts))
        total.update(counts)
    print("Total participants", dict(total))
    return int(total["different"] != 0)


if __name__ == "__main__":
    raise SystemExit(main())
