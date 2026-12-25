#!/usr/bin/env python3
"""Live differential check of schematic label shape updates, spin angles, text/label looks,
rotation preservation on move, and 4-side sheet pins against KiCad 17.4.

Usage:
  python3 pkg/kicad_ipc/test/sch_label_text_diff.py BLOOD_SERVER [KICAD_CLI]
  python3 pkg/kicad_ipc/test/sch_label_text_diff.py --oracle-only [KICAD_CLI]
"""
from pathlib import Path
import os
import re
import struct
import subprocess
import sys
import tempfile
import time

from kipc import Client, fields, ld, one, varint

COMMON = "kiapi.common.commands."
SCH_TYPES = "type.googleapis.com/kiapi.schematic.types."

KOT_SCH_LOCAL_LABEL = 30
KOT_SCH_GLOBAL_LABEL = 31
KOT_SCH_HIER_LABEL = 32
KOT_SCH_TEXT = 27
KOT_SCH_SHEET = 37

DEFAULT_ORACLE = os.path.expanduser(
    "~/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli"
)


def num(key, value):
    return varint(key << 3) + varint(value)


def dbl(key, value):
    return varint((key << 3) | 1) + struct.pack("<d", float(value))


def xy(x_nm, y_nm):
    return num(1, x_nm) + num(2, y_nm)


def replace_field(data, key, value):
    return b"".join(
        ld(n, v) if w == 2 else num(n, v)
        for n, w, v in fields(data)
        if n != key
    ) + (num(key, value) if isinstance(value, int) else ld(key, value))


def drop_field(data, key):
    return b"".join(
        ld(n, v) if w == 2 else num(n, v)
        for n, w, v in fields(data)
        if n != key
    )


def text_attrs(size_nm=None, h_align=0, v_align=0, angle_deg=None, bold=False, italic=False):
    out = b""
    if h_align:
        out += num(2, h_align)
    if v_align:
        out += num(3, v_align)
    if angle_deg is not None:
        out += ld(4, dbl(1, angle_deg))
    if italic:
        out += num(7, 1)
    if bold:
        out += num(8, 1)
    if size_nm is not None:
        out += ld(14, xy(size_nm[0], size_nm[1]))
    return out


def common_text(text_str, pos_nm=None, attrs=b""):
    out = b""
    if pos_nm is not None:
        out += ld(2, xy(pos_nm[0], pos_nm[1]))
    if attrs:
        out += ld(3, attrs)
    out += ld(5, text_str)
    return out


def sch_field(name, value, pos_nm, v_align=3):
    attrs = text_attrs(size_nm=(1270000, 1270000), h_align=1, v_align=v_align)
    return ld(2, name) + ld(3, common_text(value, pos_nm, attrs)) + num(4, 1)


def decode_double(raw):
    return struct.unpack("<d", raw)[0]


def start_server(binary, sock, is_oracle):
    cmd = [binary, "api-server", "--socket", sock] if is_oracle else [binary, "--socket", sock]
    env = dict(os.environ)
    env["KICAD_API_TOKEN"] = ""
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env)
    for _ in range(200):
        if os.path.exists(sock):
            return proc
        if proc.poll() is not None:
            out, err = proc.communicate()
            raise RuntimeError(f"server {binary} exited {proc.returncode}: {err.decode(errors='replace')}")
        time.sleep(0.025)
    proc.kill()
    proc.wait()
    raise RuntimeError(f"server {binary} did not open socket {sock}")


