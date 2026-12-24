"""<board>.kicad_plan against KiCad's own api-server: the same plan and the same
commands, then the answers, the plan read back and the saved file compared.

  plan_file_test.py SERVER BOARD.kicad_pcb ...   boards and plans are copied, never written"""
import json, re, sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from kipc import fields, ld, one
from zone_test import ORACLE, session

PLAN = "kiapi.backplane.plan."
SAMPLE = {
    "format": 1, "revision": 17, "board": "other.kicad_pcb", "unknown": 1,
    "layers": [{"layer": "In1.Cu", "role": "power", "status": "approved"}, {"layer": "B.Cu", "note": "é"}],
    "groups": [{"id": "g-1", "nets": ["/A", "/B"], "diff_pairs": [["/A", "/B"]], "max_skew": 0.25, "locked": True},
               {"id": "g-2", "name": "Two", "max_length": 40}],
    "corridors": [
        {"id": "c-1", "group": "g-1", "layer": "F.Cu", "path": [[1, 2], [3.1000004, -4]], "locked": True, "status": "approved",
         "author": "person", "escapes": [{"at": [1, 1], "ref": "U1"}], "progress": {"routed": 1, "total": 3}},
        {"id": "c-2", "group": "g-2", "layer": "F.Cu", "path": [[0, 0], [5, 5]], "width": 0.35, "vias": [[1, 1]], "edited": True},
        {"id": "c-3", "group": "g-2", "layer": "B.Cu", "path": [[0, 0], [5, 5]], "order": 2, "author": "agent:x"},
        {"id": "c-4", "group": "g-2", "layer": "B.Cu", "path": [[0, 0], [5, 5]], "status": "approved", "author": "agent:x"}],
    "planes": [{"id": "p-1", "net": "GND", "layer": "In1.Cu", "outline": [[[0, 0], [9, 0], [9, 9]]], "priority": 2}],
    "splits": [{"id": "s-1", "layer": "In1.Cu", "path": [[0, 0], [1, 1]]}],
    "notes": [{"id": "n-1", "at": [1, 1], "text": "mine", "author": "person"}],
    "constraints": [{"id": "k-1", "ref": "U1"}],
    "history": [{"revision": 17, "actor": "person", "op": "update", "items": ["c-4"], "at": "2026-12-01T10:00:00Z"}],
}
BAD = [b"", b"{", b"[]", b'{"format": 2, "groups": []}', b'{"corridors": [{"id": "c", "layer": "F.Cu", "path": [[0, 0]]}]}']


def bare(plan):
    """Without the times, which differ from run to run."""
    return re.sub(r'"at": ?"[^"]*"', '"at":""', plan)


def unnamed(plan):
    """An answer's board: KiCad gives the name last read from the file (none for
    a new plan) until the board is opened again, this server the board's own."""
    return re.sub(r'"board":"[^"]*"', '"board":""', bare(plan))


def commands():
    path = [[0, 0], [7.5, 2]]
    yield "GetPlan", b""
    yield "ProposePlan", ld(2, json.dumps({
        "layers": [{"layer": "In1.Cu", "role": "ground", "status": "rejected"}, {"layer": "F.Cu", "status": "approved"}],
        "groups": [{"id": "g-1"}, {"id": "g-9", "nets": ["/Z"], "status": "approved"}],
        "corridors": [{"id": c, "layer": "F.Cu", "path": path, "status": "approved"} for c in ("c-1", "c-2", "c-3", "c-9")],
        "planes": [{"id": "p-9", "layer": "B.Cu", "outline": [[[0, 0], [1, 0], [1, 1]]], "status": "verified"}],
        "notes": [{"id": "n-9", "at": [2, 2], "text": "new"}]}))
    yield "ProposePlan", ld(2, json.dumps({"corridors": [{"id": "c-10", "layer": "B.Cu", "path": path}]})) + b"\x18\x01"
    yield "ProposePlan", ld(2, '{"corridors": [{"id": "c-1"}]}')
    yield "ProposePlan", ld(2, "nonsense")
    ops = [{"op": "set", "id": "c-10", "fields": {"width": 0.5, "status": "approved", "vias": [[1, 2]], "notes": None}},
           {"op": "set", "id": "c-1", "fields": {"width": 9}}, {"op": "set", "id": "c-99", "fields": {}},
           {"op": "status", "id": "c-2", "status": "routed"}, {"op": "status", "id": "c-2", "status": "verified"},
           {"op": "progress", "id": "c-2", "routed": 1, "total": 2}, {"op": "delete", "id": "n-1"}, {"op": "delete", "id": "g-9"},
           {"op": "add", "kind": "corridor", "item": {"layer": "F.Cu", "path": path, "status": "approved"}},
           {"op": "add", "kind": "split", "item": {"id": "s-1", "layer": "B.Cu", "path": path}},
           {"op": "add", "kind": "constraint", "item": {"kind": "keep"}}, {"op": "add", "kind": "odd"}, {"op": "odd", "id": "g-2"}]
    yield "UpdatePlan", ld(3, json.dumps(ops))
    yield "UpdatePlan", b"\x10\x01" + ld(3, '[{"op": "delete", "id": "c-4"}]')
    yield "UpdatePlan", ld(3, '[{"op": "set", "id": "c-10", "fields": {"path": [[0, 0]]}}]')
    yield "UpdatePlan", ld(3, '[{"op": "status", "id": "c-10", "status": "odd"}]')
    yield "UpdatePlan", ld(3, "{}")
    yield "ApprovePlan", ld(2, "F.Cu") + b"\x20\x01"
    yield "StopPlanRouting", b""
    yield "StopPlanRouting", b""
    yield "GetPlan", b""


