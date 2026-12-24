#!/usr/bin/env python3
"""Differential parity & performance harness: blood-kicad-cli vs live kicad-cli 10.99.0-bp.17.4."""

import csv
import json
import os
import re
import statistics
import subprocess
import sys
import tempfile
import time
import xml.etree.ElementTree as ET
from pathlib import Path

ORACLE_CLI = os.environ.get(
    "KICAD_ORACLE_CLI",
    "/home/user/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli",
)

BOARDS = [
    (
        "quad_power_profiler",
        "/home/user/Documents/i2cjak/Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler.kicad_pcb",
        "/home/user/Documents/i2cjak/Quad_Power_Profiler/boards/quad_power_profiler/quad_power_profiler.kicad_sch",
    ),
    (
        "usb-test-board",
        "/home/user/Documents/i2cjak/usb-test-board/usb-test-board.kicad_pcb",
        "/home/user/Documents/i2cjak/usb-test-board/usb-test-board.kicad_sch",
    ),
    (
        "fm1_main",
        "/home/user/Documents/i2cjak/MVAVE_FM1/boards/fm1_main/fm1_main.kicad_pcb",
        "/home/user/Documents/i2cjak/MVAVE_FM1/boards/fm1_main/fm1_main.kicad_sch",
    ),
]


def run_timed(cmd):
    t0 = time.monotonic()
    res = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    dt_ms = (time.monotonic() - t0) * 1000.0
    if res.returncode != 0:
        raise RuntimeError(f"command failed ({res.returncode}): {' '.join(cmd)}\n{res.stderr}")
    return dt_ms, res.stdout, res.stderr


def parse_gerber_bbox_mm(path: Path):
    xs, ys = [], []
    rx = re.compile(r"X(-?\d+)Y(-?\d+)D0[123]\*")
    for line in path.read_text(errors="replace").splitlines():
        m = rx.search(line)
        if m:
            xs.append(int(m.group(1)) / 1e6)
            ys.append(int(m.group(2)) / 1e6)
    if not xs:
        return None
    return (min(xs), min(ys), max(xs), max(ys))


def parse_excellon_stats(path: Path):
    tools = set()
    hits = 0
    for line in path.read_text(errors="replace").splitlines():
        s = line.strip()
        if re.match(r"^T\d+C", s):
            tools.add(s.split("C")[0])
        elif re.match(r"^X-?\d", s):
            hits += 1
    return len(tools), hits


def parse_pos_csv(path: Path):
    rows = {}
    with path.open(newline="", errors="replace") as f:
        reader = csv.DictReader(f)
        for row in reader:
            ref = (row.get("Ref") or "").strip()
            if not ref:
                continue
            rows[ref] = (
                float(row.get("PosX", 0.0)),
                float(row.get("PosY", 0.0)),
                (row.get("Side") or "").strip(),
            )
    return rows


