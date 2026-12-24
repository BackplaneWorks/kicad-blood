"""Check stack moves with the KiCad DRC loader on Linux, without saving boards."""

import argparse
from collections import Counter
import json
import os
from pathlib import Path
import subprocess
import tempfile


def drc(cli, data):
    # DRC selects its loader by extension. Give the anonymous buffer a
    # typed alias for this invocation, isolated from project sidecars.
    with tempfile.TemporaryDirectory() as tmp, os.fdopen(os.memfd_create("stack"), "w+b") as buf:
        buf.write(data)
        buf.seek(0)
        alias = Path(tmp, "stack.kicad_pcb")
        alias.symlink_to(f"/proc/self/fd/{buf.fileno()}")
        report = Path(tmp, "report.json")
        subprocess.run([cli, "pcb", "drc", "--format", "json", "-o", report, alias],
                       check=True, stdout=subprocess.DEVNULL, pass_fds=(buf.fileno(),),
                       env=dict(os.environ, KICAD_CONFIG_HOME=tmp, LC_ALL="C"))
        return json.loads(report.read_bytes())


def findings(report, moved):
    rows = Counter()
    seen = set()
    for section in ("violations", "unconnected_items", "schematic_parity"):
        for row in report[section]:
            items = []
            for item in row["items"]:
                uid = item["uuid"]
                if row["type"] == "invalid_outline" and item["description"] == "PCB":
                    uid = "PCB"  # The board itself gets a fresh UUID on load.
                x, y = (round(item["pos"][axis] * 1_000_000) for axis in ("x", "y"))
                if uid in moved:
                    seen.add(uid)
                    x -= 100000
                    y += 50000
                items.append((uid, x, y))
            rows[section, row["type"], row["severity"], row.get("layer"),
                 row.get("excluded", False), tuple(sorted(items))] += 1
    if moved - seen:
        raise ValueError(f"DRC did not expose moved vias {moved - seen}")
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("probe")
    parser.add_argument("fixtures", type=Path, help="KiCad qa/data/pcbnew/drc_via_stack")
    parser.add_argument("--cli", default="kicad-cli")
    args = parser.parse_args()
    edits = subprocess.check_output([args.probe, args.fixtures, "--edits"], text=True)
    baseline = {}
    seeds = set()
    positions = 0
    for line in edits.splitlines():
        name, seed, ids, text = line.split("\t", 3)
        if name not in baseline:
            board = args.fixtures / (name + ".kicad_pcb")
            baseline[name] = findings(drc(args.cli, board.read_bytes()), set())
        moved = set(json.loads(ids))
        if seed not in moved or len(moved) < 2 or (name, seed) in seeds:
            raise ValueError(f"invalid stack selection {name} {seed}")
        seeds.add((name, seed))
        actual = findings(drc(args.cli, json.loads(text).encode()), moved)
        expected = baseline[name]
        if actual != expected:
            raise ValueError(f"{name} {seed} missing {expected-actual}, extra {actual-expected}")
        positions += len(moved)
    if (len(baseline), len(seeds), positions) != (6, 15, 33):
        raise ValueError("expected 15 edits and 33 via positions across six boards")
    print(f"{len(seeds)} edits matched, {positions} moved via positions verified")


if __name__ == "__main__":
    main()