def run_sequence(binary, is_oracle, work_dir):
    work_dir = Path(work_dir)
    work_dir.mkdir(parents=True, exist_ok=True)
    pro = work_dir / "test.kicad_pro"
    sch = work_dir / "test.kicad_sch"
    child = work_dir / "child.kicad_sch"
    pro.write_text('{"meta":{"filename":"test.kicad_pro","version":3}}\n')
    sch.write_text(
        '(kicad_sch\n'
        '  (version 20250114)\n'
        '  (generator "eeschema")\n'
        '  (generator_version "9.0")\n'
        '  (uuid "11111111-1111-4111-8111-111111111111")\n'
        '  (paper "A4")\n'
        '  (lib_symbols)\n'
        '  (sheet_instances (path "/" (page "1")))\n'
        ')\n'
    )
    child.write_text(
        '(kicad_sch\n'
        '  (version 20250114)\n'
        '  (generator "eeschema")\n'
        '  (generator_version "9.0")\n'
        '  (uuid "22222222-2222-4222-8222-222222222222")\n'
        '  (paper "A4")\n'
        '  (lib_symbols)\n'
        ')\n'
    )
    sock = str(work_dir / "ipc.sock")
    proc = start_server(binary, sock, is_oracle)
    try:
        cli = Client(sock)

        def ask(cmd, payload):
            st, words, _, body = cli.send(cmd, payload)
            assert st == "AS_OK", f"{cmd} failed status={st} words={words!r}"
            return body

        opened = ask(COMMON + "OpenDocument", num(1, 1) + ld(2, str(sch)))
        doc_spec = one(opened, 1)
        hdr = ld(1, doc_spec)

        def write(cmd, any_msg):
            tok = one(ask(COMMON + "BeginCommit", ld(1, hdr)), 1)
            res = ask(COMMON + cmd, ld(1, hdr) + ld(2, any_msg))
            row = one(res, 3)
            status = one(one(row, 1), 1)
            assert status == 1, f"{cmd} failed status={status} detail={one(row, 1)}"
            ask(COMMON + "EndCommit", ld(1, tok) + num(2, 1) + ld(4, hdr))
            return one(row, 2)

        # (a) Local, global, and hierarchical labels in all 4 directions (with custom size 2.54mm)
        spins = [(1, "LEFT"), (2, "UP"), (3, "RIGHT"), (4, "BOTTOM")]
        y = 20000000
        for kind_name, type_url, has_shape in [
            ("L", SCH_TYPES + "LocalLabel", False),
            ("G", SCH_TYPES + "GlobalLabel", True),
            ("H", SCH_TYPES + "HierarchicalLabel", True),
        ]:
            for spin_val, spin_tag in spins:
                lbl_name = f"{kind_name}_{spin_tag}"
                attrs = text_attrs(size_nm=(2540000, 2540000))
                body = ld(2, xy(30000000, y)) + ld(3, common_text(lbl_name, attrs=attrs)) + num(4, spin_val)
                if has_shape:
                    body += num(5, 5)  # SLSH_PASSIVE
                created = write("CreateItems", ld(1, type_url) + ld(2, body))
                if has_shape:
                    # Change only the shape, preserving the label's spin, position and style.
                    updated = replace_field(one(created, 2), 5, spin_val)
                    write("UpdateItems", ld(1, type_url) + ld(2, updated))
                y += 5080000

        # (b) SchematicText with custom size (2.0 x 2.0 mm), rotation (90 deg), alignment (HA_RIGHT=3, VA_TOP=1)
        t_attrs = text_attrs(size_nm=(2000000, 2000000), h_align=3, v_align=1, angle_deg=90.0)
        t_msg = ld(2, common_text("ROT_TEXT", pos_nm=(60000000, 30000000), attrs=t_attrs))
        created_text = write("CreateItems", ld(1, SCH_TYPES + "SchematicText") + ld(2, t_msg))

        # (c1) Move rotated SchematicText via read-modify-write (keeping attrs from CreateItems/GetItems -> preserves 90 deg, size, align)
        t_pb = one(created_text, 2)
        t_inner = one(t_pb, 2)
        t_moved_inner = replace_field(t_inner, 2, xy(65000000, 35000000))
        t_moved = replace_field(t_pb, 2, t_moved_inner)
        write("UpdateItems", ld(1, SCH_TYPES + "SchematicText") + ld(2, t_moved))

        # (c2) Create a rotated LocalLabel (SLSS_UP=2 -> 90 deg) and move it via read-modify-write (preserving spin_style=2)
        rot_lbl = ld(2, xy(70000000, 20000000)) + ld(3, common_text("MOVE_ROT_LBL")) + num(4, 2)
        created_lbl = write("CreateItems", ld(1, SCH_TYPES + "LocalLabel") + ld(2, rot_lbl))
        lbl_pb = one(created_lbl, 2)
        lbl_moved = replace_field(lbl_pb, 2, xy(75000000, 25000000))
        write("UpdateItems", ld(1, SCH_TYPES + "LocalLabel") + ld(2, lbl_moved))

        # (d) SheetSymbol with 4 SheetPins on all 4 sides (SHS_LEFT=1, SHS_RIGHT=2, SHS_TOP=3, SHS_BOTTOM=4).
        # Pass explicit host spin_style ([3, 1, 4, 2][side - 1], matching kedit.rs:1126): when spin_style
        # is omitted on CreateItems, KiCad 17.4 reports spin=1 live for vertical pins but spin=4 on reopen.
        sx, sy, sw, sh = 100000000, 30000000, 30480000, 20320000
        name_f = sch_field("Sheetname", "ChildSheet", (sx, sy - 711200), 3)
        file_f = sch_field("Sheetfile", "child.kicad_sch", (sx, sy + sh + 584200), 1)
        pins = [
            (1, "PIN_L", (sx, sy + 5080000)),
            (2, "PIN_R", (sx + sw, sy + 5080000)),
            (3, "PIN_T", (sx + 10160000, sy)),
            (4, "PIN_B", (sx + 10160000, sy + sh)),
        ]
        sheet = ld(2, xy(sx, sy)) + ld(3, xy(sw, sh)) + ld(7, name_f) + ld(8, file_f)
        for side_val, pname, ppos in pins:
            pin_spin = [3, 1, 4, 2][side_val - 1]
            pin_msg = (
                ld(2, xy(ppos[0], ppos[1]))
                + ld(3, common_text(pname))
                + num(4, pin_spin)
                + num(5, 1)
                + num(6, side_val)
            )
            sheet += ld(10, pin_msg)
        write("CreateItems", ld(1, SCH_TYPES + "SheetSymbol") + ld(2, sheet))

        ask(COMMON + "SaveDocument", hdr)
        saved_text = sch.read_text()

        # Re-read via GetItems to compare wire representation too
        got = {}
        for kot, tag in [
            (KOT_SCH_LOCAL_LABEL, "local"),
            (KOT_SCH_GLOBAL_LABEL, "global"),
            (KOT_SCH_HIER_LABEL, "hier"),
            (KOT_SCH_TEXT, "text"),
            (KOT_SCH_SHEET, "sheet"),
        ]:
            resp = ask(COMMON + "GetItems", ld(1, hdr) + num(2, kot))
            got[tag] = [v for n, _, v in fields(resp) if n == 3]
        return saved_text, got
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=3)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()


