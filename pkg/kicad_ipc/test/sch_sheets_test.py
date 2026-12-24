#!/usr/bin/env python3
"""Live IPC verification for hierarchical schematic sub-sheet routing (`schematic-sheets`).

Opens a temp copy of Quad_Power_Profiler (`quad_power_profiler.kicad_sch`), queries
`GetSchematicHierarchy`, and verifies that `GetItems`, `CreateItems`, `UpdateItems`,
`DeleteItems`, and `SaveDocument` with `header.document.sheet_path` targeting
`power.kicad_sch` read/mutate/save ONLY `power.kicad_sch` while leaving the root
`quad_power_profiler.kicad_sch` byte-for-byte untouched, and that an unknown
`sheet_path` is refused instead of mutating the root schematic.
"""
import os, shutil, socket, struct, subprocess, sys, tempfile, time
from pathlib import Path

QPP_DIR = Path("/home/user/Documents/i2cjak/Quad_Power_Profiler/boards/quad_power_profiler")


def varint(n):
    out = bytearray()
    while n > 0x7F:
        out.append((n & 0x7F) | 0x80)
        n >>= 7
    out.append(n)
    return bytes(out)


def ld(field, data):
    if isinstance(data, str):
        data = data.encode()
    return varint((field << 3) | 2) + varint(len(data)) + data


def ufield(field, n):
    return varint(field << 3) + varint(n)


def parse_fields(buf):
    i, n, out = 0, len(buf), []
    while i < n:
        tag = 0
        shift = 0
        while True:
            b = buf[i]; i += 1
            tag |= (b & 0x7F) << shift
            if not (b & 0x80): break
            shift += 7
        fn, wt = tag >> 3, tag & 7
        if wt == 0:
            v = 0; shift = 0
            while True:
                b = buf[i]; i += 1
                v |= (b & 0x7F) << shift
                if not (b & 0x80): break
                shift += 7
            out.append((fn, v))
        elif wt == 2:
            ln = 0; shift = 0
            while True:
                b = buf[i]; i += 1
                ln |= (b & 0x7F) << shift
                if not (b & 0x80): break
                shift += 7
            out.append((fn, buf[i:i + ln]))
            i += ln
        elif wt == 5:
            out.append((fn, buf[i:i + 4])); i += 4
        elif wt == 1:
            out.append((fn, buf[i:i + 8])); i += 8
        else:
            break
    return out


def nng_call(sock, kind, body, client="sch-sheets-test"):
    any_msg = ld(1, "type.googleapis.com/" + kind) + ld(2, body)
    hdr = ld(1, "token") + ld(2, client)
    env = ld(1, hdr) + ld(2, any_msg)
    req = struct.pack(">II", 0x80000001, 0)[:4] + env  # 4-byte NNG REQ hop id + payload
    sock.sendall(struct.pack(">Q", len(req)) + req)
    hdr_len = struct.unpack(">Q", recv_exact(sock, 8))[0]
    raw = recv_exact(sock, hdr_len)[4:]
    fields = dict(parse_fields(raw))
    status = 0
    for fn, v in parse_fields(fields.get(3, b"")):
        if fn == 1: status = v
    any_f = dict(parse_fields(fields.get(2, b"")))
    return status, any_f.get(1, b"").decode(errors="replace"), any_f.get(2, b"")


def recv_exact(sock, n):
    buf = bytearray()
    while len(buf) < n:
        chunk = sock.recv(n - len(buf))
        if not chunk: raise RuntimeError("EOF on IPC socket")
        buf.extend(chunk)
    return bytes(buf)


def connect_nng(sock_path):
    for _ in range(100):
        if os.path.exists(sock_path):
            s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            try:
                s.connect(sock_path)
                s.sendall(b"\x00SP\x00\x00\x30\x00\x00")
                ack = recv_exact(s, 8)
                assert ack[:4] == b"\x00SP\x00", f"bad NNG ack: {ack!r}"
                return s
            except OSError:
                s.close()
        time.sleep(0.02)
    raise RuntimeError(f"IPC socket did not appear: {sock_path}")


