#!/usr/bin/env python3
"""Differential parity checker for `pcb export hyperlynx` against KiCad 17.4."""

import argparse
import os
import re
import subprocess
import sys
import tempfile
import time
from collections import Counter


def parse_hyp(text: str):
    sections = {
        "header": [],
        "perimeter": [],
        "stackup": [],
        "devices": [],
        "padstacks": {},
        "nets": {},
        "empty_nets": [],
    }
    cur_sec = None
    cur_key = None
    cur_poly = None
    for raw in text.splitlines():
        line = raw.strip()
        if not line:
            continue
        if line.startswith("{VERSION=") or line.startswith("{UNITS="):
            sections["header"].append(line)
        elif line.startswith("{BOARD "):
            cur_sec = "board"
        elif line == "{STACKUP":
            cur_sec = "stackup"
        elif line == "{DEVICES":
            cur_sec = "devices"
        elif line.startswith("{PADSTACK="):
            cur_sec = "padstack"
            # {PADSTACK=id or {PADSTACK=id, drill
            rest = line[len("{PADSTACK="):]
            parts = [p.strip() for p in rest.split(",")]
            cur_key = int(parts[0])
            drill = parts[1] if len(parts) > 1 else ""
            sections["padstacks"][cur_key] = [drill]
        elif line.startswith("{NET=\""):
            cur_sec = "net"
            m = re.match(r'^\{NET="(.*)"$', line)
            cur_key = m.group(1) if m else line
            if cur_key.startswith("EmptyNet"):
                sections["empty_nets"].append([])
                cur_sec = "empty_net"
            else:
                sections["nets"].setdefault(cur_key, [])
        elif line.startswith("{POLYGON ") or line.startswith("{POLYVOID "):
            if cur_poly is not None or cur_sec not in ("net", "empty_net"):
                raise ValueError(f"unexpected polygon: {line}")
            cur_poly = [line]
        elif line == "}":
            if cur_poly is not None:
                entry = tuple(cur_poly)
                if cur_sec == "net":
                    sections["nets"][cur_key].append(entry)
                elif cur_sec == "empty_net":
                    sections["empty_nets"][-1].append(entry)
                cur_poly = None
            else:
                cur_sec = None
                cur_key = None
        else:
            if cur_poly is not None:
                cur_poly.append(line)
            elif cur_sec == "board":
                sections["perimeter"].append(line)
            elif cur_sec == "stackup":
                sections["stackup"].append(line)
            elif cur_sec == "devices":
                sections["devices"].append(line)
            elif cur_sec == "padstack":
                sections["padstacks"][cur_key].append(line)
            elif cur_sec == "net":
                sections["nets"][cur_key].append(line)
            elif cur_sec == "empty_net":
                sections["empty_nets"][-1].append(line)
    if cur_poly is not None:
        raise ValueError("unterminated polygon")
    return sections


def parse_perimeter_stats(lines):
    if not lines:
        return None
    xs, ys = [], []
    area2 = 0.0
    for l in lines:
        m = re.match(r"^\(PERIMETER_SEGMENT X1=([^ ]+) Y1=([^ ]+) X2=([^ ]+) Y2=([^ )]+)\)$", l)
        if not m:
            continue
        x1, y1, x2, y2 = float(m.group(1)), float(m.group(2)), float(m.group(3)), float(m.group(4))
        xs.extend([x1, x2])
        ys.extend([y1, y2])
        area2 += x1 * y2 - x2 * y1
    if not xs:
        return None
    return (min(xs), min(ys), max(xs), max(ys), abs(area2) * 0.5)


def norm_item(line: str) -> str:
    if line.startswith("(ARC "):
        return re.sub(r"(-?\d+\.\d+)", lambda m: f"{float(m.group(1)):.4f}", line)
    return line


