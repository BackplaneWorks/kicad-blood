#!/usr/bin/env bash
# Wall-clock cold launch, IPC startup, and export benchmark comparing kicad-blood vs kicad-cli 10.99.0-bp.17.4.
# Uses monotonic nanoseconds (no /tmp writes; scratch goes to $BP_TMP).
#
# Environment variables:
#   KICAD_CLI     path to oracle kicad-cli (default: 10.99.0-bp.17.4)
#   BLOOD_CLI     path to blood-kicad-cli (auto-built in scratch if unset/missing)
#   BLOOD_IPC     path to kicad-blood-ipc (auto-built in scratch if unset/missing)
#   ROUNDTRIP_BIN optional path to kicad-roundtrip binary
#   RUNS          number of cold runs per benchmark (default: 5)
#   CHECK_BUDGET  if 1, exit non-zero if CLI --version >= 1.0 ms or IPC first-reply >= 2.0 ms (default: 0)
#   MARKDOWN      if 1 (or pass --markdown), print a GitHub-flavored Markdown table
set -euo pipefail

MARKDOWN="${MARKDOWN:-0}"
for arg in "$@"; do
    case "$arg" in
        --markdown) MARKDOWN=1 ;;
    esac
done

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export PATH="$HOME/.blood/bin:$PATH"
KICAD_CLI="${KICAD_CLI:-/home/user/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli}"
BLOOD_CLI="${BLOOD_CLI:-}"
BLOOD_IPC="${BLOOD_IPC:-}"
ROUNDTRIP_BIN="${ROUNDTRIP_BIN:-$ROOT/target/kicad-roundtrip}"
BP_TMP="${BP_TMP:-$HOME/.cache/bp-tmp}"
RUNS="${RUNS:-5}"
CHECK_BUDGET="${CHECK_BUDGET:-0}"

mkdir -p "$BP_TMP"
OUT="$(mktemp -d "$BP_TMP/bench-compare-XXXXXX")"
trap 'rm -rf "$OUT"' EXIT

if [ -z "$BLOOD_CLI" ] || [ ! -f "$BLOOD_CLI" ]; then
    BLOOD_CLI="$OUT/blood-kicad-cli"
    (cd "$ROOT" && blood --db "$OUT/db-cli" build kicad_cli.main.main --release -o "$BLOOD_CLI" >/dev/null)
fi

if [ -z "$BLOOD_IPC" ] || [ ! -f "$BLOOD_IPC" ]; then
    BLOOD_IPC="$OUT/kicad-blood-ipc"
    (cd "$ROOT" && blood --db "$OUT/db-ipc" build kicad_ipc_server.main.main --release -o "$BLOOD_IPC" >/dev/null)
fi

BOARD_BASE="${KICAD_TEST_PROJECTS:-/home/user/Documents/i2cjak}"
QPP_PCB="$BOARD_BASE/Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler.kicad_pcb"
QPP_SCH="$BOARD_BASE/Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler.kicad_sch"
FCC_PCB="$BOARD_BASE/usb-test-board/usb-test-board.kicad_pcb"
FCC_SCH="$BOARD_BASE/usb-test-board/usb-test-board.kicad_sch"
FM1_PCB="$BOARD_BASE/MVAVE_FM1/boards/fm1_main/fm1_main.kicad_pcb"
FM1_SCH="$BOARD_BASE/MVAVE_FM1/boards/fm1_main/fm1_main.kicad_sch"

python3 - "$KICAD_CLI" "$BLOOD_CLI" "$BLOOD_IPC" "$ROUNDTRIP_BIN" "$OUT" "$RUNS" "$CHECK_BUDGET" "$MARKDOWN" \
    "$QPP_PCB" "$QPP_SCH" "$FCC_PCB" "$FCC_SCH" "$FM1_PCB" "$FM1_SCH" <<'PY'
import os, socket, statistics, struct, subprocess, sys, time

(
    kicad_cli, blood_cli, blood_ipc, roundtrip_bin, out_dir,
    runs_s, check_budget_s, markdown_s,
    qpp_pcb, qpp_sch, fcc_pcb, fcc_sch, fm1_pcb, fm1_sch,
) = sys.argv[1:]
runs = int(runs_s)
check_budget = check_budget_s == "1"
markdown = markdown_s == "1"


def varint(n):
    out = bytearray()
    while n > 127:
        out.append((n & 127) | 128)
        n >>= 7
    out.append(n)
    return bytes(out)