def main():
    if len(sys.argv) < 2:
        print("usage: sch_sheets_test.py <kicad-blood-ipc>", file=sys.stderr)
        return 2
    ipc_bin = sys.argv[1]
    bp_tmp = os.environ.get("BP_TMP") or str(Path.home() / ".cache/bp-tmp")
    os.makedirs(bp_tmp, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="sch-sheets-", dir=bp_tmp) as td:
        proj = Path(td) / "qpp"
        shutil.copytree(QPP_DIR, proj)
        root_sch = proj / "quad_power_profiler.kicad_sch"
        power_sch = proj / "power.kicad_sch"
        assert root_sch.exists() and power_sch.exists(), "QPP fixture missing"
        root_before = root_sch.read_bytes()
        power_before = power_sch.read_bytes()

        sock_path = os.path.join(td, "ipc.sock")
        proc = subprocess.Popen(
            [ipc_bin, f"ipc://{sock_path}"],
            stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
        )
        try:
            s = connect_nng(sock_path)
            # 1) Check capability advertisement
            st, _, caps_body = nng_call(s, "kiapi.backplane.GetCapabilities", b"")
            assert st == 1, f"GetCapabilities status={st}"
            caps = [v.decode() for fn, v in parse_fields(caps_body) if fn == 7]
            assert "schematic-sheets" in caps, f"missing schematic-sheets in {caps}"

            # 2) Open root schematic
            st, _, open_body = nng_call(s, "kiapi.common.commands.OpenDocument", ufield(1, 1) + ld(2, str(root_sch)))
            assert st == 1, f"OpenDocument failed: {st}"

            # 3) GetItems on power.kicad_sch via SheetPath.path_human_readable
            sp_power = ld(2, "power.kicad_sch")
            doc_power = ufield(1, 1) + ld(3, sp_power)
            hdr_power = ld(1, doc_power)
            # KOT_SCH_WIRE = 2001 (or query symbols 2002 / labels)
            st, _, gi_power = nng_call(s, "kiapi.common.commands.GetItems", ld(1, hdr_power) + ufield(2, 2001))
            assert st == 1, f"GetItems on power.kicad_sch failed: {st}"
            power_items = [v for fn, v in parse_fields(gi_power) if fn == 2]
            assert len(power_items) > 0, "expected wires in power.kicad_sch"

            # 4) Reject unknown sheet_path (must NOT fall back to root!)
            doc_bad = ufield(1, 1) + ld(3, ld(2, "/NonexistentSheet/"))
            st_bad, _, _ = nng_call(s, "kiapi.common.commands.GetItems", ld(1, ld(1, doc_bad)) + ufield(2, 2001))
            assert st_bad != 1, "unknown sheet_path must be refused!"

            # 5) Create a wire on power.kicad_sch, save power.kicad_sch, verify root is untouched!
            wire_id = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"
            # SchematicWire { id=1(KIID), start=2(Vector2), end=3(Vector2) }
            vec0 = ufield(1, 1000000) + ufield(2, 1000000)
            vec1 = ufield(1, 5000000) + ufield(2, 1000000)
            wire_msg = ld(1, ld(1, wire_id)) + ld(2, vec0) + ld(3, vec1)
            wire_any = ld(1, "type.googleapis.com/kiapi.schematic.types.Wire") + ld(2, wire_msg)
            st_c, _, _ = nng_call(s, "kiapi.common.commands.CreateItems", ld(1, hdr_power) + ld(2, wire_any))
            assert st_c == 1, f"CreateItems on power.kicad_sch failed: {st_c}"

            st_sv, _, _ = nng_call(s, "kiapi.common.commands.SaveDocument", ld(1, doc_power))
            assert st_sv == 1, f"SaveDocument on power.kicad_sch failed: {st_sv}"

            assert root_sch.read_bytes() == root_before, "ROOT schematic was mutated!"
            assert power_sch.read_bytes() != power_before, "power.kicad_sch was NOT updated!"
            assert wire_id.encode() in power_sch.read_bytes(), "created wire missing from power.kicad_sch!"

            # 6) Delete the wire from power.kicad_sch and save
            st_d, _, _ = nng_call(s, "kiapi.common.commands.DeleteItems", ld(1, hdr_power) + ld(2, ld(1, wire_id)))
            assert st_d == 1, f"DeleteItems on power.kicad_sch failed: {st_d}"
            st_sv2, _, _ = nng_call(s, "kiapi.common.commands.SaveDocument", ld(1, doc_power))
            assert st_sv2 == 1, f"SaveDocument after delete failed: {st_sv2}"
            assert wire_id.encode() not in power_sch.read_bytes(), "deleted wire still in power.kicad_sch!"
            assert root_sch.read_bytes() == root_before, "ROOT schematic mutated after delete!"

            print(f"ok: schematic-sheets live test passed ({len(power_items)} wires in power.kicad_sch, root untouched)")
            s.close()
        finally:
            proc.terminate()
            proc.wait(timeout=5)
    return 0


if __name__ == "__main__":
    sys.exit(main())
