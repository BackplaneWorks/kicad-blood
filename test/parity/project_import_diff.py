#!/usr/bin/env python3
"""Differential oracle for `kicad-cli import` (top-level project import) vs live KiCad 17.4."""

import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile

UUID_RE = re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
KICAD_DEFAULT = shutil.which("kicad-cli") or "kicad-cli"


def norm_pro(obj):
    out = json.loads(json.dumps(obj))
    if "boards" in out:
        out["boards"] = [["UUID", b[1]] for b in out["boards"]]
    if "sheets" in out:
        out["sheets"] = [["UUID", s[1]] for s in out["sheets"]]
    if "schematic" in out and "top_level_sheets" in out["schematic"]:
        out["schematic"]["top_level_sheets"] = [
            {"filename": t["filename"], "name": t["name"], "uuid": "UUID"}
            for t in out["schematic"]["top_level_sheets"]
        ]
    return out


def run_one(cli, env, cwd, args):
    return subprocess.run([cli, "import"] + args, cwd=cwd, env=env, capture_output=True, text=True)


def compare_case(name, blood_cli, kicad_cli, args_fn):
    with tempfile.TemporaryDirectory(prefix=f"proj_imp_{name}_") as td:
        d_b = os.path.join(td, "blood")
        d_k = os.path.join(td, "kicad")
        os.makedirs(d_b)
        os.makedirs(d_k)
        env_b = dict(os.environ, BLOOD_KICAD_NO_BRIDGE="1")
        rb = run_one(blood_cli, env_b, d_b, args_fn(d_b))
        rk = run_one(kicad_cli, os.environ, d_k, args_fn(d_k))
        diffs = []
        if rb.returncode != rk.returncode:
            diffs.append(f"rc: blood={rb.returncode} kicad={rk.returncode}")
        out_b = rb.stdout.replace(d_b, "<DIR>")
        out_k = rk.stdout.replace(d_k, "<DIR>")
        if out_b != out_k:
            diffs.append(f"stdout differs:\n  kicad: {out_k!r}\n  blood: {out_b!r}")
        fb = sorted(os.listdir(d_b))
        fk = sorted(os.listdir(d_k))
        if fb != fk:
            diffs.append(f"files: blood={fb} kicad={fk}")
        for fn in sorted(set(fb) & set(fk)):
            pb, pk = os.path.join(d_b, fn), os.path.join(d_k, fn)
            if fn.endswith(".kicad_pro"):
                jb = norm_pro(json.load(open(pb)))
                jk = norm_pro(json.load(open(pk)))
                if jb != jk:
                    for k in sorted(set(jb) | set(jk)):
                        if jb.get(k) != jk.get(k):
                            diffs.append(f"{fn}[{k}] differs")
            elif fn.endswith(".kicad_prl"):
                if json.load(open(pb)) != json.load(open(pk)):
                    diffs.append(f"{fn} differs")
        return diffs


