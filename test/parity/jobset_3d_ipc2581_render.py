#!/usr/bin/env python3
"""Setting-by-setting `jobset run` parity vs KiCad 17.4 for 3D, IPC-2581, and render jobs.

Usage: jobset_3d_ipc2581_render.py BLOOD_CLI PROJECT.kicad_pro [--only WORD] [-v]

Runs with BLOOD_KICAD_NO_BRIDGE=1 so any accidental bridge delegation fails loudly.
Compares exit codes, emitted filenames, and output structure/content:
  - pcb_export_ipc2581: exact XML content (timestamps/generator normalized) and ZIP members
  - pcb_render: exact exit code, filenames, PNG/JPEG magic, and pixel dimensions (W x H)
  - pcb_export_3d (step, stl, glb, ply, vrml): exact exit code, filenames, and format headers
"""
import io, json, os, re, shutil, struct, subprocess, sys, tempfile, zipfile
from pathlib import Path

HOME = os.path.expanduser("~")
KICAD = os.environ.get("KICAD_CLI", HOME + "/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli")

IPC2581_CASES = [
    ("default", {}),
    ("named", {"output_filename": "custom-ipc.xml"}),
    ("units_in", {"units": "in"}),
    ("precision_4", {"precision": 4}),
    ("version_B", {"version": "B"}),
    ("ref_des_omit", {"ref_des": "omit"}),
    ("compress", {"compress": True}),
    ("bom_rev", {"bom_rev": "REV2"}),
    ("net_names_anon", {"net_names": "anonymize"}),
    ("data_set_bom", {"data_set": "bom"}),
    ("data_set_stackup", {"data_set": "stackup"}),
    ("data_set_fab", {"data_set": "fabrication"}),
    ("data_set_asm", {"data_set": "assembly"}),
    ("data_set_test", {"data_set": "test"}),
    ("data_set_stencil", {"data_set": "stencil"}),
    ("sections_bom", {"sections": "B"}),
    ("custom_no_opt", {"custom_sections": True}),
    ("bom_cols", {
        "field_bom_map.mfg": "Manufacturer",
        "field_bom_map.mfg_pn": "MPN",
        "field_bom_map.dist": "Distributor",
        "field_bom_map.dist_pn": "DPN",
        "field_bom_map.internal_id": "SKU",
    }),
]

RENDER_CASES = [
    ("png_default", {"width": 320, "height": 200, "format": "png"}),
    ("jpg_default", {"width": 320, "height": 200, "format": "jpeg"}),
    ("named_png", {"width": 320, "height": 200, "format": "png", "output_filename": "front-view.png"}),
    ("side_bottom", {"width": 320, "height": 200, "format": "png", "side": "bottom"}),
    ("side_left", {"width": 320, "height": 200, "format": "png", "side": "left"}),
    ("side_right", {"width": 320, "height": 200, "format": "png", "side": "right"}),
    ("side_front", {"width": 320, "height": 200, "format": "png", "side": "front"}),
    ("side_back", {"width": 320, "height": 200, "format": "png", "side": "back"}),
    ("opaque_persp", {"width": 320, "height": 200, "format": "png", "bg_style": "opaque", "perspective": True, "floor": True}),
    ("rotate_zoom", {"width": 320, "height": 200, "format": "png", "rotation_x": -45.0, "rotation_z": 45.0, "zoom": 1.2}),
    ("pan_pivot", {"width": 320, "height": 200, "format": "png", "pan_x": 1.0, "pivot_x": -1.0, "light_side_elevation": 45}),
    ("missing_size", {"format": "png"}),
]

SOLID_3D_CASES = [
    ("step_default", {"format": "step"}),
    ("step_named", {"format": "step", "output_filename": "board-custom.step"}),
    ("step_no_dnp", {"format": "step", "include_dnp": False}),
    ("stl_default", {"format": "stl"}),
    ("glb_default", {"format": "glb"}),
    ("ply_default", {"format": "ply"}),
    ("vrml_default", {"format": "vrml"}),
    ("vrml_mm", {"format": "vrml", "vrml_units": "mm"}),
]


def norm_ipc2581(data: bytes) -> bytes:
    text = data.decode("utf-8", errors="replace")
    text = re.sub(r'date[Tt]ime="[^"]*"', 'dateTime="DATE"', text)
    text = re.sub(r'origination="[^"]*"', 'origination="DATE"', text)
    text = re.sub(r'lastChange="[^"]*"', 'lastChange="DATE"', text)
    text = re.sub(r'softwareVersion="[^"]*"', 'softwareVersion="VER"', text)
    text = re.sub(r'<SoftwarePackage name="[^"]*" revision="[^"]*" vendor="[^"]*">', '<SoftwarePackage name="KICAD" revision="VER" vendor="VENDOR">', text)
    text = re.sub(r'<CadProperty name="Date" value="[^"]*"/>', '<CadProperty name="Date" value="DATE"/>', text)
    return text.encode("utf-8")


def img_info(data: bytes):
    if data[:8] == b"\x89PNG\r\n\x1a\n" and len(data) >= 24:
        w, h = struct.unpack(">II", data[16:24])
        return ("png", w, h)
    if data[:2] == b"\xff\xd8":
        i = 2
        while i + 9 < len(data):
            if data[i] != 0xFF:
                break
            marker = data[i + 1]
            if marker in (0xC0, 0xC1, 0xC2):
                h, w = struct.unpack(">HH", data[i + 5:i + 9])
                return ("jpeg", w, h)
            seg_len = struct.unpack(">H", data[i + 2:i + 4])[0]
            i += 2 + seg_len
        return ("jpeg", 0, 0)
    return ("unknown", 0, 0)


