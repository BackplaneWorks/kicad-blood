"""Check targeted read, creation, deletion and save on a temporary QPP child sheet."""
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from kipc import RUNTIME, Client, fields, ld, one, varint

from sch_hierarchy_test import QPP_DIR, run_hierarchy, ufield


def nng_call(client, kind, body):
    status, reason, name, payload = client.send(kind, body)
    if status != "AS_OK":
        print(kind, status, reason)
    return status == "AS_OK", name, payload


CLI = RUNTIME + "/bin/kicad-cli"
Q217 = "0251907e-e22f-4f5f-b4e4-4b739839b895"
MADE = "aaaaaaaa-1111-4222-8333-444444444444"


def remade(b, change):
    """The message with some of its fields replaced: {number: new bytes}."""
    return b"".join(varint(n << 3 | w) + (varint(len(v)) + v if w == 2 else varint(v) if w == 0 else v)
                    for n, w, v in ((n, w, change.get(n, v)) for n, w, v in fields(b)))


def sheet_refs(argv):
    """What one server reads, and what its saved files say, for the same edits
    of references and units on QPP's channel sheet, which is used four times."""
    seen = []
    with tempfile.TemporaryDirectory(prefix="sch-refs-", dir=os.environ.get("BP_TMP") or None) as td:
        for pattern in ("*.kicad_sch", "*.kicad_pro", "*.kicad_sym", "sym-lib-table"):
            for f in QPP_DIR.glob(pattern):
                shutil.copy(f, td)
        root = Path(td) / "quad_power_profiler.kicad_sch"
        proc = subprocess.Popen(argv + ["--socket", td + "/s", "--parent-pid", str(os.getpid())],
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            c = Client(td + "/s")
            end = time.monotonic() + 20
            while True:  # only the reference server needs time before it answers
                st, why, _, b = c.send("kiapi.common.commands.OpenDocument", ufield(1, 1) + ld(2, str(root)))
                if st != "AS_NOT_READY" or time.monotonic() > end:
                    break
                time.sleep(0.05)
            assert st == "AS_OK", (argv[0], st, why)
            project = b"".join(ld(5, v) for n, _, v in fields(one(b, 1)) if n == 5)
            top = re.search(r'\n\t\(uuid "([^"]+)"', root.read_text())[1]
            subs = re.findall(r'\n\t\(sheet\n.*?\n\t\t\(uuid "([^"]+)"\).*?"Sheetname" "([^"]+)"', root.read_text(), re.S)

            def doc(sub):
                return ufield(1, 1) + ld(3, b"".join(ld(1, ld(1, u)) for u in (top, sub))) + project

            def symbols(sub):
                st, why, _, b = c.send("kiapi.common.commands.GetItems", ld(1, ld(1, doc(sub))) + ufield(2, 35))
                assert st == "AS_OK", (argv[0], st, why)
                return {one(one(one(a, 2), 1), 1).decode(): a for n, _, a in fields(b) if n == 3}

            def named(a):
                m = one(a, 2)
                return one(one(one(m, 7), 3), 5).decode(), one(one(m, 13), 1)

            def all_symbols(path_filter=b""):
                spec = ufield(1, 1) + project + path_filter
                st, why, _, response = c.send("kiapi.common.commands.GetItems", ld(1, ld(1, spec)) + ufield(2, 35))
                assert st == "AS_OK", (argv[0], st, why)
                result = {}
                for n, _, item in fields(response):
                    if n != 3:
                        continue
                    msg = one(item, 2)
                    uid = one(one(msg, 1), 1).decode()
                    path = one(msg, 2)
                    human = one(path, 2).decode().strip("/")
                    ids = [one(v, 1).decode() for k, _, v in fields(path) if k == 1]
                    assert ids == [top, by_name[human]], (human, ids)
                    key = (human, uid)
                    assert key not in result, key
                    result[key] = named(item)
                return result

            def look():
                # Query the hierarchy before the first targeted read, and
                # again after every unsaved instance reference/unit change.
                all_uses = all_symbols()
                assert len(all_uses) == 1888 and len({u for _, u in all_uses}) == 907
                targeted = {(name, uid): named(a) for sub, name in subs for uid, a in symbols(sub).items()}
                assert all_uses == targeted, (argv[0], len(all_uses), len(targeted))
                seen.append(all_uses)

            def send(command, sub, a, ref, unit=None, uid=None):
                m = one(a, 2)
                f = one(m, 7)
                change = {7: remade(f, {3: remade(one(f, 3), {5: ref.encode()})})}
                if unit:
                    change[13] = ufield(1, unit)
                if uid:
                    change[1] = ld(1, uid)
                st, why, _, b = c.send("kiapi.common.commands." + command, ld(1, ld(1, doc(sub))) + ld(2, remade(a, {2: remade(m, change)})))
                rows = [v for n, _, v in fields(b) if n == 3]
                assert st == "AS_OK" and len(rows) == 1 and one(one(rows[0], 1), 1) == 1, (argv[0], st, why, rows)
                seen.append(named(one(rows[0], 2)))

            by_name = {name: u for u, name in subs}
            ch3, ch4 = by_name["Channel 3"], by_name["Channel 4"]
            look()
            assert not all_symbols(ld(3, ld(1, ld(1, top)))), "explicit root must stay scoped"
            # Queries with no item type include the same graphics as
            # KOT_SCH_SHAPE. A repeated sheet repeats its graphics too.
            def query(kinds):
                header = ld(1, ld(1, ufield(1, 1) + project))
                st, why, _, reply = c.send("kiapi.common.commands.GetItems", header + kinds)
                assert st == "AS_OK", (argv[0], st, why)
                return [v for n, _, v in fields(reply) if n == 3]

            everything = query(b"")
            graphics = sorted(query(ufield(2, 24)))
            assert len(everything) == 8744 and len(graphics) == 189, (len(everything), len(graphics))
            assert graphics == sorted(v for v in everything if one(v, 1).endswith(b".SchematicGraphicShape"))
            seen.append(graphics)
            send("UpdateItems", ch3, symbols(ch3)[Q217], "Q9417")
            look()
            # The header names the use; the sheet path inside the item does not.
            send("UpdateItems", ch4, symbols(ch3)[Q217], "Q9517")
            look()
            single = by_name.get("MCU") or next(u for u, n in subs if "mcu" in n.lower())
            alone = sorted(symbols(single))[0]
            old_alone = named(symbols(single)[alone])[0]
            send("UpdateItems", single, symbols(single)[alone], "ZZ77")
            look()
            many = next((u, a) for u, a in sorted(symbols(ch3).items()) if named(a)[1] == 2)
            send("UpdateItems", ch3, many[1], "U9300", 1)
            look()
            send("CreateItems", ch3, symbols(ch3)[Q217], "Q9001", uid=MADE)
            made = named(symbols(ch3)[MADE])
            assert made == ("Q9001", 1), made
            others = [named(symbols(u)[MADE])[0] if MADE in symbols(u) else None for u, n in subs if n.startswith("Channel") and u != ch3]
            st, why, _, _ = c.send("kiapi.common.commands.SaveDocument", ld(1, ufield(1, 1) + project))
            assert st == "AS_OK", (argv[0], st, why)
            c.s.close()
        finally:
            proc.terminate()
            proc.wait(timeout=10)
        # What KiCad makes of the saved files.
        net = Path(td) / "out.net"
        subprocess.run([CLI, "sch", "export", "netlist", "-o", str(net), str(root)], check=True, stdout=subprocess.DEVNULL)
        refs = set(re.findall(r'\(comp\s+\(ref "([^"]+)"', net.read_text()))
        assert {"Q9417", "Q9517", "Q217", "Q317", "ZZ77", "Q9001"} <= refs, refs & {"Q9417", "Q9517", "Q217", "Q317", "ZZ77", "Q9001"}
        assert not {"Q417", "Q517", old_alone} & refs, "old references are still in the saved files"
        return seen, others


def run_refs(ipc_bin):
    (mine, others), (ref, _) = sheet_refs([ipc_bin]), sheet_refs([CLI, "api-server"])
    assert len(mine) == len(ref)
    for step, (a, b) in enumerate(zip(mine, ref)):
        if isinstance(a, dict):
            off = {k: (a.get(k), b.get(k)) for k in a.keys() | b.keys() if a.get(k) != b.get(k)}
            assert not off, (step, len(off), list(off.items())[:5])
        else:
            assert a == b, (step, a, b)
    # KiCad gives the other uses no entry until the file is loaded again.
    assert others == ["Q?"] * 3, others
    print(f"ok: {len(mine[0])} references and units on QPP's sheets, renamed, created and saved as KiCad does")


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

            # 7a) Multi-sheet BeginCommit / EndCommit(CMA_DROP) on lazily opened child sheet:
            # BeginCommit on root -> UpdateItems on child -> EndCommit(CMA_DROP) -> SaveDocument
            # must leave ZERO mutations in memory or on disk.
            power_before_drop = power_sch.read_bytes()
            st_bc, _, bc_rep = nng_call(s, "kiapi.common.commands.BeginCommit", ld(1, root_doc))
            assert st_bc == 1, f"BeginCommit on root schematic failed: {st_bc}"
            commit_id = next(v for fn, _, v in fields(bc_rep) if fn == 1)

            # Now lazily open power.kicad_sch inside the open root commit and edit a symbol
            st_sym, _, gi_sym = nng_call(s, "kiapi.common.commands.GetItems", ld(1, hdr_power) + ufield(2, 35))
            assert st_sym == 1, f"GetItems(SYMBOL) on power.kicad_sch failed: {st_sym}"
            sym_anys = [v for fn, _, v in fields(gi_sym) if fn == 3]
            assert len(sym_anys) > 0, "expected symbols in power.kicad_sch"
            first_any = sym_anys[0]
            sym_url = next(v.decode() for fn, _, v in fields(first_any) if fn == 1)
            sym_pb = next(v for fn, _, v in fields(first_any) if fn == 2)
            sym_id = next(v for fn, _, v in fields(sym_pb) if fn == 1)
            sym_sp = next((v for fn, _, v in fields(sym_pb) if fn == 2), b"")
            assert sym_sp, "returned SymbolInstance missing sheet_path"
            sp_uuids = [v for fn, _, v in fields(sym_sp) if fn == 1]
            assert len(sp_uuids) == 2, f"expected 2-segment SheetPath for subsheet, got {len(sp_uuids)}"
            doc_from_sym = ufield(1, 1) + ld(3, sym_sp)
            hdr_from_sym = ld(1, doc_from_sym)

            drop_sym_pb = ld(1, sym_id) + ld(2, sym_sp) + ld(8, ld(3, ld(5, "DROPPED_SUBSHEET_VAL")))
            st_ud, _, _ = nng_call(s, "kiapi.common.commands.UpdateItems", ld(1, hdr_from_sym) + ld(2, ld(1, sym_url) + ld(2, drop_sym_pb)))
            assert st_ud == 1, f"UpdateItems inside root commit failed: {st_ud}"
            # Staged value is visible to the actor before drop
            st_gs, _, gi_staged = nng_call(s, "kiapi.common.commands.GetItems", ld(1, hdr_from_sym) + ufield(2, 35))
            assert st_gs == 1 and b"DROPPED_SUBSHEET_VAL" in gi_staged, "staged child edit not visible inside commit"

            # EndCommit(CMA_DROP = 2) on root must discard the child edit completely
            st_ec, _, _ = nng_call(s, "kiapi.common.commands.EndCommit", ld(1, commit_id) + ufield(2, 2) + ld(4, root_doc))
            assert st_ec == 1, f"EndCommit(CMA_DROP) on root failed: {st_ec}"
            st_gd, _, gi_dropped = nng_call(s, "kiapi.common.commands.GetItems", ld(1, hdr_from_sym) + ufield(2, 35))
            assert st_gd == 1 and b"DROPPED_SUBSHEET_VAL" not in gi_dropped, "CMA_DROP leaked child edit in memory!"
            assert nng_call(s, "kiapi.common.commands.SaveDocument", root_doc)[0] == 1
            assert nng_call(s, "kiapi.common.commands.SaveDocument", ld(1, doc_from_sym))[0] == 1
            assert b"DROPPED_SUBSHEET_VAL" not in power_sch.read_bytes(), "CMA_DROP wrote abandoned edit to disk!"
            assert power_sch.read_bytes() == power_before_drop, "CMA_DROP modified power.kicad_sch on disk!"

            # 7b) Multi-sheet BeginCommit / EndCommit(CMA_COMMIT = 1) across TWO child sheets
            # (power.kicad_sch + mcu.kicad_sch), followed by single-step v2 UndoActor & RedoActor.
            mcu_sch = power_sch.parent / "mcu.kicad_sch"
            mcu_before = mcu_sch.read_bytes()
            doc_mcu = ufield(1, 1) + ld(3, ld(2, "/MCU/"))
            hdr_mcu = ld(1, doc_mcu)
            st_ms, _, gi_mcu = nng_call(s, "kiapi.common.commands.GetItems", ld(1, hdr_mcu) + ufield(2, 35))
            assert st_ms == 1, f"GetItems(SYMBOL) on mcu.kicad_sch failed: {st_ms}"
            mcu_any = next(v for fn, _, v in fields(gi_mcu) if fn == 3)
            mcu_url = next(v.decode() for fn, _, v in fields(mcu_any) if fn == 1)
            mcu_pb = next(v for fn, _, v in fields(mcu_any) if fn == 2)
            mcu_id = next(v for fn, _, v in fields(mcu_pb) if fn == 1)
            mcu_sp = next(v for fn, _, v in fields(mcu_pb) if fn == 2)
            hdr_from_mcu = ld(1, ufield(1, 1) + ld(3, mcu_sp))

            st_bc2, _, bc_rep2 = nng_call(s, "kiapi.common.commands.BeginCommit", ld(1, root_doc))
            assert st_bc2 == 1
            commit_id2 = next(v for fn, _, v in fields(bc_rep2) if fn == 1)
            new_pos = ufield(1, 127000000) + ufield(2, 76200000)
            new_val = ld(3, ld(5, "UPDATED_SUBSHEET_VAL"))
            upd_sym_pb = ld(1, sym_id) + ld(2, sym_sp) + ld(3, new_pos) + ld(8, new_val)
            upd_sym_any = ld(1, sym_url) + ld(2, upd_sym_pb)
            st_u, _, _ = nng_call(s, "kiapi.common.commands.UpdateItems", ld(1, hdr_from_sym) + ld(2, upd_sym_any))
            assert st_u == 1, f"UpdateItems(SYMBOL) on power.kicad_sch failed: {st_u}"
            upd_mcu_pb = ld(1, mcu_id) + ld(2, mcu_sp) + ld(8, ld(3, ld(5, "UPDATED_MCU_VAL")))
            st_um, _, _ = nng_call(s, "kiapi.common.commands.UpdateItems", ld(1, hdr_from_mcu) + ld(2, ld(1, mcu_url) + ld(2, upd_mcu_pb)))
            assert st_um == 1, f"UpdateItems(SYMBOL) on mcu.kicad_sch failed: {st_um}"
            st_ec2, _, _ = nng_call(s, "kiapi.common.commands.EndCommit", ld(1, commit_id2) + ufield(2, 1) + ld(3, "multi-sheet commit") + ld(4, root_doc))
            assert st_ec2 == 1, f"EndCommit(CMA_COMMIT) on root failed: {st_ec2}"

            # Single v2.UndoActor must undo BOTH power.kicad_sch and mcu.kicad_sch in one step!
            st_un, _, un_rep = nng_call(s, "kiapi.backplane.v2.UndoActor", ld(1, '{"doc_id":"sch"}'))
            assert st_un == 1, f"v2.UndoActor failed: {st_un}"
            st_gp1, _, gi_p1 = nng_call(s, "kiapi.common.commands.GetItems", ld(1, hdr_from_sym) + ufield(2, 35))
            st_gm1, _, gi_m1 = nng_call(s, "kiapi.common.commands.GetItems", ld(1, hdr_from_mcu) + ufield(2, 35))
            assert st_gp1 == 1 and b"UPDATED_SUBSHEET_VAL" not in gi_p1, "single UndoActor did not undo power.kicad_sch!"
            assert st_gm1 == 1 and b"UPDATED_MCU_VAL" not in gi_m1, "single UndoActor did not undo mcu.kicad_sch!"

            # Single v2.RedoActor must restore BOTH power.kicad_sch and mcu.kicad_sch in one step!
            st_re, _, re_rep = nng_call(s, "kiapi.backplane.v2.RedoActor", ld(1, '{"doc_id":"sch"}'))
            assert st_re == 1, f"v2.RedoActor failed: {st_re}"
            st_sv3, _, _ = nng_call(s, "kiapi.common.commands.SaveDocument", root_doc)
            assert st_sv3 == 1, f"SaveDocument after multi-sheet commit+redo failed: {st_sv3}"
            assert b"UPDATED_SUBSHEET_VAL" in power_sch.read_bytes(), "redone power.kicad_sch Value missing on disk"
            assert b"UPDATED_MCU_VAL" in mcu_sch.read_bytes(), "redone mcu.kicad_sch Value missing on disk"
            assert mcu_sch.read_bytes() != mcu_before
            assert root_sch.read_bytes() == root_before, "ROOT schematic mutated by subsheet symbol UpdateItems!"

            # 8) Symbol UpdateItems regression on a root schematic (FM1 root FID1 case)
            assert nng_call(s, "kiapi.common.commands.CloseDocument", root_doc)[0]
            root_only = Path(td) / "root_fid.kicad_sch"
            root_uuid = "11111111-1111-4111-8111-111111111111"
            fid_uuid = "22222222-2222-4222-8222-222222222222"
            root_only.write_text(
                f'(kicad_sch (version 20250114) (generator "eeschema") (uuid "{root_uuid}") '
                f'(symbol (lib_id "Mechanical:Fiducial") (at 50.8 25.4 0) (unit 1) (uuid "{fid_uuid}") '
                f'(property "Reference" "FID1" (at 50.8 22.86 0) (effects (font (size 1.27 1.27)))) '
                f'(property "Value" "Fiducial" (at 50.8 27.94 0) (effects (font (size 1.27 1.27))))))\n'
            )
            assert nng_call(s, "kiapi.common.commands.OpenDocument", ufield(1, 1) + ld(2, str(root_only)))[0]
            st_rgi, _, gi_root = nng_call(s, "kiapi.common.commands.GetItems", ld(1, ld(1, ufield(1, 1))) + ufield(2, 35))
            assert st_rgi == 1, f"GetItems(SYMBOL) on root failed: {st_rgi}"
            r_any = next(v for fn, _, v in fields(gi_root) if fn == 3)
            r_url = next(v.decode() for fn, _, v in fields(r_any) if fn == 1)
            r_pb = next(v for fn, _, v in fields(r_any) if fn == 2)
            r_sp = next(v for fn, _, v in fields(r_pb) if fn == 2)
            r_sp_id = next(v for fn, _, v in fields(next(v for fn, _, v in fields(r_sp) if fn == 1)) if fn == 1).decode()
            assert r_sp_id == root_uuid, f"root symbol sheet_path UUID must be schematic uuid {root_uuid}, got {r_sp_id}"
            doc_from_root = ufield(1, 1) + ld(3, r_sp)
            upd_root_pb = ld(1, ld(1, fid_uuid)) + ld(2, r_sp) + ld(3, ufield(1, 60000000) + ufield(2, 30000000)) + ld(8, ld(3, ld(5, "FID_MOVED")))
            st_ru, _, _ = nng_call(s, "kiapi.common.commands.UpdateItems", ld(1, ld(1, doc_from_root)) + ld(2, ld(1, r_url) + ld(2, upd_root_pb)))
            assert st_ru == 1, f"UpdateItems(SYMBOL) on root with returned sheet_path failed: {st_ru}"
            assert nng_call(s, "kiapi.common.commands.SaveDocument", ld(1, doc_from_root))[0]
            saved_root = root_only.read_text()
            assert "FID_MOVED" in saved_root and "(at 60 30 0)" in saved_root, "root symbol UpdateItems not persisted"

            print(f"ok: schematic-sheets live test passed ({len(power_items)} wires, {len(sym_anys)} symbols in power.kicad_sch, root+subsheet symbol UpdateItems verified)")
            s.s.close()
        finally:
            proc.terminate()
            proc.wait(timeout=5)
    run_hierarchy(ipc_bin)
    run_refs(ipc_bin)
    return 0


if __name__ == "__main__":
    sys.exit(main())