def main():
    if len(sys.argv) < 2:
        print("usage: compare_parity.py <path/to/blood-kicad-cli>", file=sys.stderr)
        sys.exit(2)

    blood_cli = sys.argv[1]
    if not os.path.isfile(blood_cli):
        print(f"error: blood-kicad-cli not found at {blood_cli}", file=sys.stderr)
        sys.exit(2)
    if not os.path.isfile(ORACLE_CLI):
        print(f"error: oracle kicad-cli not found at {ORACLE_CLI}", file=sys.stderr)
        sys.exit(2)

    bp_tmp = os.environ.get("BP_TMP") or os.environ.get("TMPDIR") or str(Path.home() / ".cache" / "bp-tmp")
    os.makedirs(bp_tmp, exist_ok=True)

    failures = []

    # New process on each invocation. Keep the first run and every outlier.
    # Spread samples across the oracle launches to expose scheduling jitter.
    blood_times, oracle_times = [], []
    control_times = []
    for _ in range(5):
        elapsed, version, _ = run_timed([ORACLE_CLI, "--version"])
        oracle_times.append(elapsed)
        for _ in range(21):
            elapsed, actual, _ = run_timed([blood_cli, "--version"])
            blood_times.append(elapsed)
            if actual != version:
                raise RuntimeError(f"--version returned {actual!r}, expected {version!r}")
            if os.path.isfile("/usr/bin/true"):
                control_times.append(run_timed(["/usr/bin/true"])[0])

    b_med = statistics.median(blood_times)
    o_med = statistics.median(oracle_times)
    p95 = sorted(blood_times)[len(blood_times) * 95 // 100]
    print("=== Startup Latency (wall time, new processes) ===")
    print(f"  blood-kicad-cli --version : {b_med:.3f} ms median of {len(blood_times)} "
          f"(budget < 1 ms), p95 {p95:.3f} ms, max {max(blood_times):.3f} ms")
    print(f"  kicad-cli --version       : {o_med:.3f} ms median of {len(oracle_times)}")
    if control_times:
        print(f"  /usr/bin/true control     : {statistics.median(control_times):.3f} ms median "
              "(diagnostic only, no subtraction)")
    if b_med >= 1.0:
        failures.append(f"startup latency median {b_med:.3f} ms >= 1 ms budget")

    with tempfile.TemporaryDirectory(prefix="parity-", dir=bp_tmp) as tmp:
        root = Path(tmp)
        for name, pcb_path, sch_path in BOARDS:
            if not os.path.isfile(pcb_path):
                print(f"SKIP {name}: missing {pcb_path}")
                continue
            print(f"\n=== Board: {name} ===")
            bdir = root / name / "blood"
            odir = root / name / "oracle"
            (bdir / "gerbers").mkdir(parents=True, exist_ok=True)
            (odir / "gerbers").mkdir(parents=True, exist_ok=True)
            (bdir / "drill").mkdir(parents=True, exist_ok=True)
            (odir / "drill").mkdir(parents=True, exist_ok=True)

            # 2. Gerbers (F.Cu, B.Cu, Edge.Cuts)
            bt_g, _, _ = run_timed([blood_cli, "pcb", "export", "gerbers", "-o", str(bdir / "gerbers"), "-l", "F.Cu,B.Cu,Edge.Cuts", pcb_path])
            ot_g, _, _ = run_timed([ORACLE_CLI, "pcb", "export", "gerbers", "-o", str(odir / "gerbers") + "/", "-l", "F.Cu,B.Cu,Edge.Cuts", pcb_path])
            print(f"  gerbers : blood={bt_g:6.1f}ms  oracle={ot_g:6.1f}ms  ({ot_g / max(bt_g, 0.1):.1f}x)")

            b_edge = bdir / "gerbers" / f"{name}-Edge_Cuts.gm1"
            o_edge = odir / "gerbers" / f"{name}-Edge_Cuts.gm1"
            b_txt = b_edge.read_text(errors="replace")
            if "%FSLAX46Y46*%" not in b_txt or "M02*" not in b_txt:
                failures.append(f"{name}: invalid Gerber header/footer in {b_edge.name}")
            b_bb = parse_gerber_bbox_mm(b_edge)
            o_bb = parse_gerber_bbox_mm(o_edge)
            if b_bb and o_bb:
                max_diff = max(abs(a - b) for a, b in zip(b_bb, o_bb))
                print(f"    Edge.Cuts bbox diff: {max_diff:.4f} mm (blood={tuple(round(v, 2) for v in b_bb)}, oracle={tuple(round(v, 2) for v in o_bb)})")
                if max_diff > 0.5:
                    failures.append(f"{name}: Edge.Cuts Gerber bbox diff {max_diff:.4f}mm > 0.5mm")

            b_job = json.loads((bdir / "gerbers" / f"{name}-job.gbrjob").read_text())
            o_job = json.loads((odir / "gerbers" / f"{name}-job.gbrjob").read_text())
            b_ln = b_job["GeneralSpecs"]["LayerNumber"]
            o_ln = o_job["GeneralSpecs"]["LayerNumber"]
            if b_ln != o_ln:
                failures.append(f"{name}: gbrjob LayerNumber blood={b_ln} != oracle={o_ln}")
            print(f"    gbrjob  : LayerNumber={b_ln} (oracle={o_ln}), Size=({b_job['GeneralSpecs']['Size']['X']}, {b_job['GeneralSpecs']['Size']['Y']})")

            # 3. Excellon Drill
            bt_d, _, _ = run_timed([blood_cli, "pcb", "export", "drill", "-o", str(bdir / "drill"), pcb_path])
            ot_d, _, _ = run_timed([ORACLE_CLI, "pcb", "export", "drill", "-o", str(odir / "drill") + "/", pcb_path])
            b_tools, b_hits = parse_excellon_stats(bdir / "drill" / f"{name}.drl")
            o_tools, o_hits = parse_excellon_stats(odir / "drill" / f"{name}.drl")
            print(f"  drill   : blood={bt_d:6.1f}ms  oracle={ot_d:6.1f}ms  holes: blood={b_hits} (T={b_tools}), oracle={o_hits} (T={o_tools})")
            if o_hits > 0 and abs(b_hits - o_hits) > max(2, int(o_hits * 0.05)):
                failures.append(f"{name}: drill hole count mismatch blood={b_hits} vs oracle={o_hits}")

            # 4. POS / CPL
            bt_p, _, _ = run_timed([blood_cli, "pcb", "export", "pos", "-o", str(bdir / "pos.csv"), "--format", "csv", "--units", "mm", pcb_path])
            ot_p, _, _ = run_timed([ORACLE_CLI, "pcb", "export", "pos", "-o", str(odir / "pos.csv"), "--format", "csv", "--units", "mm", pcb_path])
            b_pos = parse_pos_csv(bdir / "pos.csv")
            o_pos = parse_pos_csv(odir / "pos.csv")
            shared = set(b_pos.keys()) & set(o_pos.keys())
            max_xy_err = 0.0
            for ref in shared:
                dx = abs(b_pos[ref][0] - o_pos[ref][0])
                dy = abs(b_pos[ref][1] - o_pos[ref][1])
                if max(dx, dy) > max_xy_err:
                    max_xy_err = max(dx, dy)
            print(f"  pos     : blood={bt_p:6.1f}ms  oracle={ot_p:6.1f}ms  rows: blood={len(b_pos)}, oracle={len(o_pos)}, shared={len(shared)}, max_xy_err={max_xy_err:.4f}mm")
            if len(o_pos) > 0 and len(shared) < int(len(o_pos) * 0.9):
                failures.append(f"{name}: POS ref overlap too low ({len(shared)}/{len(o_pos)})")
            if max_xy_err > 0.05:
                failures.append(f"{name}: POS max coordinate diff {max_xy_err:.4f}mm > 0.05mm")

            # 5. SVG, DXF, PDF
            bt_s, _, _ = run_timed([blood_cli, "pcb", "export", "svg", "-o", str(bdir / "out.svg"), "-l", "F.Cu,Edge.Cuts", pcb_path])
            ot_s, _, _ = run_timed([ORACLE_CLI, "pcb", "export", "svg", "-o", str(odir / "out.svg"), "-l", "F.Cu,Edge.Cuts", pcb_path])
            svg_txt = (bdir / "out.svg").read_text()
            if "<svg " not in svg_txt or "</svg>" not in svg_txt:
                failures.append(f"{name}: invalid SVG output")
            print(f"  svg     : blood={bt_s:6.1f}ms  oracle={ot_s:6.1f}ms  size={len(svg_txt)}B")

            bt_x, _, _ = run_timed([blood_cli, "pcb", "export", "dxf", "-o", str(bdir / "out.dxf"), "-l", "Edge.Cuts", pcb_path])
            ot_x, _, _ = run_timed([ORACLE_CLI, "pcb", "export", "dxf", "-o", str(odir / "out.dxf"), "-l", "Edge.Cuts", pcb_path])
            dxf_txt = (bdir / "out.dxf").read_text()
            if "ENTITIES" not in dxf_txt or "EOF" not in dxf_txt:
                failures.append(f"{name}: invalid DXF output")
            print(f"  dxf     : blood={bt_x:6.1f}ms  oracle={ot_x:6.1f}ms  size={len(dxf_txt)}B")

            bt_f, _, _ = run_timed([blood_cli, "pcb", "export", "pdf", "-o", str(bdir / "out.pdf"), "-l", "F.Cu,Edge.Cuts", pcb_path])
            ot_f, _, _ = run_timed([ORACLE_CLI, "pcb", "export", "pdf", "-o", str(odir / "out.pdf"), "-l", "F.Cu,Edge.Cuts", pcb_path])
            pdf_txt = (bdir / "out.pdf").read_text(errors="replace")
            if not pdf_txt.startswith("%PDF-1.4") or "%%EOF" not in pdf_txt:
                failures.append(f"{name}: invalid PDF output")
            print(f"  pdf     : blood={bt_f:6.1f}ms  oracle={ot_f:6.1f}ms  size={len(pdf_txt)}B")

            # 6. BOM CSV (PCB) & BOM XML (SCH)
            bt_b, _, _ = run_timed([blood_cli, "pcb", "export", "bom", "-o", str(bdir / "pcb-bom.csv"), pcb_path])
            bom_lines = [l for l in (bdir / "pcb-bom.csv").read_text().splitlines() if l.strip()]
            print(f"  pcb-bom : blood={bt_b:6.1f}ms  lines={len(bom_lines)}")
            if len(bom_lines) < 2:
                failures.append(f"{name}: empty PCB BOM CSV")

            if os.path.isfile(sch_path):
                bt_sb, _, _ = run_timed([blood_cli, "sch", "export", "bom", "-o", str(bdir / "sch-bom.csv"), sch_path])
                ot_sb, _, _ = run_timed([ORACLE_CLI, "sch", "export", "bom", "-o", str(odir / "sch-bom.csv"), sch_path])
                b_sb_rows = max(0, len([l for l in (bdir / "sch-bom.csv").read_text().splitlines() if l.strip()]) - 1)
                o_sb_rows = max(0, len([l for l in (odir / "sch-bom.csv").read_text().splitlines() if l.strip()]) - 1)
                print(f"  sch-bom : blood={bt_sb:6.1f}ms  oracle={ot_sb:6.1f}ms  rows: blood={b_sb_rows}, oracle={o_sb_rows}")
                if o_sb_rows > 0 and abs(b_sb_rows - o_sb_rows) > max(2, int(o_sb_rows * 0.05)):
                    failures.append(f"{name}: schematic BOM row mismatch blood={b_sb_rows} vs oracle={o_sb_rows}")

                bt_bx, _, _ = run_timed([blood_cli, "sch", "export", "python-bom", "-o", str(bdir / "sch-bom.xml"), sch_path])
                ET.fromstring((bdir / "sch-bom.xml").read_text())
                bt_ss, _, _ = run_timed([blood_cli, "sch", "export", "svg", "-o", str(bdir / "sch.svg"), sch_path])
                bt_sp, _, _ = run_timed([blood_cli, "sch", "export", "pdf", "-o", str(bdir / "sch.pdf"), sch_path])
                if "<svg " not in (bdir / "sch.svg").read_text() or not (bdir / "sch.pdf").read_text(errors="replace").startswith("%PDF-1.4"):
                    failures.append(f"{name}: invalid schematic SVG/PDF")
                print(f"  sch-doc : xml={bt_bx:5.1f}ms  svg={bt_ss:5.1f}ms  pdf={bt_sp:5.1f}ms")

    print("\n=== Parity Summary ===")
    if failures:
        for f in failures:
            print(f"  FAIL: {f}")
        sys.exit(1)
    print("  ALL DIFFERENTIAL PARITY & LATENCY CHECKS PASSED!")


if __name__ == "__main__":
    main()
