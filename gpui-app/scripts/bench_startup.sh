#!/bin/sh
# Launch-to-first-frame of the real binary, N times, on a private X display. Reports median and worst of each timing the app prints.
# usage: bench_startup.sh [RUNS] [FILE]
# env: as shots.sh (SHOT_CACHE for relaunches), BENCH_SECONDS per run (1.2). SHOT_GPU=1 measures the machine's GPU driver; the default is lavapipe, a CPU rasteriser.
# These are warm-page-cache figures: a true cold start needs /proc/sys/vm/drop_caches, which needs root.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd); RUNS=${1:-10}; FILE=${2:-}
LOG=$(mktemp); trap 'rm -f "$LOG" "$LOG.png"' EXIT INT TERM
i=0; while [ $i -lt "$RUNS" ]; do "$HERE/shots.sh" "$LOG.png" "$FILE" "${BENCH_SECONDS:-1.2}" >>"$LOG" 2>&1 || { cat "$LOG"; exit 1; }; i=$((i + 1)); done
python3 - "$LOG" <<'P'
import json, statistics, sys
t = {}
for line in open(sys.argv[1]):
    if line.startswith('{"timing"'):
        d = json.loads(line); t.setdefault(d["timing"], []).append(d["ms"])
for k, v in t.items():
    print(f"{k:14} n={len(v):<3} median {statistics.median(v):7.1f} ms   min {min(v):7.1f}   max {max(v):7.1f}")
P