def make_minimal_t3001(path):
    """Build a minimal TARGET 3001! v31 file containing both a 2-layer board and a schematic sheet."""
    def lstr(s):
        b = s.encode("cp1252")
        return struct.pack("<I", len(b)) + b
    def base(tag, comp=0, sig=0, x=0, y=0, flags=0, status=0, layer=0):
        return bytes([tag]) + struct.pack("<HHiiBBBBI", comp, sig, x, y, flags, status, layer, tag, 0)
    def elist(items):
        return bytes([16]) + struct.pack("<I", len(items)) + b"".join(items)
    def line(x1, y1, x2, y2, w, layer, sig=0, comp=0):
        return base(1, comp=comp, sig=sig, x=x1, y=y1, layer=layer) + struct.pack("<iiiiBB", x2, y2, w, 0, 0, 1)
    def pad(x, y, w, h, drill, shape, layer, number=1, sig=0, comp=0):
        return base(3, comp=comp, sig=sig, x=x, y=y, layer=layer) + struct.pack("<fBiiiiiH", 0.0, shape, w, h, 0, drill, 0, number)
    def pkg(x, y, name, layer=21, comp=1):
        return base(9, comp=comp, x=x, y=y, layer=layer) + struct.pack("<fBB", 0.0, 0, 1) + lstr(name) + lstr("") + struct.pack("<i", 0)
    def sym(x, y, name, comp=1):
        return base(8, comp=comp, x=x, y=y, layer=1) + struct.pack("<fBBB", 0.0, 0, 1, 1) + lstr(name) + lstr("")
    def pin(x, y, num, sig=0, comp=1):
        return base(14, comp=comp, sig=sig, x=x, y=y, layer=1) + struct.pack("<fBHB", 0.0, 0, num, 0) + lstr(str(num))
    MM = 1_000_000
    outline = [
        line(0, 0, 20 * MM, 0, 150000, 23),
        line(20 * MM, 0, 20 * MM, 15 * MM, 150000, 23),
        line(20 * MM, 15 * MM, 0, 15 * MM, 150000, 23),
        line(0, 15 * MM, 0, 0, 150000, 23),
    ]
    r1_elems = [
        pkg(10 * MM, 7 * MM, "R0805", comp=1),
        pad(9 * MM, 7 * MM, MM, 1200000, 0, 2, 16, number=1, sig=1, comp=1),
        pad(11 * MM, 7 * MM, MM, 1200000, 0, 2, 16, number=2, sig=0, comp=1),
        sym(50 * MM, 50 * MM, "R", comp=1),
        pin(45 * MM, 50 * MM, 1, sig=1, comp=1),
        pin(55 * MM, 50 * MM, 2, sig=0, comp=1),
    ]
    comp1 = bytes([21]) + struct.pack("<HH", 1, 0) + lstr("R") + struct.pack("<H", 1) + lstr("10k") + lstr("") + lstr("") + lstr("") + struct.pack("<II", 0, 0) + elist(r1_elems)
    sig1_elems = [
        line(9 * MM, 7 * MM, 15 * MM, 7 * MM, 250000, 16, sig=1),
        line(35 * MM, 50 * MM, 45 * MM, 50 * MM, 150000, 1, sig=1),
    ]
    sig1 = bytes([22]) + struct.pack("<H", 1) + lstr("VCC") + struct.pack("<III", 0, 0, 0) + elist(sig1_elems)
    out = bytearray(struct.pack("<HBBBBBB", 31, 0, 0, 0, 0, 0, 0))
    out += elist(outline) + struct.pack("<I", 1) + comp1 + struct.pack("<I", 1) + sig1
    out += bytes(26) + struct.pack("<I", 0) + bytes(30) + lstr("") + struct.pack("<HIIII", 0, 0, 0, 0, 0)
    out += bytes(100 + 13 + 208) + b"".join(lstr("") for _ in range(16))
    out += bytes([0]) + lstr("") + lstr("") + bytes(37) + lstr("") + lstr("") + struct.pack("<I", 0) + bytes([0])
    out += b"".join(lstr("") for _ in range(132)) + bytes([0])
    with open(path, "wb") as f:
        f.write(out)


def compare_merge(blood_cli, kicad_cli, pcb, sch):
    with tempfile.TemporaryDirectory(prefix="proj_imp_merge_") as td:
        d_b = os.path.join(td, "blood")
        d_k = os.path.join(td, "kicad")
        os.makedirs(d_b)
        os.makedirs(d_k)
        env_b = dict(os.environ, BLOOD_KICAD_NO_BRIDGE="1")
        for cli, env, d in [(blood_cli, env_b, d_b), (kicad_cli, os.environ, d_k)]:
            r0 = run_one(cli, env, d, ["-o", os.path.join(d, "m"), pcb])
            if r0.returncode != 0:
                return [f"seed pcb import failed: rc={r0.returncode}"]
            p = os.path.join(d, "m.kicad_pro")
            j = json.load(open(p))
            j["text_variables"]["CUSTOM_VAR"] = "keep_me"
            json.dump(j, open(p, "w"), indent=2)
        rb = run_one(blood_cli, env_b, d_b, ["-o", os.path.join(d_b, "m"), sch])
        rk = run_one(kicad_cli, os.environ, d_k, ["-o", os.path.join(d_k, "m"), sch])
        diffs = []
        if rb.returncode != rk.returncode:
            diffs.append(f"rc: blood={rb.returncode} kicad={rk.returncode}")
        jb = norm_pro(json.load(open(os.path.join(d_b, "m.kicad_pro"))))
        jk = norm_pro(json.load(open(os.path.join(d_k, "m.kicad_pro"))))
        for key in ("text_variables", "boards", "sheets"):
            if jb.get(key) != jk.get(key):
                diffs.append(f"m.kicad_pro[{key}]: blood={jb.get(key)} kicad={jk.get(key)}")
        if jb.get("schematic", {}).get("top_level_sheets") != jk.get("schematic", {}).get("top_level_sheets"):
            diffs.append("m.kicad_pro[schematic.top_level_sheets] differs")
        return diffs


