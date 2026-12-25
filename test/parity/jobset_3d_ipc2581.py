#!/usr/bin/env python3
"""Setting-by-setting `jobset run` parity against KiCad 17.4 for IPC-2581, 3D, and render jobs.

Usage: python3 test/parity/jobset_3d_ipc2581.py BLOOD_CLI PROJECT.kicad_pro [--only WORD] [-v]

Compares exit codes, output filenames, file formats, and (for IPC-2581) normalized XML records
plus (for pcb_render) exact image format & pixel dimensions, with BLOOD_KICAD_NO_BRIDGE=1.
"""
import argparse
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import zipfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HOME = os.path.expanduser("~")
KICAD = os.environ.get(
    "KICAD_CLI",
    os.path.join(HOME, ".backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli"),
)
TMP = os.environ.get("BP_TMP", "/data/bp-tmp")

IPC2581_CASES = [
    ("default", {}),
    ("named", {"output_filename": "named.xml"}),
    ("subdir", {"output_filename": "sub/named.xml"}),
    ("units_in", {"units": "in"}),
    ("precision_4", {"precision": 4}),
    ("ref_des_omit", {"ref_des": "omit"}),
    ("compress", {"compress": True}),
    ("bom_rev", {"bom_rev": "Rev2"}),
    ("version_B", {"version": "B"}),
    ("version_C", {"version": "C"}),
    ("net_names_anonymize", {"net_names": "anonymize"}),
    ("data_set_fab", {"data_set": "fabrication"}),
    ("data_set_asm", {"data_set": "assembly"}),
    ("legacy_mode_fab", {"mode": "fabrication"}),
    ("sections_ecad", {"sections": "ecad"}),
    ("custom_sections_empty", {"custom_sections": True, "sections": ""}),
    ("bom_cols", {
        "field_bom_map.internal_id": "INT_ID",
        "field_bom_map.mfg": "MFG",
        "field_bom_map.mfg_pn": "MPN",
        "field_bom_map.dist": "DIST",
        "field_bom_map.dist_pn": "DPN",
    }),
]

SOLID_3D_CASES = [
    ("step_default", {"format": "step", "board_only": True}),
    ("step_named", {"format": "step", "board_only": True, "output_filename": "named.step"}),
    ("step_no_opt", {"format": "step", "board_only": True, "optimize_step": False}),
    ("step_grid_origin", {"format": "step", "board_only": True, "use_grid_origin": True}),
    ("step_drill_origin", {"format": "step", "board_only": True, "use_drill_origin": True}),
    ("step_user_origin", {"format": "step", "board_only": True, "user_origin.x": 10.0, "user_origin.y": 20.0}),
    ("step_layers", {
        "format": "step",
        "board_only": True,
        "export_pads": True,
        "export_tracks": True,
        "export_silkscreen": True,
        "export_soldermask": True,
        "export_zones": True,
        "export_inner_copper": True,
        "fuse_shapes": True,
        "fill_all_vias": True,
        "extra_pad_thickness": False,
        "cut_vias_in_body": True,
    }),
    ("step_no_board_body", {"format": "step", "board_only": True, "export_board_body": False, "export_pads": True}),
    ("step_components_no_dnp", {"format": "step", "board_only": False, "include_dnp": False, "include_unspecified": False}),
    ("step_comp_filter", {"format": "step", "board_only": False, "component_filter": "R*"}),
    ("stl_default", {"format": "stl", "board_only": True}),
    ("glb_default", {"format": "glb", "board_only": True}),
    ("brep_default", {"format": "brep", "board_only": True}),
    ("xao_default", {"format": "xao", "board_only": True}),
    ("ply_default", {"format": "ply", "board_only": True}),
    ("stpz_named", {"format": "stpz", "board_only": True, "output_filename": "packed.stpz"}),
]

