#!/usr/bin/env python3
"""Differential VRML 2.0 (.wrl) parity checker: blood-kicad-cli vs KiCad 17.4.

Evaluates nested VRML 2.0 Transform nodes (translation, rotation, scale) and
compares world-space 3D bounding boxes and shape counts against KiCad 17.4.
"""

import argparse
import math
import os
import re
import subprocess
import sys
import tempfile
import time


def mat_ident():
    return [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]


def mat_mul(a, b):
    return [
        [sum(a[i][k] * b[k][j] for k in range(4)) for j in range(4)]
        for i in range(4)
    ]


def mat_trans(tx, ty, tz):
    m = mat_ident()
    m[0][3], m[1][3], m[2][3] = tx, ty, tz
    return m


def mat_scale(sx, sy, sz):
    m = mat_ident()
    m[0][0], m[1][1], m[2][2] = sx, sy, sz
    return m


def mat_rot(ax, ay, az, ang):
    ln = math.sqrt(ax * ax + ay * ay + az * az)
    if ln < 1e-12 or abs(ang) < 1e-12:
        return mat_ident()
    x, y, z = ax / ln, ay / ln, az / ln
    c = math.cos(ang)
    s = math.sin(ang)
    t = 1.0 - c
    return [
        [t * x * x + c, t * x * y - s * z, t * x * z + s * y, 0.0],
        [t * x * y + s * z, t * y * y + c, t * y * z - s * x, 0.0],
        [t * x * z - s * y, t * y * z + s * x, t * z * z + c, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]


def apply_mat(m, x, y, z):
    return (
        m[0][0] * x + m[0][1] * y + m[0][2] * z + m[0][3],
        m[1][0] * x + m[1][1] * y + m[1][2] * z + m[1][3],
        m[2][0] * x + m[2][1] * y + m[2][2] * z + m[2][3],
    )


TOKEN_RE = re.compile(r'#[^\n]*|"[^"]*"|[{}\[\]]|[^\s,{}\[\]]+')


def parse_vrml_world_bbox(text: str):
    """Parse VRML 2.0 Transform hierarchy and return (verts, faces, shapes, bbox)."""
    tokens = [t for t in TOKEN_RE.findall(text) if not t.startswith("#")]
    n = len(tokens)
    pos = 0
    defs = {}
    min_p = [float("inf"), float("inf"), float("inf")]
    max_p = [float("-inf"), float("-inf"), float("-inf")]
    total_verts = 0
    total_faces = 0
    total_shapes = 0

    def update_pt(x, y, z):
        nonlocal total_verts
        total_verts += 1
        if x < min_p[0]: min_p[0] = x
        if y < min_p[1]: min_p[1] = y
        if z < min_p[2]: min_p[2] = z
        if x > max_p[0]: max_p[0] = x
        if y > max_p[1]: max_p[1] = y
        if z > max_p[2]: max_p[2] = z

    def skip_value():
        nonlocal pos
        if pos >= n:
            return
        t = tokens[pos]
        if t == "DEF":
            pos += 2  # skip DEF + name
            if pos < n:
                pos += 1  # skip Type
                if pos < n and tokens[pos] == "{":
                    skip_value()
            return
        if t == "USE":
            pos += 2
            return
        if t == "{":
            depth = 1
            pos += 1
            while pos < n and depth > 0:
                if tokens[pos] == "{": depth += 1
                elif tokens[pos] == "}": depth -= 1
                pos += 1
            return
        if t == "[":
            depth = 1
            pos += 1
            while pos < n and depth > 0:
                if tokens[pos] == "[": depth += 1
                elif tokens[pos] == "]": depth -= 1
                pos += 1
            return
        # Check for node value: Type { ... }
        if pos + 1 < n and tokens[pos + 1] == "{":
            pos += 1
            skip_value()
            return
        pos += 1

    def parse_node(cur_mat):
        nonlocal pos, total_faces, total_shapes
        if pos >= n:
            return
        def_name = None
        if tokens[pos] == "DEF":
            pos += 1
            if pos < n:
                def_name = tokens[pos]
                pos += 1
        elif tokens[pos] == "USE":
            pos += 1
            if pos < n:
                uname = tokens[pos]
                pos += 1
                if uname in defs:
                    pts, fcnt = defs[uname]
                    total_faces += fcnt
                    total_shapes += 1
                    for px, py, pz in pts:
                        wx, wy, wz = apply_mat(cur_mat, px, py, pz)
                        update_pt(wx, wy, wz)
            return
        if pos >= n:
            return
        ntype = tokens[pos]
        pos += 1
        if pos >= n or tokens[pos] != "{":
            return
        pos += 1  # consume '{'

        if ntype == "Transform" or ntype == "Group":
            trans = (0.0, 0.0, 0.0)
            rot = (0.0, 0.0, 1.0, 0.0)
            scl = (1.0, 1.0, 1.0)
            child_spans = []
            while pos < n and tokens[pos] != "}":
                field = tokens[pos]
                pos += 1
                if field == "translation" and pos + 2 < n:
                    trans = (float(tokens[pos]), float(tokens[pos + 1]), float(tokens[pos + 2]))
                    pos += 3
                elif field == "rotation" and pos + 3 < n:
                    rot = (float(tokens[pos]), float(tokens[pos + 1]), float(tokens[pos + 2]), float(tokens[pos + 3]))
                    pos += 4
                elif field == "scale" and pos + 2 < n:
                    scl = (float(tokens[pos]), float(tokens[pos + 1]), float(tokens[pos + 2]))
                    pos += 3
                elif field in ("center", "bboxCenter", "bboxSize") and pos + 2 < n:
                    pos += 3
                elif field == "scaleOrientation" and pos + 3 < n:
                    pos += 4
                elif field == "children":
                    start = pos
                    skip_value()
                    child_spans.append((start, pos))
                else:
                    skip_value()
            if pos < n and tokens[pos] == "}":
                pos += 1
            local = mat_mul(mat_trans(*trans), mat_mul(mat_rot(*rot), mat_scale(*scl)))
            next_mat = mat_mul(cur_mat, local)
            saved_pos = pos
            for c_start, c_end in child_spans:
                pos = c_start
                if pos < c_end and tokens[pos] == "[":
                    pos += 1
                    while pos < c_end - 1 and tokens[pos] != "]":
                        parse_node(next_mat)
                else:
                    parse_node(next_mat)
            pos = saved_pos
        elif ntype == "Shape":
            total_shapes += 1
            pts = []
            fcnt = 0
            while pos < n and tokens[pos] != "}":
                field = tokens[pos]
                pos += 1
                if field == "geometry":
                    g_pts, g_f = parse_geometry()
                    pts.extend(g_pts)
                    fcnt += g_f
                else:
                    skip_value()
            if pos < n and tokens[pos] == "}":
                pos += 1
            if def_name:
                defs[def_name] = (pts, fcnt)
            total_faces += fcnt
            for px, py, pz in pts:
                wx, wy, wz = apply_mat(cur_mat, px, py, pz)
                update_pt(wx, wy, wz)
        else:
            depth = 1
            while pos < n and depth > 0:
                if tokens[pos] == "{": depth += 1
                elif tokens[pos] == "}": depth -= 1
                pos += 1

    def parse_geometry():
        nonlocal pos
        if pos >= n:
            return [], 0
        if tokens[pos] == "DEF":
            pos += 2
        elif tokens[pos] == "USE":
            pos += 2
            return [], 0
        if pos >= n:
            return [], 0
        pos += 1  # geometry type
        if pos >= n or tokens[pos] != "{":
            return [], 0
        pos += 1
        pts = []
        fcnt = 0
        while pos < n and tokens[pos] != "}":
            field = tokens[pos]
            pos += 1
            if field == "coord":
                if pos < n and tokens[pos] == "DEF":
                    pos += 2
                if pos < n and tokens[pos] == "Coordinate":
                    pos += 1
                if pos < n and tokens[pos] == "{":
                    pos += 1
                    while pos < n and tokens[pos] != "}":
                        cf = tokens[pos]
                        pos += 1
                        if cf == "point" and pos < n and tokens[pos] == "[":
                            pos += 1
                            nums = []
                            while pos < n and tokens[pos] != "]":
                                try:
                                    nums.append(float(tokens[pos]))
                                except ValueError:
                                    pass
                                pos += 1
                            if pos < n and tokens[pos] == "]":
                                pos += 1
                            for i in range(0, len(nums) - 2, 3):
                                pts.append((nums[i], nums[i + 1], nums[i + 2]))
                        else:
                            skip_value()
                    if pos < n and tokens[pos] == "}":
                        pos += 1
            elif field == "coordIndex" and pos < n and tokens[pos] == "[":
                pos += 1
                while pos < n and tokens[pos] != "]":
                    if tokens[pos] == "-1":
                        fcnt += 1
                    pos += 1
                if pos < n and tokens[pos] == "]":
                    pos += 1
            else:
                skip_value()
        if pos < n and tokens[pos] == "}":
            pos += 1
        return pts, fcnt

    root = mat_ident()
    while pos < n:
        before = pos
        parse_node(root)
        if pos == before:
            pos += 1

    bbox = None if total_verts == 0 else (min_p[0], min_p[1], min_p[2], max_p[0], max_p[1], max_p[2])
    return (total_verts, total_faces, total_shapes, bbox)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("blood_cli")
    ap.add_argument("boards", nargs="+")
    ap.add_argument("--units", default="mm")
    ap.add_argument("--tol", type=float, default=0.5, help="bbox tolerance in output units")
    ap.add_argument(
        "--kicad-cli",
        default=os.path.expanduser("~/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli"),
    )
    args = ap.parse_args()

    ok = 0
    total = 0
    with tempfile.TemporaryDirectory(prefix="vrml-diff-") as tmp:
        for board in args.boards:
            total += 1
            ko = os.path.join(tmp, f"k_{total}.wrl")
            bo = os.path.join(tmp, f"b_{total}.wrl")
            t0 = time.monotonic()
            kr = subprocess.run([args.kicad_cli, "pcb", "export", "vrml", "--units", args.units, "-o", ko, board], capture_output=True, text=True)
            kt = (time.monotonic() - t0) * 1000
            t0 = time.monotonic()
            br = subprocess.run([args.blood_cli, "pcb", "export", "vrml", "--units", args.units, "-o", bo, board], capture_output=True, text=True)
            bt = (time.monotonic() - t0) * 1000
            if kr.returncode != 0 or br.returncode != 0:
                print(f"ERR  {os.path.basename(board)}: k_rc={kr.returncode} b_rc={br.returncode}")
                continue
            kv, kf, ks, kb = parse_vrml_world_bbox(open(ko).read())
            bv, bf, bs, bb = parse_vrml_world_bbox(open(bo).read())
            if kb is None or bb is None or bv == 0 or bf == 0:
                print(f"FAIL {os.path.basename(board)}: empty geometry blood({bv}v/{bf}f) vs kicad({kv}v/{kf}f)")
                continue
            deltas = [abs(a - b) for a, b in zip(kb, bb)]
            max_d = max(deltas)
            if max_d <= args.tol:
                ok += 1
                print(f"PASS {os.path.basename(board)}: max_bbox_diff={max_d:.4f} {args.units} shapes={bs}/{ks} ({bt:.0f}ms vs {kt:.0f}ms)")
            else:
                print(
                    f"FAIL {os.path.basename(board)}: max_bbox_diff={max_d:.4f} {args.units} "
                    f"blood={[round(x, 3) for x in bb]} kicad={[round(x, 3) for x in kb]} shapes={bs}/{ks}"
                )
    print(f"Summary: {ok}/{total} passed (tol={args.tol} {args.units})")
    return 0 if ok == total else 1


if __name__ == "__main__":
    sys.exit(main())