def _iter_sexpr_blocks(text, kinds):
    """Yield (kind, name, block_text) for every balanced (kind "name" ...) form."""
    targets = set(kinds)
    i, n = 0, len(text)
    while i < n:
        if text[i] == "(":
            j = i + 1
            while j < n and text[j].isspace():
                j += 1
            k = j
            while k < n and not text[k].isspace() and text[k] not in "()\"":
                k += 1
            head = text[j:k]
            if head in targets:
                depth, p, in_str, esc = 0, i, False, False
                while p < n:
                    ch = text[p]
                    if in_str:
                        if esc:
                            esc = False
                        elif ch == "\\":
                            esc = True
                        elif ch == '"':
                            in_str = False
                    else:
                        if ch == '"':
                            in_str = True
                        elif ch == "(":
                            depth += 1
                        elif ch == ")":
                            depth -= 1
                            if depth == 0:
                                block = text[i : p + 1]
                                nm = re.match(r'\(\S+\s+"((?:[^"\\]|\\.)*)"', block)
                                if nm:
                                    yield head, nm.group(1), block
                                break
                    p += 1
        i += 1


def extract_saved_items(sch_text):
    """Extract (kind, name) -> (angle, size, justify, shape) from saved .kicad_sch."""
    items = {}
    for kind, name, body in _iter_sexpr_blocks(
        sch_text, ("label", "global_label", "hierarchical_label", "text", "pin")
    ):
        at_m = re.search(r'\(at\s+[-0-9.]+\s+[-0-9.]+\s+([-0-9.]+)\)', body)
        sz_m = re.search(r'\(size\s+([-0-9.]+)\s+([-0-9.]+)\)', body)
        j_m = re.search(r'\(justify\s+([^)]+)\)', body)
        ang = float(at_m.group(1)) if at_m else None
        sz = (float(sz_m.group(1)), float(sz_m.group(2))) if sz_m else None
        just = " ".join(j_m.group(1).split()) if j_m else ""
        shape = re.search(r'\(shape\s+(\w+)\)', body)
        items[(kind, name)] = (ang, sz, just, shape.group(1) if shape else None)
    return items