def check_3d_magic(name: str, data: bytes) -> bool:
    low = name.lower()
    if low.endswith(".step") or low.endswith(".stp"):
        return data.startswith(b"ISO-10303-21;")
    if low.endswith(".stl"):
        return len(data) >= 84
    if low.endswith(".glb"):
        return data[:4] == b"glTF"
    if low.endswith(".ply"):
        return data.startswith(b"ply\n") or data.startswith(b"ply\r\n")
    if low.endswith(".wrl"):
        return data.startswith(b"#VRML V2.0 utf8")
    return len(data) > 0


def run_one_job(cli: str, proj: str, kind: str, settings: dict, workdir: Path, env: dict):
    out_dir = workdir / "out"
    out_dir.mkdir(parents=True, exist_ok=True)
    job = {
        "jobs": [{"id": "j1", "type": kind, "settings": settings}],
        "outputs": [{
            "id": "o1",
            "type": "folder",
            "settings": {"output_path": str(out_dir)},
            "jobs": [{"id": "j1"}],
        }],
    }
    jf = workdir / "test.kicad_jobset"
    jf.write_text(json.dumps(job, indent=2))
    r = subprocess.run([cli, "jobset", "run", "-f", str(jf), proj], capture_output=True, text=True, env=env)
    files = {}
    if out_dir.exists():
        for p in sorted(out_dir.rglob("*")):
            if p.is_file():
                files[str(p.relative_to(out_dir))] = p.read_bytes()
    return r.returncode, files, r.stderr


def main():
    args = sys.argv[1:]
    only = ""
    verbose = False
    pos = []
    i = 0
    while i < len(args):
        if args[i] == "--only" and i + 1 < len(args):
            only = args[i + 1]
            i += 2
        elif args[i] == "-v":
            verbose = True
            i += 1
        else:
            pos.append(args[i])
            i += 1
    if len(pos) < 2:
        print("usage: jobset_3d_ipc2581_render.py BLOOD_CLI PROJECT.kicad_pro [--only WORD] [-v]", file=sys.stderr)
        return 2
    blood_cli, proj = pos[0], pos[1]
    env = {k: v for k, v in os.environ.items() if k != "BLOOD_KICAD_BRIDGE"}
    env["BLOOD_KICAD_NO_BRIDGE"] = "1"

    all_cases = (
        [("pcb_export_ipc2581", n, s) for n, s in IPC2581_CASES]
        + [("pcb_render", n, s) for n, s in RENDER_CASES]
        + [("pcb_export_3d", n, s) for n, s in SOLID_3D_CASES]
    )
    if only:
        all_cases = [c for c in all_cases if only in f"{c[0]}:{c[1]}"]

    passed = 0
    failed = 0
    with tempfile.TemporaryDirectory(prefix="jobset3d-") as td:
        root = Path(td)
        for kind, name, settings in all_cases:
            tag = f"{kind}:{name}"
            rk, fk, ek = run_one_job(KICAD, proj, kind, settings, root / f"k_{kind}_{name}", env)
            rb, fb, eb = run_one_job(blood_cli, proj, kind, settings, root / f"b_{kind}_{name}", env)
            err = ""
            if rk != rb:
                err = f"rc K={rk} B={rb} (B stderr: {eb.strip()[:120]})"
            elif sorted(fk.keys()) != sorted(fb.keys()):
                err = f"files K={sorted(fk.keys())} B={sorted(fb.keys())}"
            elif rk == 0:
                if kind == "pcb_export_ipc2581":
                    for fn in fk:
                        if fn.endswith(".zip"):
                            with zipfile.ZipFile(io.BytesIO(fk[fn])) as zk, zipfile.ZipFile(io.BytesIO(fb[fn])) as zb:
                                if sorted(zk.namelist()) != sorted(zb.namelist()):
                                    err = f"zip members differ: {zk.namelist()} vs {zb.namelist()}"
                                    break
                                for m in zk.namelist():
                                    if norm_ipc2581(zk.read(m)) != norm_ipc2581(zb.read(m)):
                                        err = f"zip member {m} content differs"
                                        break
                        elif norm_ipc2581(fk[fn]) != norm_ipc2581(fb[fn]):
                            err = f"{fn} XML content differs"
                            break
                elif kind == "pcb_render":
                    for fn in fk:
                        ik, ib = img_info(fk[fn]), img_info(fb[fn])
                        if ik != ib:
                            err = f"{fn} image info K={ik} B={ib}"
                            break
                elif kind == "pcb_export_3d":
                    for fn in fk:
                        if not check_3d_magic(fn, fb[fn]):
                            err = f"{fn} bad 3D header ({fb[fn][:16]!r})"
                            break
            if err:
                failed += 1
                print(f"FAIL {tag}: {err}")
            else:
                passed += 1
                if verbose:
                    print(f"PASS {tag} (rc={rb}, files={sorted(fb.keys())})")
    print(f"SUMMARY: {passed}/{passed + failed} passed, {failed} failed")
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
