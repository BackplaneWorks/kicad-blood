"""Exercise the first edit on a copy of the original complex_hierarchy demo.

Run teardrop_undo.py SERVER demos/complex_hierarchy/complex_hierarchy.kicad_pcb.
No preliminary KiCad save or refill should strip UUIDs from existing drops.
"""
import sys

from teardrop_edit_diff import Side, blocks, drops, edits, is_drop, ld, session


def check(server, board):
    with session([server], board) as (client, doc, _):
        side = Side(client, doc)
        before = side.text()
        owned = [before[a:z] for a, z in blocks(before, ("zone",))
                 if is_drop(before[a:z]) and "(uuid " in before[a:z]]
        assert len(owned) == 165, (board, len(owned))
        for kind, uid, command, payload in edits(side, 30, 1):
            if kind != "delete track":
                continue
            side.ask(command, payload)
            after = side.text()
            assert uid not in after
            status, reason, _, _ = client.send("kiapi.backplane.v2.UndoActor", ld(1, '{"doc_id":"pcb"}'))
            assert status == "AS_OK", reason
            assert side.text() == before, ("undo", uid)
            if drops(before) == drops(after):
                continue
            kept = sum(zone in after for zone in owned)
            assert 0 < kept < len(owned), (uid, kept)
            status, reason, _, _ = client.send("kiapi.backplane.v2.RedoActor", ld(1, '{"doc_id":"pcb"}'))
            assert status == "AS_OK", reason
            assert side.text() == after, ("redo", uid)
            print(board, uid, kept, "owned drops untouched, single-step undo and redo exact")
            return
        raise AssertionError("no track deletion affected any teardrop")


if __name__ == "__main__":
    check(*sys.argv[1:])
