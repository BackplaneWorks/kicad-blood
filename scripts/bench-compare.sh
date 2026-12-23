#!/usr/bin/env bash
# Wall-clock cold launch, parse, and export benchmark comparing kicad-blood vs kicad-cli 10.99.0-bp.17.4.
# Uses monotonic nanoseconds (no /tmp writes; scratch goes to $BP_TMP).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
KICAD_CLI="${KICAD_CLI:-/home/user/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli}"
BLOOD_CLI="${BLOOD_CLI:-$ROOT/target/blood-kicad-cli}"
ROUNDTRIP_BIN="${ROUNDTRIP_BIN:-$ROOT/target/kicad-roundtrip}"
BP_TMP="${BP_TMP:-$HOME/.cache/bp-tmp}"
OUT="$BP_TMP/bench-compare-$$"
RUNS="${RUNS:-5}"

mkdir -p "$OUT"
trap 'rm -rf "$OUT"' EXIT

QPP_PCB="/home/user/Documents/i2cjak/Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler.kicad_pcb"
FCC_PCB="/home/user/Documents/i2cjak/usb-test-board/usb-test-board.kicad_pcb"
FM1_PCB="/home/user/Documents/i2cjak/MVAVE_FM1/boards/fm1_main/fm1_main.kicad_pcb"

python3 - "$KICAD_CLI" "$BLOOD_CLI" "$ROUNDTRIP_BIN" "$OUT" "$RUNS" "$QPP_PCB" "$FCC_PCB" "$FM1_PCB" <<'PY'
import os, statistics, subprocess, sys, time

kicad_cli, blood_cli, roundtrip_bin, out_dir, runs_s, qpp, fcc, fm1 = sys.argv[1:]
runs = int(runs_s)

def bench(label, cmd):
    times = []
    for _ in range(runs):
        t0 = time.monotonic_ns()
        r = subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        dt_ms = (time.monotonic_ns() - t0) / 1e6
        if r.returncode != 0:
            return None
        times.append(dt_ms)
    return statistics.median(times), min(times), max(times)

def fmt(res):
    if res is None:
        return "FAIL"
    med, lo, hi = res
    return f"{med:7.2f} ms (min {lo:.2f}, max {hi:.2f})"

print(f"=== KiCad Blood vs kicad-cli Wall-Clock Benchmark (median of {runs} cold runs) ===")
print(f"Oracle: {kicad_cli}")
print(f"Blood CLI: {blood_cli} ({'present' if os.path.isfile(blood_cli) else 'not built yet'})")
print()

rows = []

# 1. Cold CLI startup (--version)
kc_ver = bench("kicad-cli --version", [kicad_cli, "--version"])
bc_ver = bench("blood-kicad-cli --version", [blood_cli, "--version"]) if os.path.isfile(blood_cli) else None
rows.append(("Cold CLI --version", kc_ver, bc_ver))

# 2. Cold board parse/roundtrip (if roundtrip binary exists)
for name, pcb in [("QPP (6-layer)", qpp), ("usb-test-board", fcc), ("MVAVE_FM1", fm1)]:
    if not os.path.isfile(pcb):
        continue
    if os.path.isfile(roundtrip_bin):
        rt = bench(f"roundtrip {name}", [roundtrip_bin, pcb])
        rows.append((f"Parse+roundtrip {name}", None, rt))

# 3. Export benchmarks (drill, pos, bom, gerbers)
for name, pcb in [("QPP", qpp), ("FCC", fcc), ("FM1", fm1)]:
    if not os.path.isfile(pcb):
        continue
    d_kc = os.path.join(out_dir, f"{name}_kc_drill")
    os.makedirs(d_kc, exist_ok=True)
    kc_drill = bench(f"kc drill {name}", [kicad_cli, "pcb", "export", "drill", "--output", d_kc + "/", pcb])
    bc_drill = None
    if os.path.isfile(blood_cli):
        d_bc = os.path.join(out_dir, f"{name}_bc_drill")
        os.makedirs(d_bc, exist_ok=True)
        bc_drill = bench(f"bc drill {name}", [blood_cli, "pcb", "export", "drill", "--output", d_bc + "/", pcb])
    rows.append((f"Export drill ({name})", kc_drill, bc_drill))

    kc_pos = bench(f"kc pos {name}", [kicad_cli, "pcb", "export", "pos", "--format", "csv", "--units", "mm", "--output", os.path.join(out_dir, f"{name}_kc.pos.csv"), pcb])
    bc_pos = bench(f"bc pos {name}", [blood_cli, "pcb", "export", "pos", "--format", "csv", "--units", "mm", "--output", os.path.join(out_dir, f"{name}_bc.pos.csv"), pcb]) if os.path.isfile(blood_cli) else None
    rows.append((f"Export pos CSV ({name})", kc_pos, bc_pos))

    kc_bom = bench(f"kc bom {name}", [kicad_cli, "pcb", "export", "bom", "--output", os.path.join(out_dir, f"{name}_kc.bom.csv"), pcb])
    bc_bom = bench(f"bc bom {name}", [blood_cli, "pcb", "export", "bom", "--output", os.path.join(out_dir, f"{name}_bc.bom.csv"), pcb]) if os.path.isfile(blood_cli) else None
    rows.append((f"Export BOM CSV ({name})", kc_bom, bc_bom))

print(f"{'Benchmark':<30} | {'kicad-cli 10.99.0-bp.17.4':<32} | {'kicad-blood':<32} | {'Speedup':<8}")
print("-" * 112)
for label, kc, bc in rows:
    kc_s = fmt(kc) if kc is not None else "n/a"
    bc_s = fmt(bc) if bc is not None else "pending"
    sp = f"{kc[0]/bc[0]:.1f}x" if (kc is not None and bc is not None and bc[0] > 0) else "-"
    print(f"{label:<30} | {kc_s:<32} | {bc_s:<32} | {sp:<8}")
PY
