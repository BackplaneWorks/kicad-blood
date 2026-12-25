"""Check live instance resolution through v2 on QPP, including an unsaved child edit."""
import json
import os
from pathlib import Path
import subprocess
import shutil
import sys
import tempfile

from kipc import Client, ld, one, varint

BOARD_ROOT = Path(os.environ.get("KICAD_TEST_PROJECTS") or os.environ.get("KICAD_BOARDS")
                  or os.environ.get("BOARD_ROOT") or Path.home() / "Documents/kicad-boards")
QPP_DIR = BOARD_ROOT / "Quad_Power_Profiler/boards/quad_power_profiler"


def ufield(key, value):
    return varint(key << 3) + varint(value)


V2 = "kiapi.backplane.v2."


class Actor(Client):
    def ask(self, rpc, want="AS_OK", **args):
        status, reason, _, result = self.send(V2 + rpc, ld(1, json.dumps(args)))
        assert status == want, (rpc, status, reason)
        return json.loads(one(result, 1)) if status == "AS_OK" else None


def exercise(c):
    apis = {d["name"] for d in c.ask("DescribeApi")["commands"]}
    assert {V2 + name for name in ("SchHierarchyInstances", "SchResolveSheetInstance",
                                    "SchResolveSymbolByRef")} <= apis
    for bad in ({"path": "other"}, {"include_symbols": "no"}, {"doc_id": "absent"}):
        c.ask("SchHierarchyInstances", want="AS_BAD_REQUEST", **bad)
    c.ask("SchResolveSheetInstance", want="AS_BAD_REQUEST")
    assert not c.ask("SchResolveSheetInstance", sheet_path="missing")["ok"]
    assert not c.ask("SchResolveSymbolByRef", reference="missing")["units"]
    summary = c.ask("SchHierarchyInstances", include_symbols=False)
    assert (summary["sheet_count"], summary["symbol_instance_count"], summary["net_count"]) == (12, 1888, 783)
    assert not summary["symbols"]
    channels = sorted((s for s in summary["sheets"] if s["file_name"] == "channel.kicad_sch"),
                      key=lambda s: s["name"])
    assert len({s["uuid_path"] for s in channels}) == 4
    assert all(s["total_file_instances"] == 4 for s in channels)
    report = c.ask("SchHierarchyInstances")
    assert len(report["symbols"]) == 1888 and not any(s["pins"] for s in report["symbols"])
    instances = []
    for idx, (sheet, key) in enumerate(zip(channels, ("human_path", "uuid_path", "name", "page")), 2):
        ref = f"U{idx}01"
        detail = c.ask("SchResolveSheetInstance", sheet_path=sheet[key])
        assert detail["sheet"] == sheet and detail["nets"]
        symbols = [s for s in detail["symbols"] if s["refdes"] == ref]
        assert symbols and all(s["sheet_uuid_path"] == sheet["uuid_path"] for s in symbols)
        assert symbols == c.ask("SchResolveSymbolByRef", reference=ref)["units"]
        assert symbols[0]["pins"] and all(p["net_name"] in detail["nets"]
                                          for p in symbols[0]["pins"] if p["net_name"])
        if idx == 2:
            thin = c.ask("SchResolveSheetInstance", sheet_path=sheet["human_path"].rstrip("/"),
                         include_pins=False)
            assert thin["nets"] == detail["nets"] and not any(s["pins"] for s in thin["symbols"])
            units = c.ask("SchResolveSymbolByRef", reference=ref, include_pins=False)["units"]
            assert len(units) == len(symbols) and not any(u["pins"] for u in units)
        instances.append(symbols[0])
    assert len({s["full_uuid_path"] for s in instances}) == 4
    assert len({s["symbol_uuid"] for s in instances}) == 1

    # Open the shared backing file via v1, then delete one unit without saving.
    spec = ufield(1, 1) + ld(3, ld(2, channels[0]["human_path"]))
    status, msg, *_ = c.send("kiapi.common.commands.GetItems", ld(1, ld(1, spec)) + ufield(2, 35))
    assert status == "AS_OK", msg
    doc = "channel.kicad_sch"
    seq = c.ask("ListItems", doc_id=doc)["seq"]
    edit = {"id": instances[0]["symbol_uuid"], "delete": True}
    assert c.ask("AtomicCommit", doc_id=doc, base_seq=seq, edits=[edit])["status"] == "OK"
    after = c.ask("SchHierarchyInstances", doc_id="quad_power_profiler.kicad_sch")
    assert after["symbol_instance_count"] == 1884
    assert not any(s["symbol_uuid"] == edit["id"] for s in after["symbols"])


def run_hierarchy(server):
    with tempfile.TemporaryDirectory() as tmp:
        for sheet in QPP_DIR.glob("*.kicad_sch"):
            shutil.copy(sheet, tmp)
        root = Path(tmp) / "quad_power_profiler.kicad_sch"
        child = Path(tmp) / "channel.kicad_sch"
        original = child.read_bytes()
        socket = str(Path(tmp) / "hierarchy.sock")
        proc = subprocess.Popen([server, "--socket", socket, "--parent-pid", str(os.getpid()), str(root)])
        client = Actor(socket, "agent:hierarchy")
        try:
            exercise(client)
        finally:
            client.send("kiapi.backplane.Shutdown")
            assert proc.wait(20) == 0
        assert child.read_bytes() == original
        print("QPP: 12 sheets, 1888 symbols, 783 nets, four selectors and shared unsaved edit passed")


if __name__ == "__main__":
    run_hierarchy(sys.argv[1])
