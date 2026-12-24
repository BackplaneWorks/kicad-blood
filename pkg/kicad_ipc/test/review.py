"""Exercise per-document review views from independent editor and agent clients."""
import json
import os
import subprocess
from pathlib import Path
import shutil
import sys
import tempfile
import threading
import time

from kipc import Client, ld, one

C = "kiapi.common.commands."


class Actor(Client):
    def ask(self, command, want="AS_OK", **options):
        status, msg, _, response = self.send("kiapi.backplane.v2." + command, ld(1, json.dumps(options)))
        assert status == want, (command, status, msg)
        if status == "AS_OK":
            return json.loads(one(response, 1))


def run(server, board):
    with tempfile.TemporaryDirectory() as root:
        path = Path(root) / Path(board).name
        shutil.copy(board, path)
        for sheet in Path(board).parent.glob("*.kicad_sch"):
            shutil.copy(sheet, root)
        socket = str(Path(root) / "review.sock")
        proc = subprocess.Popen([server, "--socket", socket, "--parent-pid", str(os.getpid()),
                                 "--human-client", "editor", str(path)])
        editor = Actor(socket, "editor")
        agent = Actor(socket, "agent:review")
        try:
            sheet = path.with_suffix(".kicad_sch")
            if sheet.exists():
                assert agent.send(C + "OpenDocument", b"\x08\x01" + ld(2, str(sheet)))[0] == "AS_OK"
            docs = editor.ask("ListDocuments")
            initial = editor.ask("GetReviewFocus", doc_id="pcb")
            assert initial["spec"] is None and initial["revision"] == 0
            got = []
            def watch():
                got.append(editor.ask("GetReviewFocus", doc_id=str(path), since_revision=0, wait_ms=5000))
            thread = threading.Thread(target=watch)
            thread.start()
            time.sleep(0.1)
            assert not got
            spec = {"nets": ["GND*"], "refs": ["U*"], "dim_others": 0.18,
                    "callout_ref": ["U1,检查 Ω"], "ratsnest": True, "focus": "auto"}
            view = agent.ask("SetReviewFocus", doc_id="pcb", spec=spec, if_revision=0)
            thread.join(2)
            assert got == [view] and view["revision"] == 1 and view["spec"] == spec
            assert view["actor"] == "agent:review" and view["seq"] == initial["seq"]
            assert not editor.ask("ClearReviewFocus", doc_id="pcb", if_revision=0)["ok"]
            for bad in (None, [], {"dim_others": 2}, {"width": -1}, {"nets": [2]}):
                agent.ask("SetReviewFocus", want="AS_BAD_REQUEST", doc_id="pcb", spec=bad)
            assert editor.ask("GetReviewFocus", doc_id="pcb") == view
            if sheet.exists():
                assert editor.ask("GetReviewFocus", doc_id="sch")["revision"] == 0
                schematic = agent.ask("SetReviewFocus", doc_id="sch", refs=["U1"])
                assert schematic["spec"] == {"refs": ["U1"]}
            clear = editor.ask("ClearReviewFocus", doc_id="pcb", if_revision=1)
            assert clear["ok"] and clear["spec"] is None and clear["revision"] == 2
            assert agent.ask("GetReviewFocus", doc_id="pcb", since_revision=1, wait_ms=1000) == clear
            assert editor.ask("ListDocuments") == docs
            assert path.read_bytes() == Path(board).read_bytes()
            print("Review focus delivery, isolation, stale revisions and unchanged documents passed")
        finally:
            agent.send("kiapi.backplane.Shutdown")
            assert proc.wait(timeout=10) == 0


if __name__ == "__main__":
    run(*sys.argv[1:])