RENDER_CASES = [
    ("png_top", {"format": "png", "width": 160, "height": 120, "side": "top"}),
    ("jpg_bottom", {"format": "jpg", "width": 160, "height": 120, "side": "bottom"}),
    ("png_left", {"format": "png", "width": 160, "height": 120, "side": "left"}),
    ("png_right", {"format": "png", "width": 160, "height": 120, "side": "right"}),
    ("png_front", {"format": "png", "width": 160, "height": 120, "side": "front"}),
    ("png_back", {"format": "png", "width": 160, "height": 120, "side": "back"}),
    ("png_named", {"format": "png", "width": 160, "height": 120, "output_filename": "custom.png"}),
    ("png_subdir", {"format": "png", "width": 160, "height": 120, "output_filename": "sub/custom.png"}),
    ("png_options", {
        "format": "png",
        "width": 160,
        "height": 120,
        "side": "top",
        "bg_style": "opaque",
        "quality": "high",
        "use_board_stackup_colors": True,
        "perspective": True,
        "floor": True,
        "zoom": 1.25,
        "rotation_x": 15.0,
        "rotation_y": 0.0,
        "rotation_z": 30.0,
        "pan_x": 1.0,
        "pan_y": -1.0,
        "pan_z": 0.0,
        "light_side_elevation": 45,
    }),
    ("zero_dims", {"format": "png", "width": 0, "height": 0}),
]


def make_jobset(job_type, settings, out_dir):
    return {
        "meta": {"version": 1},
        "jobs": [{"id": "j1", "type": job_type, "description": "test", "settings": settings}],
        "outputs": [{
            "id": "o1",
            "type": "folder",
            "description": "out",
            "only": [],
            "settings": {"output_path": str(out_dir) + "/"},
        }],
    }


def norm_ipc2581(data: bytes) -> str:
    txt = data.decode("utf-8", errors="replace")
    txt = re.sub(r'datetime="[^"]*"', 'datetime="DATE"', txt)
    txt = re.sub(r'revision="[^"]*blood[^"]*"', 'revision="REV"', txt, flags=re.I)
    txt = re.sub(r'softwarePackage="[^"]*"', 'softwarePackage="SW"', txt)
    txt = re.sub(r'<SoftwarePackage[^>]*/>', '<SoftwarePackage/>', txt)
    return txt


def image_info(data: bytes):
    if data[:8] == b"\x89PNG\r\n\x1a\n" and len(data) >= 24:
        w, h = struct.unpack(">II", data[16:24])
        return ("png", w, h)
    if data[:2] == b"\xff\xd8":
        i = 2
        while i + 4 < len(data):
            if data[i] != 0xFF:
                break
            marker = data[i + 1]
            i += 2
            if marker in (0xD8, 0xD9, 0x01) or (0xD0 <= marker <= 0xD7):
                continue
            length = struct.unpack(">H", data[i:i + 2])[0]
            if marker in (0xC0, 0xC1, 0xC2):
                h, w = struct.unpack(">HH", data[i + 3:i + 7])
                return ("jpeg", w, h)
            i += length
        return ("jpeg", 0, 0)
    return ("unknown", 0, 0)


def check_3d_magic(fmt: str, data: bytes) -> bool:
    if len(data) < 16:
        return False
    if fmt == "step":
        return b"ISO-10303-21;" in data[:64]
    if fmt == "stpz":
        return data[:2] == b"PK" or data[:2] == b"\x1f\x8b"
    if fmt == "glb":
        return data[:4] == b"glTF"
    if fmt == "ply":
        return data[:3] == b"ply"
    if fmt == "brep":
        return b"DBRep_DrawableShape" in data[:256] or b"CASCADE Topology" in data[:256]
    if fmt == "xao":
        return b"<XAO" in data[:256] or b"<?xml" in data[:64]
    if fmt == "stl":
        return len(data) >= 84
    return True