def ring(lines):
    # Recover KiCad integer nanometres from ten-decimal inch coordinates.
    points = []
    for line in lines:
        match = re.search(r' X=([^ ]+) Y=([^ )]+)\)?$', line)
        if not match or (points and not line.startswith("(LINE ")):
            raise ValueError(f"unsupported polygon record: {line}")
        xy = tuple(round(float(v) * 25_400_000) for v in match.groups())
        if not points or points[-1] != xy:
            points.append(xy)
    if points[-1] != points[0]:
        raise ValueError("unclosed polygon")
    points.pop()

    # Drop only intermediate vertices on straight segments, including at
    # the wraparound. Keep endpoints of reversals and all actual corners.
    def redundant(a, b, c):
        return ((b[0]-a[0])*(c[1]-b[1]) == (b[1]-a[1])*(c[0]-b[0])
                and min(a, c) < b < max(a, c))

    corners = tuple(b for i, b in enumerate(points)
                    if not redundant(points[i-1], b, points[(i+1) % len(points)]))
    if len(corners) < 3:
        raise ValueError("degenerate polygon")
    start = min(corners)
    return min(seq[i:] + seq[:i] for seq in (corners, corners[::-1])
               for i, point in enumerate(seq) if point == start)


def pours(sections):
    """Compare polygons with their own voids, independent of generated IDs."""
    result = Counter()
    groups = list(sections["nets"].items()) + [(None, records) for records in sections["empty_nets"]]
    for net, records in groups:
        polygons = {}
        for item in records:
            if not isinstance(item, tuple):
                continue
            head = item[0]
            attrs, ident = head.rsplit(" ID=", 1)
            ident = ident.split()[0]
            if attrs == "{POLYVOID":
                if ident not in polygons:
                    raise ValueError(f"orphan void {ident} on {net}")
                polygons[ident][2].append(ring(item))
            else:
                if ident in polygons:
                    raise ValueError(f"duplicate polygon ID {ident} on {net}")
                polygons[ident] = (attrs, ring(item), [])
        for attrs, outline, holes in polygons.values():
            result[net, attrs, outline, tuple(sorted(holes))] += 1
    return result


def poly_area_stats(text: str):
    polys, voids, area = 0, 0, 0.0
    cur, sign = None, 0
    for raw in text.splitlines():
        s = raw.strip()
        if s.startswith("{POLYGON "):
            polys += 1
            cur = []
            sign = 1
        elif s.startswith("{POLYVOID "):
            voids += 1
            cur = []
            sign = -1
        elif s == "}" and cur is not None:
            a2 = 0.0
            for i in range(len(cur) - 1):
                a2 += cur[i][0] * cur[i + 1][1] - cur[i + 1][0] * cur[i][1]
            area += sign * abs(a2) * 0.5
            cur = None
        elif cur is not None and s.startswith("(LINE "):
            m = re.match(r"\(LINE X=([^ ]+) Y=([^ )]+)\)", s)
            if m:
                cur.append((float(m.group(1)), float(m.group(2))))
    return (polys, voids, area)


