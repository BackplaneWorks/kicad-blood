"""Exercise approval, stop, actual copper, and zone promotion over live IPC."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from kipc import fields, ld, one
from review import Actor, C

PLAN = "kiapi.backplane.plan."


def run(server, board):
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / board.name
        shutil.copy(board, path)
        sock = str(path.parent / "plan.sock")
        proc = subprocess.Popen([server, "--socket", sock, "--human-client", "editor", "--parent-pid", str(os.getpid()), str(path)])
        try:
            agent = Actor(sock, "agent:route")
            editor = Actor(sock, "editor")
            doc = ld(1, b"\x08\x03" + ld(4, path.name))

            def call(name, req=b"", client=agent):
                st, msg, _, out = client.send(PLAN + name, doc + req)
                assert st == "AS_OK", (name, st, msg)
                return out

            def created(out):
                return [v.decode() for k, _, v in fields(out) if k == 7]

            net = "Net-(D5-K)"
            parts = agent.ask("ListItems", kinds=["segment", "via"], sexpr=True)["items"]
            remove = [p["id"] for p in parts if net in p["sexpr"]]
            assert remove
            req = ld(1, doc) + b"".join(ld(2, ld(1, uid)) for uid in remove)
            assert agent.send(C + "DeleteItems", req)[0] == "AS_OK"
            outline = [[160, 80], [161, 80], [161, 81], [160, 81]]
            proposal = dict(groups=[dict(id="g-1", nets=[net])],
                            corridors=[dict(id="c-1", group="g-1", layer="F.Cu", path=[[160, 80], [161, 81]])],
                            planes=[dict(id="p-1", layer="F.Cu", net=net, outline=[outline])])
            call("ProposePlan", ld(2, json.dumps(proposal)))
            assert one(call("RoutePlan"), 1) == 1
            approve = ld(2, "F.Cu") + b"\x20\x01"
            assert agent.send(PLAN + "ApprovePlan", doc + approve)[0] == "AS_BAD_REQUEST"
            call("ApprovePlan", approve, editor)
            call("StopPlanRouting")
            # Nothing was being routed, so nothing was stopped; planes stay
            # approved, as in KiCad, and with no corridor left they are poured.
            idle = call("RoutePlan")
            assert one(idle, 1) == 1 and not one(idle, 2, 0), idle
            zones = created(idle)
            assert len(zones) == 1
            call("ApprovePlan", approve, editor)
            step = call("RoutePlan", ld(2, "c-1") + b"\x18\x01")
            tracks = created(step)
            assert one(step, 3) == b"c-1", step
            if not tracks:
                assert one(step, 6) and not one(step, 4, 0), step
                assert json.loads(one(step, 8))["c-1"]["state"] == "failed"
            else:
                assert one(step, 4) == 1, step
            # The corridor just worked on goes back to planning: stopped, once.
            state = json.loads(one(call("GetPlan"), 1))["corridors"][0]["status"]
            call("UpdatePlan", ld(3, '[{"op": "status", "id": "c-1", "status": "proposed"}]'), editor)
            assert one(call("RoutePlan"), 2) == 1
            call("UpdatePlan", ld(3, json.dumps([dict(op="status", id="c-1", status=state)])), editor)
            assert not created(call("RoutePlan"))
            items = agent.ask("GetItem", uuids=tracks + zones)["items"]
            assert len(items) == len(tracks) + 1
            assert all(net in i["sexpr"] for i in items)
            assert any(i["sexpr"].startswith("(zone") and '"plan:p-1"' in i["sexpr"] for i in items)
            assert path.read_bytes() == board.read_bytes()
            print("Plan approval, stop, routing and plane passed", len(tracks), "copper items")
        finally:
            proc.terminate()
            proc.wait(timeout=5)


if __name__ == "__main__":
    run(sys.argv[1], Path(sys.argv[2]))
