#!/usr/bin/env python3
"""Differential GenCAD 1.4 parity checker: blood-kicad-cli vs KiCad 17.4.

Usage:
    python3 test/parity/gencad_diff.py BLOOD_CLI [BOARD...] [-- extra_flags...]
"""
from __future__ import annotations

import os
import re
import shutil
import subprocess
import sys
import tempfile
from collections import Counter
from pathlib import Path

KICAD_CLI = os.environ.get(
    "KICAD_CLI",
    str(Path.home() / ".backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli"),
)


def parse_sections(text: str) -> dict[str, list[str]]:
    secs: dict[str, list[str]] = {}
    cur: str | None = None
    for raw in text.splitlines():
        line = raw.strip()
        if not line:
            continue
        if line.startswith("$END"):
            cur = None
            continue
        if line.startswith("$"):
            cur = line[1:]
            secs.setdefault(cur, [])
            continue
        if cur is not None:
            secs[cur].append(line)
    return secs


def r6(val: str) -> float:
    return round(float(val), 4)


def parse_components(lines: list[str]) -> dict[str, dict]:
    comps: dict[str, dict] = {}
    cur = None
    for line in lines:
        if line.startswith("COMPONENT "):
            name = line.split('"', 2)[1]
            cur = {"name": name, "place": None, "layer": None, "rot": None, "sheet": None}
            comps[name] = cur
        elif cur is not None:
            parts = line.split()
            if parts[0] == "PLACE":
                cur["place"] = (r6(parts[1]), r6(parts[2]))
            elif parts[0] == "LAYER":
                cur["layer"] = parts[1]
            elif parts[0] == "ROTATION":
                cur["rot"] = round(float(parts[1]) % 360.0, 4)
            elif parts[0] == "SHEET":
                cur["sheet"] = line
    return comps


def parse_signals(lines: list[str]) -> dict[str, Counter]:
    sigs: dict[str, Counter] = {}
    cur = None
    for line in lines:
        if line.startswith("SIGNAL "):
            cur = line.split('"', 2)[1]
            sigs.setdefault(cur, Counter())
        elif line.startswith("NODE ") and cur is not None:
            m = re.findall(r'"([^"]*)"', line)
            if len(m) >= 2:
                sigs[cur][(m[0], m[1])] += 1
    return sigs


def parse_tracks(lines: list[str]) -> set[tuple[str, float]]:
    out = set()
    for line in lines:
        parts = line.split()
        if len(parts) >= 3 and parts[0] == "TRACK":
            out.add((parts[1], r6(parts[2])))
    return out


def parse_routes(lines: list[str]) -> tuple[Counter, Counter]:
    segs: Counter = Counter()
    vias: Counter = Counter()
    net = ""
    width = ""
    layer = ""
    for line in lines:
        parts = line.split()
        if not parts:
            continue
        if parts[0] == "ROUTE":
            net = line.split('"', 2)[1]
        elif parts[0] == "TRACK":
            width = parts[1]
        elif parts[0] == "LAYER":
            layer = parts[1]
        elif parts[0] == "LINE" and len(parts) >= 5:
            p0 = (r6(parts[1]), r6(parts[2]))
            p1 = (r6(parts[3]), r6(parts[4]))
            segs[(net, width, layer, min(p0, p1), max(p0, p1))] += 1
        elif parts[0] == "ARC" and len(parts) >= 7:
            p0 = (r6(parts[1]), r6(parts[2]))
            p1 = (r6(parts[3]), r6(parts[4]))
            pc = (r6(parts[5]), r6(parts[6]))
            segs[("ARC", net, width, layer, p0, p1, pc)] += 1
        elif parts[0] == "VIA" and len(parts) >= 6:
            vias[(net, parts[1], r6(parts[2]), r6(parts[3]), r6(parts[5]))] += 1
    return segs, vias


def parse_board_segs(lines: list[str]) -> Counter:
    out: Counter = Counter()
    for line in lines:
        parts = line.split()
        if len(parts) >= 5 and parts[0] == "LINE":
            p0 = (r6(parts[1]), r6(parts[2]))
            p1 = (r6(parts[3]), r6(parts[4]))
            out[(min(p0, p1), max(p0, p1))] += 1
    return out


