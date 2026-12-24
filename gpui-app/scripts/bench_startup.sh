#!/bin/sh
# Warm launch-to-first-frame on a private X display. One unmeasured launch
# populates a shared driver cache. No root access or system cache changes.
# usage: bench_startup.sh [RUNS] [FILE]
# env: as shots.sh. BENCH_SECONDS is the observation period per run (default 2).
# KB_PROFILE_GPU=1 also reports first complete canvas paint (CPU submission).
# SHOT_GPU=1 uses the machine's GPU driver. Default is lavapipe (CPU).
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
RUNS=${1:-10}
FILE=${2:-}
case "$RUNS" in *[!0-9]*|0*|'') echo "RUNS must be a positive integer" >&2; exit 2;; esac
DIR=$(mktemp -d)
trap 'rm -rf "$DIR"' EXIT
export SHOT_CACHE=${SHOT_CACHE:-"$DIR/cache"}
i=0
while [ "$i" -le "$RUNS" ]; do
    "$HERE/shots.sh" "$DIR/frame.png" "$FILE" "${BENCH_SECONDS:-2}" >"$DIR/$i.log" 2>&1 || {
        cat "$DIR/$i.log" >&2
        exit 1
    }
    i=$((i + 1))
done
python3 - "$DIR" "$RUNS" "$FILE" <<'PY'
import json
import math
import os
import re
from pathlib import Path
import statistics
import sys

root, count, document = sys.argv[1:]
required = {"window", "first_frame"}
if Path(document).suffix.lower() in (".kicad_pcb", ".kicad_sch"):
    required.add("launch_to_document")
    if "KB_PROFILE_GPU" in os.environ:
        required.add("first_paint_cpu")
samples = {}
for run in range(int(count) + 1):
    log = (Path(root) / f"{run}.log").read_text()
    times = {}
    for line in log.splitlines():
        if line.startswith('{"timing"'):
            record = json.loads(line)
            name, ms = record["timing"], record["ms"]
            if not math.isfinite(ms) or ms < 0 or name in times:
                sys.exit(f"Run {run}: invalid or repeated timing {name}\n{log}")
            times[name] = ms
        elif line.startswith("canvas frame ") and "first_paint_cpu" not in times:
            paint = re.search(r"complete=true paint=([0-9.]+)(s|ms|µs|ns) ", line)
            if paint:
                units = {"s": 1000, "ms": 1, "µs": 0.001, "ns": 0.000001}
                times["first_paint_cpu"] = float(paint[1]) * units[paint[2]]
    missing = required.difference(times)
    if missing:
        sys.exit(f"Run {run} missing {', '.join(sorted(missing))}. Check the input and increase BENCH_SECONDS.\n{log}")
    if run:
        for name, ms in times.items():
            samples.setdefault(name, []).append(ms)
for name, values in samples.items():
    p95 = sorted(values)[math.ceil(len(values) * 0.95) - 1]
    print(f"{name:18} n={len(values):<3} median {statistics.median(values):7.1f} ms"
          f"   p95 {p95:7.1f}   min {min(values):7.1f}   max {max(values):7.1f}")
PY