def ld(field, data):
    if isinstance(data, str):
        data = data.encode()
    return varint((field << 3) | 2) + varint(len(data)) + data


def recv_exact(sock, n):
    buf = bytearray()
    while len(buf) < n:
        chunk = sock.recv(n - len(buf))
        if not chunk:
            raise EOFError("socket closed")
        buf += chunk
    return bytes(buf)


def bench(cmd, n=None):
    count = runs if n is None else n
    times = []
    for _ in range(count):
        t0 = time.monotonic_ns()
        r = subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        dt_ms = (time.monotonic_ns() - t0) / 1e6
        if r.returncode != 0:
            return None
        times.append(dt_ms)
    return statistics.median(times), min(times), max(times)


def bench_optional(kc_cmd, bc_cmd):
    """Run bc_cmd first; only benchmark kc_cmd if Blood CLI supports the command."""
    bc = bench(bc_cmd)
    if bc is None:
        return None
    kc = bench(kc_cmd)
    return kc, bc


def bench_ipc_first_reply(argv, tag):
    """Measure process spawn -> Unix socket connect -> NNG SP handshake -> GetVersion reply."""
    head = ld(1, b"") + ld(2, b"bench")
    req_body = ld(1, head) + ld(2, ld(1, "type.googleapis.com/kiapi.common.commands.GetVersion"))
    req_frame = b"\x01" + struct.pack(">QI", len(req_body) + 4, 0x80000001) + req_body
    shut_body = ld(1, head) + ld(2, ld(1, "type.googleapis.com/kiapi.backplane.Shutdown"))
    shut_frame = b"\x01" + struct.pack(">QI", len(shut_body) + 4, 0x80000002) + shut_body

    times = []
    for i in range(runs):
        sock_path = os.path.join(out_dir, f"ipc-{tag}-{i}.sock")
        if os.path.exists(sock_path):
            os.unlink(sock_path)
        t0 = time.monotonic_ns()
        proc = subprocess.Popen(
            argv + ["--socket", sock_path, "--parent-pid", str(os.getpid())],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        s = None
        try:
            deadline = time.monotonic() + 10.0
            while True:
                try:
                    s = socket.socket(socket.AF_UNIX)
                    s.connect(sock_path)
                    break
                except OSError:
                    if s is not None:
                        s.close()
                        s = None
                    if proc.poll() is not None or time.monotonic() > deadline:
                        return None
                    time.sleep(0.0001)
            s.settimeout(10.0)
            s.sendall(b"\x00SP\x00\x00\x30\x00\x00")
            if recv_exact(s, 8) != b"\x00SP\x00\x00\x31\x00\x00":
                return None
            s.sendall(req_frame)
            hdr = recv_exact(s, 9)
            if hdr[0] != 1:
                return None
            plen = struct.unpack(">Q", hdr[1:])[0]
            _ = recv_exact(s, plen)
            dt_ms = (time.monotonic_ns() - t0) / 1e6
            times.append(dt_ms)
            try:
                s.sendall(shut_frame)
                _ = recv_exact(s, 9)
            except OSError:
                pass
        finally:
            if s is not None:
                s.close()
            try:
                proc.wait(timeout=3.0)
            except subprocess.TimeoutExpired:
                proc.terminate()
                try:
                    proc.wait(timeout=2.0)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()
            if os.path.exists(sock_path):
                try:
                    os.unlink(sock_path)
                except OSError:
                    pass
    return statistics.median(times), min(times), max(times)


def fmt(res):
    if res is None:
        return "n/a"
    med, lo, hi = res
    return f"{med:7.2f} ms (min {lo:.2f}, max {hi:.2f})"


rows = []
budget_failures = []

# 1. Cold CLI startup (--version)
kc_ver = bench([kicad_cli, "--version"])
bc_ver = bench([blood_cli, "--version"], n=max(runs, 5))
rows.append(("Cold CLI --version", kc_ver, bc_ver))
if bc_ver is None or bc_ver[0] >= 1.0:
    budget_failures.append(f"blood-kicad-cli --version median {bc_ver[0]:.2f} ms >= 1.00 ms" if bc_ver else "blood-kicad-cli --version FAILED")

# 2. IPC --describe manifest (when supported)
opt_desc = bench_optional([kicad_cli, "api-server", "--describe"], [blood_ipc, "--describe"])
if opt_desc is not None:
    rows.append(("IPC --describe manifest", opt_desc[0], opt_desc[1]))

# 3. Cold IPC server start -> first reply (GetVersion)
kc_ipc = bench_ipc_first_reply([kicad_cli, "api-server"], "kc")
bc_ipc = bench_ipc_first_reply([blood_ipc], "bc")
rows.append(("IPC start -> first reply", kc_ipc, bc_ipc))
if bc_ipc is None or bc_ipc[0] >= 2.0:
    budget_failures.append(f"kicad-blood-ipc start->first-reply median {bc_ipc[0]:.2f} ms >= 2.00 ms" if bc_ipc else "kicad-blood-ipc FAILED")

# 4. Cold board parse/roundtrip (if roundtrip binary exists)
boards = [("QPP", qpp_pcb, qpp_sch), ("FCC", fcc_pcb, fcc_sch), ("FM1", fm1_pcb, fm1_sch)]
for name, pcb, _ in boards:
    if os.path.isfile(pcb) and os.path.isfile(roundtrip_bin):
        rt = bench([roundtrip_bin, pcb])
        rows.append((f"Parse+roundtrip ({name})", None, rt))

# 5. Export benchmarks across real boards
for name, pcb, sch in boards:
    if not os.path.isfile(pcb):
        continue

    d_kc_g = os.path.join(out_dir, f"{name}_kc_gbr")
    d_bc_g = os.path.join(out_dir, f"{name}_bc_gbr")
    os.makedirs(d_kc_g, exist_ok=True)
    os.makedirs(d_bc_g, exist_ok=True)
    rows.append((
        f"Export gerbers ({name})",
        bench([kicad_cli, "pcb", "export", "gerbers", "-l", "F.Cu,B.Cu,Edge.Cuts", "-o", d_kc_g + "/", pcb]),
        bench([blood_cli, "pcb", "export", "gerbers", "-l", "F.Cu,B.Cu,Edge.Cuts", "-o", d_bc_g, pcb]),
    ))

    d_kc_d = os.path.join(out_dir, f"{name}_kc_drill")
    d_bc_d = os.path.join(out_dir, f"{name}_bc_drill")
    os.makedirs(d_kc_d, exist_ok=True)
    os.makedirs(d_bc_d, exist_ok=True)
    rows.append((
        f"Export drill ({name})",
        bench([kicad_cli, "pcb", "export", "drill", "--output", d_kc_d + "/", pcb]),
        bench([blood_cli, "pcb", "export", "drill", "--output", d_bc_d, pcb]),
    ))

    rows.append((
        f"Export pos CSV ({name})",
        bench([kicad_cli, "pcb", "export", "pos", "--format", "csv", "--units", "mm", "--output", os.path.join(out_dir, f"{name}_kc.pos.csv"), pcb]),
        bench([blood_cli, "pcb", "export", "pos", "--format", "csv", "--units", "mm", "--output", os.path.join(out_dir, f"{name}_bc.pos.csv"), pcb]),
    ))

    rows.append((
        f"Export BOM CSV ({name})",
        bench([kicad_cli, "pcb", "export", "bom", "--output", os.path.join(out_dir, f"{name}_kc.bom.csv"), pcb]),
        bench([blood_cli, "pcb", "export", "bom", "--output", os.path.join(out_dir, f"{name}_bc.bom.csv"), pcb]),
    ))

    rows.append((
        f"Export DXF ({name})",
        bench([kicad_cli, "pcb", "export", "dxf", "--mode-single", "-l", "Edge.Cuts", "-o", os.path.join(out_dir, f"{name}_kc.dxf"), pcb]),
        bench([blood_cli, "pcb", "export", "dxf", "--mode-single", "-l", "Edge.Cuts", "-o", os.path.join(out_dir, f"{name}_bc.dxf"), pcb]),
    ))

    rows.append((
        f"Export SVG ({name})",
        bench([kicad_cli, "pcb", "export", "svg", "-l", "F.Cu,Edge.Cuts", "-o", os.path.join(out_dir, f"{name}_kc.svg"), pcb]),
        bench([blood_cli, "pcb", "export", "svg", "-l", "F.Cu,Edge.Cuts", "-o", os.path.join(out_dir, f"{name}_bc.svg"), pcb]),
    ))

    rows.append((
        f"Export PDF ({name})",
        bench([kicad_cli, "pcb", "export", "pdf", "-l", "F.Cu,Edge.Cuts", "-o", os.path.join(out_dir, f"{name}_kc.pdf"), pcb]),
        bench([blood_cli, "pcb", "export", "pdf", "-l", "F.Cu,Edge.Cuts", "-o", os.path.join(out_dir, f"{name}_bc.pdf"), pcb]),
    ))

    rows.append((
        f"Export STEP ({name})",
        bench([kicad_cli, "pcb", "export", "step", "--board-only", "-o", os.path.join(out_dir, f"{name}_kc.step"), pcb]),
        bench([blood_cli, "pcb", "export", "step", "--board-only", "-o", os.path.join(out_dir, f"{name}_bc.step"), pcb]),
    ))

    # Optional extended exporters (auto-included once blood-kicad-cli implements them)
    for ext_label, kc_cmd, bc_cmd in [
        (f"Export copper-json ({name})",
         [kicad_cli, "pcb", "export", "copper-json", "-o", os.path.join(out_dir, f"{name}_kc.copper.json"), pcb],
         [blood_cli, "pcb", "export", "copper-json", "-o", os.path.join(out_dir, f"{name}_bc.copper.json"), pcb]),
        (f"Export IPC-2581 ({name})",
         [kicad_cli, "pcb", "export", "ipc2581", "-o", os.path.join(out_dir, f"{name}_kc.xml"), pcb],
         [blood_cli, "pcb", "export", "ipc2581", "-o", os.path.join(out_dir, f"{name}_bc.xml"), pcb]),
        (f"Export IPC-D-356 ({name})",
         [kicad_cli, "pcb", "export", "ipcd356", "-o", os.path.join(out_dir, f"{name}_kc.d356"), pcb],
         [blood_cli, "pcb", "export", "ipcd356", "-o", os.path.join(out_dir, f"{name}_bc.d356"), pcb]),
    ]:
        opt = bench_optional(kc_cmd, bc_cmd)
        if opt is not None:
            rows.append((ext_label, opt[0], opt[1]))

    if os.path.isfile(sch):
        opt_net = bench_optional(
            [kicad_cli, "sch", "export", "netlist", "--format", "kicadsexpr", "-o", os.path.join(out_dir, f"{name}_kc.net"), sch],
            [blood_cli, "sch", "export", "netlist", "--format", "kicadsexpr", "-o", os.path.join(out_dir, f"{name}_bc.net"), sch],
        )
        if opt_net is not None:
            rows.append((f"Export sch netlist ({name})", opt_net[0], opt_net[1]))

if markdown:
    print(f"| Benchmark (median of {runs} cold runs) | `kicad-cli 10.99.0-bp.17.4` | `kicad-blood` | Speedup |")
    print("| --- | ---: | ---: | ---: |")
    for label, kc, bc in rows:
        kc_s = f"{kc[0]:.2f} ms" if kc is not None else "n/a"
        bc_s = f"{bc[0]:.2f} ms" if bc is not None else "n/a"
        sp = f"{kc[0]/bc[0]:.1f}×" if (kc is not None and bc is not None and bc[0] > 0) else "—"
        print(f"| {label} | {kc_s} | {bc_s} | {sp} |")
else:
    print(f"=== KiCad Blood vs kicad-cli Wall-Clock Benchmark (median of {runs} cold runs) ===")
    print(f"Oracle CLI : {kicad_cli}")
    print(f"Blood CLI  : {blood_cli}")
    print(f"Blood IPC  : {blood_ipc}")
    print()
    print(f"{'Benchmark':<28} | {'kicad-cli 10.99.0-bp.17.4':<32} | {'kicad-blood':<32} | {'Speedup':<8}")
    print("-" * 110)
    for label, kc, bc in rows:
        kc_s = fmt(kc)
        bc_s = fmt(bc)
        sp = f"{kc[0]/bc[0]:.1f}x" if (kc is not None and bc is not None and bc[0] > 0) else "-"
        print(f"{label:<28} | {kc_s:<32} | {bc_s:<32} | {sp:<8}")

if budget_failures:
    print("\nLatency budget notes:", file=sys.stderr if markdown else sys.stdout)
    for msg in budget_failures:
        print(f"  WARN: {msg}", file=sys.stderr if markdown else sys.stdout)
    if check_budget:
        sys.exit(1)
PY