def summarize_wire(got):
    out = {}
    for tag in ("local", "global", "hier"):
        for any_msg in got[tag]:
            msg = one(any_msg, 2)
            t = one(msg, 3)
            name = one(t, 5).decode()
            spin = one(msg, 4) if any(n == 4 for n, _, _ in fields(msg)) else 0
            attrs = one(t, 3) if any(n == 3 for n, _, _ in fields(t)) else b""
            sz = one(attrs, 14) if attrs and any(n == 14 for n, _, _ in fields(attrs)) else b""
            sx = one(sz, 1) if sz and any(n == 1 for n, _, _ in fields(sz)) else 0
            sy = one(sz, 2) if sz and any(n == 2 for n, _, _ in fields(sz)) else 0
            out[(tag, name)] = {"spin": spin, "size": (sx, sy)}
            if tag != "local":
                out[(tag, name)]["shape"] = one(msg, 5, 0)
    for any_msg in got["text"]:
        msg = one(any_msg, 2)
        t = one(msg, 2)
        name = one(t, 5).decode()
        attrs = one(t, 3) if any(n == 3 for n, _, _ in fields(t)) else b""
        ha = one(attrs, 2) if attrs and any(n == 2 for n, _, _ in fields(attrs)) else 0
        va = one(attrs, 3) if attrs and any(n == 3 for n, _, _ in fields(attrs)) else 0
        ang_m = one(attrs, 4) if attrs and any(n == 4 for n, _, _ in fields(attrs)) else b""
        ang = decode_double(one(ang_m, 1)) if ang_m and any(n == 1 for n, _, _ in fields(ang_m)) else 0.0
        sz = one(attrs, 14) if attrs and any(n == 14 for n, _, _ in fields(attrs)) else b""
        sx = one(sz, 1) if sz and any(n == 1 for n, _, _ in fields(sz)) else 0
        sy = one(sz, 2) if sz and any(n == 2 for n, _, _ in fields(sz)) else 0
        out[("text", name)] = {"size": (sx, sy), "angle": round(ang, 3), "ha": ha, "va": va}
    for any_msg in got["sheet"]:
        msg = one(any_msg, 2)
        for n, _, v in fields(msg):
            if n != 10:
                continue
            pname = one(one(v, 3), 5).decode()
            spin = one(v, 4) if any(k == 4 for k, _, _ in fields(v)) else 0
            side = one(v, 6) if any(k == 6 for k, _, _ in fields(v)) else 0
            out[("pin", pname)] = {"side": side, "spin": spin}
    return out


def main():
    args = sys.argv[1:]
    if not args:
        print(__doc__)
        return 2
    oracle_only = args[0] == "--oracle-only"
    if oracle_only:
        oracle = args[1] if len(args) > 1 else os.environ.get("KICAD_ORACLE_CLI", DEFAULT_ORACLE)
        with tempfile.TemporaryDirectory() as tmp:
            o_sch, o_got = run_sequence(oracle, True, Path(tmp) / "oracle")
            print("=== KiCad 17.4 saved .kicad_sch items ===")
            for k, v in sorted(extract_saved_items(o_sch).items()):
                print(f"  {k}: angle={v[0]} size={v[1]} justify={v[2]!r} shape={v[3]!r}")
            print("=== KiCad 17.4 GetItems wire summary ===")
            for k, v in sorted(summarize_wire(o_got).items()):
                print(f"  {k}: {v}")
        return 0

    blood = args[0]
    oracle = args[1] if len(args) > 1 else os.environ.get("KICAD_ORACLE_CLI", DEFAULT_ORACLE)
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        (tmp / "oracle").mkdir()
        (tmp / "blood").mkdir()
        o_sch, o_got = run_sequence(oracle, True, tmp / "oracle")
        b_sch, b_got = run_sequence(blood, False, tmp / "blood")
        o_saved = extract_saved_items(o_sch)
        b_saved = extract_saved_items(b_sch)
        o_wire = summarize_wire(o_got)
        b_wire = summarize_wire(b_got)

        diffs = []
        for k in sorted(set(o_saved) | set(b_saved)):
            if o_saved.get(k) != b_saved.get(k):
                diffs.append(f"SAVED {k}: oracle={o_saved.get(k)} blood={b_saved.get(k)}")
        for k in sorted(set(o_wire) | set(b_wire)):
            if o_wire.get(k) != b_wire.get(k):
                diffs.append(f"WIRE  {k}: oracle={o_wire.get(k)} blood={b_wire.get(k)}")
        if diffs:
            print("FAIL sch_label_text_diff:")
            for d in diffs:
                print(" ", d)
            return 1
        print(
            f"PASS sch_label_text_diff: {len(o_saved)} saved .kicad_sch items and "
            f"{len(o_wire)} GetItems wire records match KiCad 17.4 identically!"
        )
        return 0


if __name__ == "__main__":
    sys.exit(main())
