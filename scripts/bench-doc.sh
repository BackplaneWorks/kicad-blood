#!/usr/bin/env bash
# Wall clock through first emitted ready line, including fork/exec. Fresh
# processes, ordinary filesystem cache. Python is only the timing harness.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.blood/bin:$PATH"
mkdir -p .blood
blood build kicad_doc_probe.main -o .blood/doc-probe
if (($# == 0)); then
    base="$HOME/Documents/kicad-boards"
    set -- "$base"/Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler.kicad_pcb \
        "$base"/usb-test-board/usb-test-board.kicad_pcb \
        "$base"/MVAVE_FM1/boards/fm1_main/fm1_main.kicad_pcb
fi
python3 - "$@" <<'PY'
import os, select, statistics, subprocess, sys, time
runs = int(os.environ.get("RUNS", 5))
if runs < 1:
    raise SystemExit("RUNS must be positive")
def bench(label, args):
    samples = []
    expected = None
    for _ in range(runs):
        start = time.monotonic_ns()
        with subprocess.Popen(args, stdout=subprocess.PIPE) as proc:
            if not select.select([proc.stdout], [], [], 30)[0]:
                proc.kill()
                raise SystemExit(f"{label} failed to report readiness")
            line = proc.stdout.readline().strip()
            samples.append((time.monotonic_ns() - start) / 1e6)
            try:
                proc.communicate(timeout=30)
            except subprocess.TimeoutExpired:
                proc.kill()
                raise SystemExit(f"{label} failed to exit")
            if proc.returncode or not line or (expected is not None and line != expected):
                raise SystemExit(f"{label} failed or inconsistent result: {line!r}")
            expected = line
    print(f"{label} {expected.decode()} first={samples[0]:.3f} median={statistics.median(samples):.3f} max={max(samples):.3f} ms n={runs}")
probe = ".blood/doc-probe"
bench("probe startup", [probe, "--ready"])
# Version is only a CLI startup control, not an IPC or board-open comparison.
oracle = os.environ.get("KICAD_CLI", os.path.expanduser(
    "~/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli"))
if os.path.isfile(oracle):
    bench("oracle version", [oracle, "version"])
else:
    print("oracle version skipped: set KICAD_CLI", file=sys.stderr)
for path in sys.argv[1:]:
    bench(os.path.basename(path), [probe, "--open", path])
PY