def compare_hyp(k_text: str, b_text: str):
    ks = parse_hyp(k_text)
    bs = parse_hyp(b_text)
    diffs = []
    if ks["header"] != bs["header"]:
        diffs.append(f"header: k={ks['header']} b={bs['header']}")
    kp = parse_perimeter_stats(ks["perimeter"])
    bp = parse_perimeter_stats(bs["perimeter"])
    if (kp is None) != (bp is None):
        diffs.append(f"perimeter_present: k={kp is not None} b={bp is not None}")
    elif kp is not None and bp is not None:
        if any(abs(a - b) > 2e-3 for a, b in zip(kp[:4], bp[:4])) or abs(kp[4] - bp[4]) > max(1e-3, 1e-3 * kp[4]):
            diffs.append(f"perimeter_geom: k={kp} b={bp}")
    if ks["stackup"] != bs["stackup"]:
        diffs.append(f"stackup: k={ks['stackup']} b={bs['stackup']}")
    if ks["devices"] != bs["devices"]:
        diffs.append(f"devices: k={len(ks['devices'])} b={len(bs['devices'])}")
    if len(ks["padstacks"]) != len(bs["padstacks"]):
        diffs.append(f"padstacks_count: k={len(ks['padstacks'])} b={len(bs['padstacks'])}")
    else:
        for pid, kvals in ks["padstacks"].items():
            bvals = bs["padstacks"].get(pid)
            if kvals != bvals:
                diffs.append(f"padstack[{pid}]: k={kvals} b={bvals}")
                break
    k_nets = set(ks["nets"].keys())
    b_nets = set(bs["nets"].keys())
    if k_nets != b_nets:
        diffs.append(f"nets: only_k={sorted(k_nets - b_nets)[:5]} only_b={sorted(b_nets - k_nets)[:5]}")
    else:
        for net in sorted(k_nets):
            k_nonpoly = Counter(norm_item(x) for x in ks["nets"][net] if not isinstance(x, tuple))
            b_nonpoly = Counter(norm_item(x) for x in bs["nets"][net] if not isinstance(x, tuple))
            if k_nonpoly != b_nonpoly:
                only_k = list((k_nonpoly - b_nonpoly).elements())[:2]
                only_b = list((b_nonpoly - k_nonpoly).elements())[:2]
                diffs.append(f"net[{net}]: only_k={only_k} only_b={only_b}")
                break
    if len(ks["empty_nets"]) != len(bs["empty_nets"]):
        diffs.append(f"empty_nets: k={len(ks['empty_nets'])} b={len(bs['empty_nets'])}")
    kp_a = poly_area_stats(k_text)
    bp_a = poly_area_stats(b_text)
    if kp_a[0] != bp_a[0] or kp_a[1] != bp_a[1] or abs(kp_a[2] - bp_a[2]) > 1e-6:
        diffs.append(f"poly_area: k={kp_a} b={bp_a}")
    left, right = pours(ks), pours(bs)
    for label, delta in [("only_k", left - right), ("only_b", right - left)]:
        if delta:
            net, attrs, outline, holes = next(iter(delta))
            diffs.append(f"polygons {label}={sum(delta.values())}, first: {net} {attrs} "
                         f"start_nm={outline[0]} holes={len(holes)}")
    return diffs


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("blood_cli")
    ap.add_argument("boards", nargs="+")
    ap.add_argument(
        "--kicad-cli",
        default=os.path.expanduser("~/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli"),
    )
    args = ap.parse_args()

    ok = 0
    total = 0
    with tempfile.TemporaryDirectory(prefix="hyp-diff-") as tmp:
        for board in args.boards:
            total += 1
            k_out = os.path.join(tmp, f"k_{total}.hyp")
            b_out = os.path.join(tmp, f"b_{total}.hyp")
            t0 = time.monotonic()
            kr = subprocess.run([args.kicad_cli, "pcb", "export", "hyperlynx", "-o", k_out, board], capture_output=True, text=True)
            kt = (time.monotonic() - t0) * 1000
            t0 = time.monotonic()
            br = subprocess.run([args.blood_cli, "pcb", "export", "hyperlynx", "-o", b_out, board], capture_output=True, text=True)
            bt = (time.monotonic() - t0) * 1000
            if kr.returncode != 0 or br.returncode != 0:
                print(f"ERR  {board}: k_rc={kr.returncode} b_rc={br.returncode}")
                continue
            with open(k_out) as f:
                k_txt = f.read()
            with open(b_out) as f:
                b_txt = f.read()
            try:
                diffs = compare_hyp(k_txt, b_txt)
            except ValueError as err:
                diffs = [str(err)]
            if not diffs:
                ok += 1
                print(f"PASS {os.path.basename(board)} (blood {bt:.0f}ms vs kicad {kt:.0f}ms)")
            else:
                print(f"FAIL {os.path.basename(board)}: {diffs[:3]}")
    print(f"Summary: {ok}/{total} passed")
    return 0 if ok == total else 1


if __name__ == "__main__":
    sys.exit(main())
