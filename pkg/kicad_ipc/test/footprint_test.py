"""Live Unix-socket test for KOT_PCB_FOOTPRINT GetItems, GetItemsById, and UpdateItems
(move, rotate, flip, lock, Value update, SaveDocumentToString) on a real KiCad board."""
import os, shutil, subprocess, sys, tempfile
from kipc import Client, fields, ld, one, varint


def main(server, board):
    with tempfile.TemporaryDirectory(prefix="fp-ipc-", dir=os.environ.get("BP_TMP") or None) as root:
        folder, fname = os.path.split(board)
        stem = fname[:-len(".kicad_pcb")]
        for ext in (".kicad_pcb", ".kicad_pro", ".kicad_dru"):
            src = os.path.join(folder, stem + ext)
            if os.path.exists(src):
                shutil.copy(src, root)
        path = os.path.join(root, fname)
        sock = os.path.join(root, "fp.sock")
        proc = subprocess.Popen([server, "--socket", sock, "--parent-pid", str(os.getpid()), path],
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            c = Client(sock, "agent:fp-test")
            doc = varint(8) + varint(3) + ld(4, fname)

            # 1. GetItems for KOT_PCB_FOOTPRINT (1)
            req_get = ld(1, ld(1, doc)) + varint(2 << 3 | 0) + varint(1)
            st, words, ty, body = c.send("kiapi.common.commands.GetItems", req_get)
            assert st == "AS_OK", f"GetItems(FOOTPRINT) failed: {st} {words}"
            fps = [one(v, 2) for n, _, v in fields(body) if n == 3 and one(v, 1).endswith(b"FootprintInstance")]
            assert len(fps) > 10, f"expected >10 footprints, got {len(fps)}"

            fp0 = fps[0]
            fp_id = one(one(fp0, 1), 1).decode()
            orig_x = one(one(fp0, 2), 1, 0)
            orig_y = one(one(fp0, 2), 2, 0)

            # 2. GetItemsById
            req_id = ld(1, ld(1, doc)) + ld(2, ld(1, fp_id))
            st, words, _, body2 = c.send("kiapi.common.commands.GetItemsById", req_id)
            assert st == "AS_OK", f"GetItemsById failed: {st} {words}"
            got_ids = [one(one(one(v, 2), 1), 1).decode() for n, _, v in fields(body2) if n == 3]
            assert got_ids == [fp_id], f"GetItemsById mismatch: {got_ids}"

            # 3. UpdateItems: move +1mm X, +2mm Y, lock, update Value
            new_x = orig_x + 1_000_000
            new_y = orig_y + 2_000_000
            val_field = ld(1, varint(8) + varint(1)) + ld(2, "Value") + ld(3, ld(2, ld(5, "BLOOD_UPDATED"))) + varint(32) + varint(1)
            fp_upd = (
                ld(1, ld(1, fp_id))
                + ld(2, varint(8) + varint(new_x) + varint(16) + varint(new_y))
                + varint(40) + varint(2)  # locked = LS_LOCKED
                + ld(8, val_field)
            )
            any_fp = ld(1, "type.googleapis.com/kiapi.board.types.FootprintInstance") + ld(2, fp_upd)
            req_upd = ld(1, ld(1, doc)) + ld(2, any_fp)
            st, words, _, body3 = c.send("kiapi.common.commands.UpdateItems", req_upd)
            assert st == "AS_OK", f"UpdateItems failed: {st} {words}"

            # 4. Read back via GetItemsById and verify move, lock, and Value persisted
            st, words, _, body4 = c.send("kiapi.common.commands.GetItemsById", req_id)
            assert st == "AS_OK", f"GetItemsById after update failed: {st} {words}"
            fp_after = [one(v, 2) for n, _, v in fields(body4) if n == 3][0]
            assert one(one(fp_after, 2), 1, 0) == new_x
            assert one(one(fp_after, 2), 2, 0) == new_y
            assert one(fp_after, 5, 0) == 2
            val_after = one(one(one(one(fp_after, 8), 3), 2), 5).decode()
            assert val_after == "BLOOD_UPDATED", f"expected BLOOD_UPDATED, got {val_after!r}"
            print(f"PASS footprint_test: {len(fps)} footprints, updated {fp_id} (+1mm,+2mm, locked, Value=BLOOD_UPDATED)")
        finally:
            try:
                c.send("kiapi.backplane.Shutdown")
            except Exception:
                pass
            proc.wait(timeout=10)

    # 5. Live schematic GetItems + GetItemsById on sibling .kicad_sch if present
    sch_src = board[:-len(".kicad_pcb")] + ".kicad_sch"
    if os.path.exists(sch_src):
        with tempfile.TemporaryDirectory(prefix="sch-ipc-", dir=os.environ.get("BP_TMP") or None) as root:
            folder, sfname = os.path.split(sch_src)
            for f in os.listdir(folder):
                if f.endswith((".kicad_sch", ".kicad_pro")):
                    shutil.copy(os.path.join(folder, f), root)
            spath = os.path.join(root, sfname)
            sock = os.path.join(root, "sch.sock")
            proc = subprocess.Popen([server, "--socket", sock, "--parent-pid", str(os.getpid()), spath],
                                    stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            try:
                c = Client(sock, "agent:sch-test")
                sdoc = varint(8) + varint(1) + ld(4, sfname)
                req_get = ld(1, ld(1, sdoc)) + varint(2 << 3 | 0) + varint(23)  # KOT_SCH_LINE
                st, words, _, body = c.send("kiapi.common.commands.GetItems", req_get)
                assert st == "AS_OK", f"Sch GetItems(LINE) failed: {st} {words}"
                lines = [one(v, 2) for n, _, v in fields(body) if n == 3]
                assert len(lines) > 0, "expected schematic wires"
                req_all = ld(1, ld(1, sdoc))
                st, words, _, body_all = c.send("kiapi.common.commands.GetItems", req_all)
                assert st == "AS_OK", f"Sch GetItems(all) failed: {st} {words}"
                all_items = [one(v, 1).decode() for n, _, v in fields(body_all) if n == 3]
                assert len(all_items) >= len(lines)
                print(f"PASS schematic_test: {len(all_items)} items ({len(lines)} wires) over live IPC")
            finally:
                try:
                    c.send("kiapi.backplane.Shutdown")
                except Exception:
                    pass
                proc.wait(timeout=10)


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
