"""Check targeted read, creation, deletion and save on a temporary QPP child sheet."""
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path
from kipc import Client, fields, ld, varint

QPP_DIR = Path.home() / "Documents/i2cjak/Quad_Power_Profiler/boards/quad_power_profiler"


def ufield(key, value):
    return varint(key << 3) + varint(value)


def nng_call(client, kind, body):
    status, reason, name, payload = client.send(kind, body)
    if status != "AS_OK":
        print(kind, status, reason)
    return status == "AS_OK", name, payload


def main():
    if len(sys.argv) < 2:
        print("usage: sch_sheets_test.py <kicad-blood-ipc>", file=sys.stderr)
        return 2
    ipc_bin = sys.argv[1]
    bp_tmp = os.environ.get("BP_TMP") or str(Path.home() / ".cache/bp-tmp")
    os.makedirs(bp_tmp, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="sch-sheets-", dir=bp_tmp) as td:
        proj = Path(td) / "qpp"
        proj.mkdir()
        for sheet in QPP_DIR.glob("*.kicad_sch"):
            shutil.copy(sheet, proj)
        root_sch = proj / "quad_power_profiler.kicad_sch"
        power_sch = proj / "power.kicad_sch"
        assert root_sch.exists() and power_sch.exists(), "QPP fixture missing"
        root_before = root_sch.read_bytes()
        power_before = power_sch.read_bytes()

        sock_path = os.path.join(td, "ipc.sock")
        proc = subprocess.Popen(
            [ipc_bin, "--socket", sock_path, "--parent-pid", str(os.getpid())],
            stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
        )
        try:
            s = Client(sock_path)
            # 1) Check capability advertisement
            st, _, caps_body = nng_call(s, "kiapi.backplane.GetCapabilities", b"")
            assert st == 1, f"GetCapabilities status={st}"
            caps = [v.decode() for fn, _, v in fields(caps_body) if fn == 5]
            assert "schematic-sheets" in caps, f"missing schematic-sheets in {caps}"

            # 2) Open root schematic
            st, _, open_body = nng_call(s, "kiapi.common.commands.OpenDocument", ufield(1, 1) + ld(2, str(root_sch)))
            assert st == 1, f"OpenDocument failed: {st}"

            # 3) GetItems on power.kicad_sch via SheetPath.path_human_readable
            sp_power = ld(2, "power.kicad_sch")
            doc_power = ufield(1, 1) + ld(3, sp_power)
            hdr_power = ld(1, doc_power)
            # KOT_SCH_LINE = 23
            st, _, gi_power = nng_call(s, "kiapi.common.commands.GetItems", ld(1, hdr_power) + ufield(2, 23))
            assert st == 1, f"GetItems on power.kicad_sch failed: {st}"
            power_items = [v for fn, _, v in fields(gi_power) if fn == 3]
            assert len(power_items) > 0, "expected wires in power.kicad_sch"

            # 4) Reject unknown sheet_path (must NOT fall back to root!)
            doc_bad = ufield(1, 1) + ld(3, ld(2, "/NonexistentSheet/"))
            st_bad, _, _ = nng_call(s, "kiapi.common.commands.GetItems", ld(1, ld(1, doc_bad)) + ufield(2, 23))
            assert st_bad != 1, "unknown sheet_path must be refused!"

            # 5) Create a wire on power.kicad_sch, save power.kicad_sch, verify root is untouched!
            wire_id = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"
            # SchematicLine { id=1(KIID), start=2(Vector2), end=3(Vector2) }
            vec0 = ufield(1, 1000000) + ufield(2, 1000000)
            vec1 = ufield(1, 5000000) + ufield(2, 1000000)
            wire_msg = ld(1, ld(1, wire_id)) + ld(2, vec0) + ld(3, vec1) + ufield(4, 1)
            wire_any = ld(1, "type.googleapis.com/kiapi.schematic.types.SchematicLine") + ld(2, wire_msg)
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
            root_doc = ld(1, ufield(1, 1))
            st_sv2, _, _ = nng_call(s, "kiapi.common.commands.SaveDocument", root_doc)
            assert st_sv2 == 1, f"SaveDocument after delete failed: {st_sv2}"
            assert wire_id.encode() not in power_sch.read_bytes(), "deleted wire still in power.kicad_sch!"
            assert root_sch.read_bytes() == root_before, "ROOT schematic mutated after delete!"

            assert nng_call(s, "kiapi.common.commands.CloseDocument", root_doc)[0]
            assert nng_call(s, "kiapi.common.commands.OpenDocument", ufield(1, 1) + ld(2, str(root_sch)))[0]
            print(f"ok: schematic-sheets live test passed ({len(power_items)} wires in power.kicad_sch, root untouched)")
            s.s.close()
        finally:
            proc.terminate()
            proc.wait(timeout=5)
    return 0


if __name__ == "__main__":
    sys.exit(main())