def main():
    if len(sys.argv) < 3:
        print("Usage: project_import_diff.py <BLOOD_KICAD_CLI> <QA_DATA_DIR> [KICAD_CLI]", file=sys.stderr)
        return 2
    blood_cli = sys.argv[1]
    qa = sys.argv[2]
    kicad_cli = sys.argv[3] if len(sys.argv) > 3 else os.environ.get("KICAD_CLI", KICAD_DEFAULT)

    sch_geda = os.path.join(qa, "eeschema/io/geda/hierarchy_sub.sch")
    pcb_geda = os.path.join(qa, "pcbnew/plugins/geda/goodfet50.pcb")
    bad_sch = os.path.join(qa, "eeschema/io/geda/legacy_kicad.sch")
    sch_eagle_multi = os.path.join(qa, "eeschema/io/eagle/eagle-import-testfile.sch")
    sch_pcad = os.path.join(qa, "eeschema/io/pcad/pcad_feature_test.sch")
    pcb_easy_std = os.path.join(qa, "pcbnew/plugins/easyeda/PCB_PCB_ESP32-PICO-D4 smart watch_2023-09-02.json")

    cases = [
        ("geda_sch_only", lambda d: ["-o", os.path.join(d, "demo"), sch_geda]),
        ("geda_pcb_only", lambda d: ["-o", os.path.join(d, "board"), pcb_geda]),
        ("geda_pair_pcb_first", lambda d: ["-o", os.path.join(d, "both"), pcb_geda, sch_geda]),
        ("geda_pair_sch_first", lambda d: ["-o", os.path.join(d, "both"), sch_geda, pcb_geda]),
        ("eagle_multi_root", lambda d: ["-o", os.path.join(d, "check"), sch_eagle_multi]),
        ("pcad_hier_names", lambda d: ["-o", os.path.join(d, "check"), sch_pcad]),
        ("easyeda_std_pcb", lambda d: ["-o", os.path.join(d, "eb"), pcb_easy_std]),
        ("dot_in_stem", lambda d: ["-o", os.path.join(d, "my.v1"), sch_geda]),
        ("pro_ext_stripped", lambda d: ["-o", os.path.join(d, "my.kicad_pro"), sch_geda]),
        ("default_cwd_stem", lambda d: [sch_geda]),
        ("err_missing", lambda d: ["-o", os.path.join(d, "x"), "/nonexistent/missing.sch"]),
        ("err_unknown", lambda d: ["-o", os.path.join(d, "x"), bad_sch]),
        ("err_extra_3rd", lambda d: ["-o", os.path.join(d, "x"), pcb_geda, sch_geda, sch_geda]),
    ]

    failed = 0
    total = len(cases) + 1
    for name, fn in cases:
        diffs = compare_case(name, blood_cli, kicad_cli, fn)
        if diffs:
            failed += 1
            print(f"DIFFERS {name}:")
            for df in diffs:
                print(f"  {df}")
        else:
            print(f"SAME    {name}")
    mdiffs = compare_merge(blood_cli, kicad_cli, pcb_geda, sch_geda)
    if mdiffs:
        failed += 1
        print("DIFFERS existing_pro_merge:")
        for df in mdiffs:
            print(f"  {df}")
    else:
        print("SAME    existing_pro_merge")

    # Combined single-file TARGET 3001! board + schematic project import
    total += 1
    with tempfile.TemporaryDirectory(prefix="proj_imp_t3001_") as td:
        t_path = os.path.join(td, "combo.t3001")
        make_minimal_t3001(t_path)
        tdiffs = compare_case("t3001_combined", blood_cli, kicad_cli, lambda d: ["-o", os.path.join(d, "tproj"), t_path])
        if tdiffs:
            failed += 1
            print("DIFFERS t3001_combined:")
            for df in tdiffs:
                print(f"  {df}")
        else:
            print("SAME    t3001_combined")

    print(f"{total - failed} same, {failed} differ of {total}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
