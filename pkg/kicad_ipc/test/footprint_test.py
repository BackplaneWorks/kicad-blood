"""Live Unix-socket test for KOT_PCB_FOOTPRINT GetItems, GetItemsById, UpdateItems,
FlipItems (differential vs kicad-cli 10.99.0-bp.17.4 on asymmetric SOT-23-5 pads),
footprint-partial-update capability, and KOT_SCH_* schematic GetItems."""
import json, math, os, re, shutil, subprocess, sys, tempfile, time
from kipc import Client, RUNTIME, fields, ld, one, varint


def extract_fp_pads_world(pcb_text, fp_uuid):
    """Read pose, pad centers and field, text and pad attributes for the test footprints."""
    idx = pcb_text.find(f'(uuid "{fp_uuid}")')
    assert idx != -1, f"footprint {fp_uuid} not found"
    start = pcb_text.rfind("(footprint ", 0, idx)
    depth = 0
    end = start
    for i in range(start, len(pcb_text)):
        if pcb_text[i] == "(":
            depth += 1
        elif pcb_text[i] == ")":
            depth -= 1
            if depth == 0:
                end = i + 1
                break
    block = pcb_text[start:end]
    m_lay = re.search(r'\(layer "([^"]+)"\)', block)
    layer = m_lay.group(1) if m_lay else ""
    m_tr = re.search(r'\(translate\s+(-?\d+(?:\.\d+)?)\s+(-?\d+(?:\.\d+)?)\)', block)
    m_rot = re.search(r'\(rotate\s+(-?\d+(?:\.\d+)?)\)', block)
    if m_tr:
        tx, ty = float(m_tr.group(1)), float(m_tr.group(2))
        rot = float(m_rot.group(1)) if m_rot else 0.0
    else:
        m_at = re.search(r'\(at\s+(-?\d+(?:\.\d+)?)\s+(-?\d+(?:\.\d+)?)(?:\s+(-?\d+(?:\.\d+)?))?\)', block)
        tx, ty = float(m_at.group(1)), float(m_at.group(2))
        rot = float(m_at.group(3)) if m_at.group(3) else 0.0
    rad = math.radians(rot)
    c, s = math.cos(rad), math.sin(rad)
    pads = {}
    for pm in re.finditer(r'\(pad "([^"]+)"[^)]*\(at\s+(-?\d+(?:\.\d+)?)\s+(-?\d+(?:\.\d+)?)', block, re.S):
        pnum, lx, ly = pm.group(1), float(pm.group(2)), float(pm.group(3))
        wx = tx + lx * c + ly * s
        wy = ty - lx * s + ly * c
        pads[pnum] = (wx, wy)
    children = {}
    for child in re.split(r'(?m)^\s*(?=\((?:pad |property |fp_text |fp_\w+ |model |attr ))', block):
        key = re.match(r'\((pad|property|fp_text) ("[^"]+"|\S+)', child)
        at = re.search(r'\(at\s+([^()]+)\)', child)
        if not key or not at:
            continue
        xy = list(map(float, at[1].split()))
        angle = xy[2] % 360 if len(xy) > 2 else 0
        layers = re.search(r'\(layers? ([^()]+)\)', child)
        justify = re.search(r'\(justify ([^()]+)\)', child)
        children[key.groups()] = (xy[:2], angle, sorted(layers[1].split()) if layers else [],
                                  sorted(justify[1].split()) if justify else [])
    return layer, tx, ty, rot, pads, children


def flip_on_server(argv, board, fp_id, direction):
    with tempfile.TemporaryDirectory(prefix="flip-cmp-", dir=os.environ.get("BP_TMP") or None) as root:
        folder, fname = os.path.split(board)
        shutil.copy(board, root)
        path = os.path.join(root, fname)
        sock = os.path.join(root, "s.sock")
        proc = subprocess.Popen(argv + ["--socket", sock, "--parent-pid", str(os.getpid())],
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            c = Client(sock, "agent:flip")
            deadline = time.monotonic() + 5.0
            while True:
                st0, w0, _, _ = c.send("kiapi.common.commands.OpenDocument", varint(8) + varint(3) + ld(2, path))
                if st0 != "AS_NOT_READY" or time.monotonic() >= deadline:
                    break
                time.sleep(0.025)
            assert st0 == "AS_OK", f"OpenDocument on {argv[0]} failed: {st0} {w0}"
            doc = varint(8) + varint(3) + ld(4, fname)
            req = ld(1, ld(1, doc)) + ld(2, ld(1, fp_id)) + (varint(24) + varint(direction) if direction else b"")
            st, words, _, _ = c.send("kiapi.board.commands.FlipItems", req)
            assert st == "AS_OK", f"FlipItems({direction}) on {argv[0]} failed: {st} {words}"
            st2, words2, _, saved = c.send("kiapi.common.commands.SaveDocumentToString", ld(1, doc))
            assert st2 == "AS_OK", f"SaveDocumentToString failed: {st2} {words2}"
            c.send("kiapi.common.commands.RevertDocument", ld(1, doc))
            c.send("kiapi.common.commands.CloseDocument", ld(1, doc))
            return one(saved, 2).decode()
        finally:
            try:
                c.send("kiapi.backplane.Shutdown")
            except Exception:
                pass
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.terminate()
                proc.wait(timeout=5)


def main(server, board):
    # 0. Verify --describe advertises footprint-partial-update
    desc = json.loads(subprocess.check_output([server, "--describe"], text=True))
    assert "footprint-partial-update" in desc.get("capabilities", []), f"missing footprint-partial-update in {desc}"

    # 1. Differential FlipItems test against live kicad-cli api-server on asymmetric SOT-23-5
    board_text = open(board).read()
    # Rotated SOT-23-5 and unrotated fuse with implicit zero pad angles.
    for asym_fp, pad_count, child_count in [
        ("013e58a0-1f12-455f-b9c3-632eafc52e4e", 5, 13),
        ("05cc9628-8fb7-4a58-9871-2c08c9506149", 2, 10),
    ]:
        if asym_fp not in board_text:
            continue
        for direction, dname in [(2, "BFD_TOP_BOTTOM"), (1, "BFD_LEFT_RIGHT")]:
            b_txt = flip_on_server([server], board, asym_fp, direction)
            k_txt = flip_on_server([RUNTIME + "/bin/kicad-cli", "api-server"], board, asym_fp, direction)
            bl, btx, bty, brot, bpads, bchildren = extract_fp_pads_world(b_txt, asym_fp)
            kl, ktx, kty, krot, kpads, kchildren = extract_fp_pads_world(k_txt, asym_fp)
            assert len(kchildren) == child_count and bchildren == kchildren, (bchildren, kchildren)
            assert bl == kl == "B.Cu", f"{dname}: layer blood={bl} != kicad={kl}"
            assert abs((brot - krot + 180) % 360 - 180) < 1e-3, f"{dname}: rot blood={brot} != kicad={krot}"
            assert set(bpads.keys()) == set(kpads.keys()) and len(bpads) == pad_count, f"{dname}: pad keys mismatch"
            for pnum in bpads:
                dx = abs(bpads[pnum][0] - kpads[pnum][0])
                dy = abs(bpads[pnum][1] - kpads[pnum][1])
                assert max(dx, dy) < 0.001, f"{dname} pad {pnum}: blood={bpads[pnum]} vs kicad={kpads[pnum]}"
            print(f"PASS FlipItems({dname}) vs kicad-cli: {child_count} children, layer={bl} rot={brot}, {pad_count} pads <1um")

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