def answer(name, r):
    st, _, _, b = r
    if st != "AS_OK":
        return st
    if name in ("GetPlan", "StopPlanRouting"):
        # An empty answer is what this command's older reply was.
        return unnamed(one(b, 1).decode()), one(b, 2, 0)
    return one(b, 1, 0), [v for n, _, v in fields(b) if n == 2], [v for n, _, v in fields(b) if n == 3], one(b, 4)


def drive(argv, board, plan):
    with session(argv, board) as (c, doc, path):
        file = Path(path).with_suffix(".kicad_plan")
        out = []
        if plan is not None:
            file.write_bytes(plan)
            # The plan is read when the board is opened.
            assert c.send("kiapi.common.commands.RevertDocument", ld(1, doc))[0] == "AS_OK"
        for name, body in commands():
            r = c.send(PLAN + name, ld(1, doc) + body)
            out.append((name, answer(name, r)))
        # KiCad writes the plan with the board; this server writes it at once.
        assert c.send("kiapi.common.commands.SaveDocument", ld(1, doc))[0] == "AS_OK"
        return out, file.read_text() if file.exists() else None


def persons_note(server, board):
    """KiCad lets an agent's proposal replace a note the person wrote (it asks the
    proposed note who its author is, not the one there). Here the person's stays."""
    with session([server], board) as (c, doc, path):
        file = Path(path).with_suffix(".kicad_plan")
        file.write_text(json.dumps(SAMPLE))
        st, _, _, b = c.send(PLAN + "ProposePlan", ld(1, doc) + ld(2, '{"notes": [{"id": "n-1", "at": [0, 0], "text": "theirs"}]}'))
        assert st == "AS_OK" and one(b, 3) == b"n-1", (st, b)
        assert json.loads(file.read_text())["notes"][0]["text"] == "mine"


def refusals(server, board):
    """A file that is no plan stays as it is, whatever is asked."""
    for raw in BAD:
        with session([server], board) as (c, doc, path):
            file = Path(path).with_suffix(".kicad_plan")
            file.write_bytes(raw)
            for name, body in commands():
                st, _, _, b = c.send(PLAN + name, ld(1, doc) + body)
                if name == "GetPlan":
                    assert st == "AS_OK" and json.loads(one(b, 1))["load_error"], (raw, st)
                else:
                    assert st == "AS_BAD_REQUEST", (raw, name, st)
            assert c.send(PLAN + "RoutePlan", ld(1, doc))[0] == "AS_BAD_REQUEST"
            assert file.read_bytes() == raw, (raw, "was written over")


def main(server, boards):
    jobs = [(boards[0], None), (boards[0], json.dumps(SAMPLE).encode())]
    jobs += [(b, Path(b).with_suffix(".kicad_plan").read_bytes()) for b in boards if Path(b).with_suffix(".kicad_plan").exists()]
    bad = 0
    with ThreadPoolExecutor(3) as pool:
        runs = [(b, p, pool.submit(drive, [server], b, p), pool.submit(drive, ORACLE, b, p)) for b, p in jobs]
        note = pool.submit(persons_note, server, boards[0])
        guard = pool.submit(refusals, server, boards[0])
    for board, plan, x, y in runs:
        name = Path(board).stem + (" without a plan" if plan is None else "")
        (mine, text), (ref, want) = x.result(), y.result()
        off = [(i, a, b) for i, (a, b) in enumerate(zip(mine, ref)) if a != b]
        for i, a, b in off[:3]:
            print("  ", name, "step", i, "\n     ours ", str(a)[:900], "\n     KiCad", str(b)[:900])
        same = bare(text or "") == bare(want or "")
        if not same:
            la, lb = bare(text or "").splitlines(), bare(want or "").splitlines()
            print("  ", name, "files differ:", next(((i, p, q) for i, (p, q) in enumerate(zip(la, lb)) if p != q), (len(la), len(lb))))
        bad += bool(off) or not same
        print(f"{name}: {len(mine)} commands, {len(off)} answers differ, file {'the same' if same else 'DIFFERS'}, {len(text or '')} bytes")
    guard.result()
    note.result()
    print("Files that are no plan were left alone, and so was the person's note")
    return bad


if __name__ == "__main__":
    sys.exit(1 if main(sys.argv[1], sys.argv[2:]) else 0)