def compare_gencad(blood_text: str, kicad_text: str) -> list[str]:
    diffs: list[str] = []
    bs = parse_sections(blood_text)
    ks = parse_sections(kicad_text)

    if set(bs.keys()) != set(ks.keys()):
        diffs.append(f"sections differ: blood={sorted(bs)} kicad={sorted(ks)}")
        return diffs

    # $BOARD outline segments
    bb, kb = parse_board_segs(bs["BOARD"]), parse_board_segs(ks["BOARD"])
    if bb != kb:
        diffs.append(f"$BOARD segs differ: blood={sum(bb.values())} kicad={sum(kb.values())} missing={sum((kb-bb).values())} extra={sum((bb-kb).values())}")

    # $COMPONENTS placements, layers, rotations
    bc, kc = parse_components(bs["COMPONENTS"]), parse_components(ks["COMPONENTS"])
    if set(bc) != set(kc):
        diffs.append(f"$COMPONENTS refs differ: missing={sorted(set(kc)-set(bc))[:5]} extra={sorted(set(bc)-set(kc))[:5]}")
    else:
        bad_c = [r for r in kc if bc[r]["place"] != kc[r]["place"] or bc[r]["layer"] != kc[r]["layer"] or bc[r]["rot"] != kc[r]["rot"]]
        if bad_c:
            r = bad_c[0]
            diffs.append(f"$COMPONENTS {len(bad_c)} differ, e.g. {r}: blood={bc[r]} kicad={kc[r]}")

    # $SIGNALS netlist
    bg, kg = parse_signals(bs["SIGNALS"]), parse_signals(ks["SIGNALS"])
    if bg != kg:
        missing_nets = sorted(set(kg) - set(bg))
        extra_nets = sorted(set(bg) - set(kg))
        bad_nets = [n for n in set(bg) & set(kg) if bg[n] != kg[n]]
        diffs.append(f"$SIGNALS differ: missing_nets={missing_nets[:3]} extra_nets={extra_nets[:3]} bad_nodes={bad_nets[:3]}")

    # $TRACKS widths
    bt, kt = parse_tracks(bs["TRACKS"]), parse_tracks(ks["TRACKS"])
    if bt != kt:
        diffs.append(f"$TRACKS differ: missing={sorted(kt-bt)[:3]} extra={sorted(bt-kt)[:3]}")

    # $ROUTES tracks, arcs, vias
    br_s, br_v = parse_routes(bs["ROUTES"])
    kr_s, kr_v = parse_routes(ks["ROUTES"])
    if br_s != kr_s:
        diffs.append(f"$ROUTES segs/arcs differ: missing={sum((kr_s-br_s).values())} extra={sum((br_s-kr_s).values())}")
    if br_v != kr_v:
        diffs.append(f"$ROUTES vias differ: missing={sum((kr_v-br_v).values())} extra={sum((br_v-kr_v).values())}")

    return diffs


def main() -> int:
    if len(sys.argv) < 3:
        print("usage: gencad_diff.py BLOOD_CLI BOARD... [-- FLAGS...]", file=sys.stderr)
        return 2
    blood_cli = sys.argv[1]
    rest = sys.argv[2:]
    if "--" in rest:
        sep = rest.index("--")
        boards, flags = rest[:sep], rest[sep + 1:]
    else:
        boards, flags = rest, []

    env = os.environ.copy()
    env.pop("BLOOD_KICAD_BRIDGE", None)
    passed = failed = 0
    with tempfile.TemporaryDirectory(dir=os.environ.get("BP_TMP", "/data/bp-tmp")) as td:
        for b in boards:
            bp = Path(b)
            bo = Path(td) / "blood.cad"
            ko = Path(td) / "kicad.cad"
            pb = subprocess.run([blood_cli, "pcb", "export", "gencad", *flags, "-o", str(bo), str(bp)], env=env, capture_output=True, text=True)
            pk = subprocess.run([KICAD_CLI, "pcb", "export", "gencad", *flags, "-o", str(ko), str(bp)], env=env, capture_output=True, text=True)
            if pb.returncode != 0 or pk.returncode != 0:
                print(f"FAIL {bp.name}: rc blood={pb.returncode} kicad={pk.returncode} err={pb.stderr.strip()}")
                failed += 1
                continue
            diffs = compare_gencad(bo.read_text(), ko.read_text())
            if diffs:
                print(f"FAIL {bp.name}: " + "; ".join(diffs))
                failed += 1
            else:
                print(f"PASS {bp.name}")
                passed += 1
    print(f"Summary: {passed} PASS, {failed} FAIL")
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