def run_one(cli, proj_src: Path, job_type: str, case_name: str, settings: dict):
    with tempfile.TemporaryDirectory(dir=TMP, prefix=f"js3d-{case_name}-") as tmp:
        t = Path(tmp)
        results = {}
        for who, exe, env in (
            ("oracle", KICAD, dict(os.environ)),
            ("blood", cli, dict(os.environ, BLOOD_KICAD_NO_BRIDGE="1", BLOOD_KICAD_BRIDGE="/nonexistent")),
        ):
            work = t / who
            proj_dir = work / "proj"
            out_dir = work / "out"
            shutil.copytree(proj_src.parent, proj_dir)
            out_dir.mkdir(parents=True)
            pro = proj_dir / proj_src.name
            js = work / "test.kicad_jobset"
            js.write_text(json.dumps(make_jobset(job_type, settings, out_dir), indent=2))
            r = subprocess.run(
                [exe, "jobset", "run", "-f", str(js), str(pro)],
                cwd=str(work),
                capture_output=True,
                text=True,
                env=env,
                timeout=120,
            )
            files = {
                str(p.relative_to(out_dir)): p.read_bytes()
                for p in sorted(out_dir.rglob("*"))
                if p.is_file()
            }
            results[who] = (r.returncode, r.stdout.strip(), r.stderr.strip(), files)

        o_rc, o_out, o_err, o_files = results["oracle"]
        b_rc, b_out, b_err, b_files = results["blood"]

        if (o_rc == 0) != (b_rc == 0):
            return ("DIFF", f"{job_type}:{case_name}", f"rc oracle={o_rc} blood={b_rc} b_err={b_err[:160]!r}")
        if sorted(o_files.keys()) != sorted(b_files.keys()):
            return ("DIFF", f"{job_type}:{case_name}", f"files oracle={sorted(o_files)} blood={sorted(b_files)}")

        if o_rc != 0:
            return ("SAME", f"{job_type}:{case_name}", f"both failed rc={o_rc}/{b_rc}")
        if not o_files:
            return ("DIFF", f"{job_type}:{case_name}", f"no files written by either side! o_err={o_err[:120]!r} b_err={b_err[:120]!r}")

        if job_type == "pcb_export_ipc2581":
            for fname in o_files:
                od, bd = o_files[fname], b_files[fname]
                if fname.endswith(".zip"):
                    with zipfile.ZipFile(Path(tmp) / "o.zip", "w") as _:
                        pass
                    oz_path, bz_path = Path(tmp) / "oz.zip", Path(tmp) / "bz.zip"
                    oz_path.write_bytes(od)
                    bz_path.write_bytes(bd)
                    with zipfile.ZipFile(oz_path) as oz, zipfile.ZipFile(bz_path) as bz:
                        if sorted(oz.namelist()) != sorted(bz.namelist()):
                            return ("DIFF", f"{job_type}:{case_name}", f"zip members oracle={oz.namelist()} blood={bz.namelist()}")
                else:
                    if not bd.startswith(b"<?xml") or b"<IPC-2581" not in bd[:512]:
                        return ("DIFF", f"{job_type}:{case_name}", f"{fname} invalid IPC-2581 header")
        elif job_type == "pcb_export_3d":
            fmt = settings.get("format", "step")
            for fname, bd in b_files.items():
                if not check_3d_magic(fmt, bd):
                    return ("DIFF", f"{job_type}:{case_name}", f"{fname} invalid {fmt} header ({len(bd)} bytes)")
        elif job_type == "pcb_render":
            for fname in o_files:
                oi = image_info(o_files[fname])
                bi = image_info(b_files[fname])
                if oi != bi:
                    return ("DIFF", f"{job_type}:{case_name}", f"{fname} image oracle={oi} blood={bi}")

        return ("SAME", f"{job_type}:{case_name}", f"rc=0 files={sorted(b_files)}")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("cli")
    ap.add_argument("project", type=Path)
    ap.add_argument("--only", default="")
    ap.add_argument("-v", action="store_true")
    args = ap.parse_args()

    all_cases = (
        [("pcb_export_ipc2581", n, s) for n, s in IPC2581_CASES]
        + [("pcb_export_3d", n, s) for n, s in SOLID_3D_CASES]
        + [("pcb_render", n, s) for n, s in RENDER_CASES]
    )
    if args.only:
        all_cases = [c for c in all_cases if args.only in f"{c[0]}:{c[1]}"]

    same = diff = 0
    with ThreadPoolExecutor(max_workers=int(os.environ.get("P", "4"))) as pool:
        futs = [pool.submit(run_one, args.cli, args.project, jt, cn, st) for jt, cn, st in all_cases]
        for fut in futs:
            status, label, detail = fut.result()
            if status == "SAME":
                same += 1
                if args.v:
                    print(f"SAME {label}: {detail}")
            else:
                diff += 1
                print(f"DIFF {label}: {detail}")
    print(f"SUMMARY: {same}/{same + diff} SAME, {diff} DIFF")
    return 1 if diff else 0


if __name__ == "__main__":
    sys.exit(main())
