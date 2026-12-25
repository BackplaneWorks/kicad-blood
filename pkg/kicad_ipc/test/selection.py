"""Selections of several people and agents, and cross-probing between schematics, boards and a multi-board system.

usage: selection.py SERVER [BOARD.kicad_pcb with its schematic beside it]"""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time

from kipc import Client, ld, one

ROOT = Path(__file__).resolve().parents[3]


class Actor(Client):
    def ask(self, command, want="AS_OK", **options):
        status, msg, _, response = self.send("kiapi.backplane.v2." + command, ld(1, json.dumps(options)))
        assert status == want, (command, options, status, msg)
        return json.loads(one(response, 1)) if status == "AS_OK" else msg

    def open(self, path):
        kind = b"\x08\x03" if str(path).endswith("_pcb") else b"\x08\x01"
        status, msg = self.send("kiapi.common.commands.OpenDocument", kind + ld(2, str(path)))[:2]
        assert status == "AS_OK", msg


class Running:
    def __init__(self, server, *paths):
        self.dir = tempfile.TemporaryDirectory()
        self.socket = str(Path(self.dir.name) / "s.sock")
        self.proc = subprocess.Popen([server, "--socket", self.socket, "--parent-pid", str(os.getpid()), *map(str, paths)])

    def __enter__(self):
        return lambda name: Actor(self.socket, name)

    def __exit__(self, *_):
        Actor(self.socket, "end").send("kiapi.backplane.Shutdown")
        assert self.proc.wait(timeout=20) == 0
        self.dir.cleanup()


def drawn(name, root):
    """A schematic with a four-pin J1 and its nets; the sample's own are empty."""
    font = "(effects (font (size 1.27 1.27)))"
    nets = ["+3V3", "GND", "I2C_SDA", "I2C_SCL"]
    pins = "".join(f'(pin passive line (at 0 {-2.54 * i:g} 0) (length 2.54) (name "P{i}" {font}) (number "{i + 1}" {font}))' for i in range(4))
    labels = "".join(f'(global_label "{n}" (shape input) (at 50.8 {50.8 + 2.54 * i:g} 180) {font} (uuid "20000000-0000-4000-8000-00000000000{i}"))' for i, n in enumerate(nets))
    prop = lambda k, v: f'(property "{k}" "{v}" (at 0 0 0) {font})'
    return f"""(kicad_sch (version 20250114) (generator "eeschema") (uuid "{root}") (paper "A4")
      (lib_symbols (symbol "a:Conn" (in_bom yes) (on_board yes) {prop("Reference", "J")} {prop("Value", "Conn")} (symbol "Conn_1_1" {pins})))
      {labels}
      (symbol (lib_id "a:Conn") (at 50.8 50.8 0) (unit 1) (in_bom yes) (on_board yes) (uuid "30000000-0000-4000-8000-000000000001")
        {prop("Reference", "J1")} {prop("Value", "Conn")} (instances (project "{name}" (path "/{root}" (reference "J1") (unit 1))))))"""


def places(reply):
    return {Path(t["document"]["path"]).name: t for t in reply["targets"]}


def system(server):
    with tempfile.TemporaryDirectory() as tmp:
        base = Path(tmp) / "sample"
        shutil.copytree(ROOT / "examples/multiboard_sample", base)
        boards = [base / n / f"{n}.kicad_pcb" for n in ("carrier", "daughter")]
        sheets = [b.with_suffix(".kicad_sch") for b in boards]
        for i, p in enumerate(sheets):
            p.write_text(drawn(p.stem, f"10000000-0000-4000-8000-00000000000{i + 1}"))
        mb, asm = str(base / "system.kicad_mbsch"), str(base / "system.kicad_mbasm")
        with Running(server, boards[0]) as connect:
            host = connect("host")
            for p in (boards[1], *sheets):
                host.open(p)
            # One name of a connector on two boards: each document answers for its own.
            got = places(host.ask("CrossProbe", doc_id=str(boards[0]), references=["J1"]))
            assert set(got) == {"carrier.kicad_sch"}, set(got)
            assert got["carrier.kicad_sch"]["references"] == ["J1"] and got["carrier.kicad_sch"]["uuids"] == ["30000000-0000-4000-8000-000000000001"]
            for f in (mb, asm):
                host.ask("SetSelection", doc_id=f, uuids=["carrier"])
            got = places(host.ask("CrossProbe", doc_id=str(boards[0]), pins=["J1.3"]))
            assert got["carrier.kicad_sch"]["pins"] == ["J1.3"], got
            assert got["system.kicad_mbsch"]["pins"] == ["carrier:J1.3"], got
            assert set(got) == {"carrier.kicad_sch", "system.kicad_mbsch"}
            assert [got[n]["document"]["kind"] for n in sorted(got)] == ["sch", "mbsch"]
            assert got["carrier.kicad_sch"]["document"]["project"] == str(base / "carrier/carrier.kicad_pro")
            # From the system: a connector of one board, or the same name on both.
            got = places(host.ask("CrossProbe", doc_id=mb, references=["daughter:J1"]))
            assert set(got) == {"daughter.kicad_pcb", "daughter.kicad_sch", "system.kicad_mbasm"}, set(got)
            assert got["system.kicad_mbasm"]["uuids"] == ["daughter:J1"]
            got = places(host.ask("CrossProbe", doc_id=mb, references=["J1"]))
            assert set(got) == {"carrier.kicad_pcb", "carrier.kicad_sch", "daughter.kicad_pcb", "daughter.kicad_sch", "system.kicad_mbasm"}, set(got)
            assert set(places(host.ask("CrossProbe", doc_id=mb, references=["J1"], to_doc_id=str(boards[1])))) == {"daughter.kicad_pcb"}
            got = places(host.ask("CrossProbe", doc_id=asm, uuids=["carrier"]))
            assert set(got) == {"carrier.kicad_pcb", "carrier.kicad_sch", "system.kicad_mbsch"}, set(got)
            got = places(host.ask("CrossProbe", doc_id=str(sheets[0]), nets=["GND"]))
            assert "GND" in got["carrier.kicad_pcb"]["nets"] and "daughter.kicad_pcb" not in got, got
            # No guess among several documents.
            assert "carrier.kicad_pcb" in host.ask("CrossProbe", want="AS_BAD_REQUEST", references=["J1"])
            assert "daughter.kicad_pcb" in host.ask("SetSelection", want="AS_BAD_REQUEST", doc_id="pcb", references=["J1"])
            assert "wrong" in host.ask("SetSelection", want="AS_BAD_REQUEST", doc_id=str(base / "wrong.kicad_mbsch"), uuids=["x"])
            missing = host.ask("SetSelection", doc_id=mb, references=["carrier:J1", "nobody:J1"], nets=["no"])
            assert missing["not_found"] == {"uuids": [], "references": ["nobody:J1"], "pins": [], "nets": ["no"]}
            assert missing["selection"]["target"]["references"] == ["carrier:J1"]


def people(server):
    """Two users over one connection's name, one of them in two views."""
    with tempfile.TemporaryDirectory() as tmp:
        for n in ("carrier", "daughter"):
            shutil.copytree(ROOT / "examples/multiboard_sample" / n, Path(tmp) / n)
        a, b = (str(Path(tmp) / n / f"{n}.kicad_pcb") for n in ("carrier", "daughter"))
        with Running(server, a) as connect:
            host, agent = connect("backplane"), connect("agent:1")
            only = host.ask("SetSelection", actor="user:1", references=["J1"])
            assert only["selection"]["target"]["document"]["path"] == a
            host.open(b)
            host.ask("SetSelection", actor="user:1", doc_id=b, references=["J1"])
            host.ask("SetSelection", actor="user:2", doc_id=a, references=["R1"])
            # Another client of the same actor name is somebody else.
            agent.ask("SetSelection", actor="user:1", doc_id=a, references=["R1"])
            who = lambda **o: sorted((s["client"], s["actor"], Path(s["target"]["document"]["path"]).stem) for s in host.ask("GetSelection", **o)["selections"])
            assert who() == [("agent:1", "user:1", "carrier"), ("backplane", "user:1", "carrier"), ("backplane", "user:1", "daughter"), ("backplane", "user:2", "carrier")]
            assert who(actor="user:2") == [("backplane", "user:2", "carrier")]
            # Closing one view leaves the other, and everyone else.
            assert host.ask("SetSelection", actor="user:1", doc_id=b)["cleared"] == 1
            assert who() == [("agent:1", "user:1", "carrier"), ("backplane", "user:1", "carrier"), ("backplane", "user:2", "carrier")]
            host.ask("SetSelection", actor="user:1", doc_id=b, references=["J1"])
            assert host.ask("SetSelection", actor="user:1", all=True)["cleared"] == 2
            assert who() == [("agent:1", "user:1", "carrier"), ("backplane", "user:2", "carrier")]

            # A probe without items is of what the actor has selected.
            assert host.ask("CrossProbe", actor="user:2", doc_id=a)["source"]["references"] == ["R1"]
            assert host.ask("CrossProbe", actor="user:3", doc_id=a)["source"]["references"] == []

            now = host.ask("GetSelection", doc_id=a)
            held = []
            wait = lambda **o: threading.Thread(target=lambda: held.append((connect("w").ask("GetSelection", doc_id=a, wait_ms=5000, since_revision=now["revision"], **o), time.time())))
            t = wait(epoch=now["epoch"])
            t.start()
            time.sleep(0.2)
            host.ask("SetSelection", actor="user:2", doc_id=b, references=["J1"])  # another document
            host.ask("SetSelection", actor="user:2", doc_id=a, references=["R1"])  # the same again
            time.sleep(0.2)
            assert not held
            host.ask("SetSelection", actor="user:2", doc_id=a, references=["J1"], add=True)
            t.join(2)
            assert held[0][0]["revision"] > now["revision"]
            assert [s["target"]["references"] for s in held[0][0]["selections"] if s["actor"] == "user:2"] == [["R1", "J1"]]
            start = time.time()
            other = host.ask("GetSelection", doc_id=a, since_revision=held[0][0]["revision"], epoch="other", wait_ms=5000)
            assert other["epoch"] == now["epoch"] and time.time() - start < 1
            # One that runs out is a change too.
            now = host.ask("SetSelection", actor="user:4", doc_id=a, references=["J1"], ttl_ms=400)
            start = time.time()
            after = host.ask("GetSelection", doc_id=a, since_revision=now["revision"], wait_ms=5000)
            assert 0.2 < time.time() - start < 2 and not [s for s in after["selections"] if s["actor"] == "user:4"]
            # Pointing keeps the selection.
            over = host.ask("SetSelection", actor="user:2", doc_id=a, hover="x")["selection"]["target"]
            assert over["hover"] == "x" and over["references"] == ["R1", "J1"]
            for wrong in ({"references": "R1"}, {"uuids": [1]}, {"ttl_ms": -1}, {"sheet_path": "/x"}, {"all": True}, {"add": 1}):
                host.ask("SetSelection", want="AS_BAD_REQUEST", doc_id=a, **{"references": ["R1"], **wrong})
            # Closing a document ends the wait for it and its selections.
            assert ("backplane", "user:2", "daughter") in who()
            now = host.ask("GetSelection", doc_id=b)
            ended = []
            t = threading.Thread(target=lambda: ended.append(connect("w").ask("GetSelection", want="AS_BAD_REQUEST", doc_id=b, wait_ms=5000, since_revision=now["revision"])))
            t.start()
            time.sleep(0.2)
            assert not ended
            assert host.send("kiapi.common.commands.CloseDocument", ld(1, b"\x08\x03" + ld(4, "daughter.kicad_pcb")))[0] == "AS_OK"
            t.join(2)
            assert "no open document" in ended[0] and {w[2] for w in who()} == {"carrier"}
            assert all(not d["modified"] for d in host.ask("ListDocuments")["documents"])


def project(server, board):
    """Every part and pin of a real design, there and back."""
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(board).parent
        work = Path(tmp) / "p"
        shutil.copytree(folder, work, ignore=lambda d, names: [n for n in names if not n.startswith(("fp-lib", "sym-lib")) and not n.endswith((".kicad_pcb", ".kicad_sch", ".kicad_pro", ".kicad_sym")) and not (Path(d) / n).is_dir()])
        pcb = str(work / Path(board).name)
        sch = str(Path(pcb).with_suffix(".kicad_sch"))
        with Running(server, pcb) as connect:
            host = connect("host")
            host.open(sch)
            timed = time.time()
            first = host.ask("CrossProbe", doc_id=pcb, uuids=["none"])
            first_time = time.time() - timed
            assert first["not_found"]["uuids"] == ["none"] and first["targets"] == []
            items = host.ask("ListItems", doc_id=pcb)["items"]
            feet = [i["id"] for i in items if i["kind"] == "footprint"]
            timed, parts, pins, slow = time.time(), 0, 0, 0.0
            for f in feet[:150]:
                t = time.time()
                there = host.ask("CrossProbe", doc_id=pcb, uuids=[f])
                slow = max(slow, time.time() - t)
                refs = there["source"]["references"]
                for hit in there["targets"]:
                    assert hit["sheet_path"].startswith("/") and hit["sheet_file"].endswith(".kicad_sch")
                    back = host.ask("CrossProbe", doc_id=sch, sheet_path=hit["sheet_path"], uuids=hit["uuids"])
                    assert f in [u for t in back["targets"] for u in t["uuids"]], (refs, hit, back)
                    parts += 1
            nets = 0
            for hit in host.ask("CrossProbe", doc_id=pcb, nets=["GND"])["targets"]:
                assert hit["nets"] == ["GND"]
                nets += len(hit["uuids"])
                pin = host.ask("CrossProbe", doc_id=sch, sheet_path=hit["sheet_path"], uuids=hit["uuids"])
                for t in pin["targets"]:
                    for p in t["pins"]:
                        assert host.ask("CrossProbe", doc_id=pcb, pins=[p])["targets"], p
                        pins += 1
            assert parts and pins and nets, (parts, pins, nets)
            sheets = 0
            for i in host.ask("ListItems", doc_id=sch, kinds=["sheet"], sexpr=True)["items"]:
                # A sheet stands for all parts on it, and its own file for the whole schematic.
                got = host.ask("CrossProbe", doc_id=sch, uuids=[i["id"]])
                where = f'{host.ask("SetSelection", doc_id=sch, uuids=[i["id"]])["selection"]["target"]["sheet_path"]}/{i["id"]}'
                file = re.search(r'"Sheet ?file"\s+"([^"]+)"', i["sexpr"]).group(1)
                host.open(work / file)
                own = host.ask("ListItems", doc_id=str(work / file), kinds=["symbol"], sexpr=True)["items"]
                own = [s["id"] for s in own if '"#' not in s["sexpr"]]
                feet_here = [u for t in got["targets"] for u in t["uuids"]]
                if not own or not feet_here:
                    continue
                one = host.ask("SetSelection", doc_id=str(work / file), sheet_path=where, uuids=own)["selection"]["target"]
                assert one["document"]["path"] == sch and one["sheet_path"] == where and one["sheet_file"] == str(work / file)
                assert set(one["references"]) <= set(got["targets"][0]["references"]) or len(one["references"]) > len(feet_here)
                others = host.ask("CrossProbe", doc_id=sch, uuids=own[:1])["source"]["references"]
                if len(others) > 1:
                    # Used more than once: which one is asked, never guessed.
                    assert "give sheet_path" in host.ask("SetSelection", want="AS_BAD_REQUEST", doc_id=sch, uuids=own[:1])
                sheets += 1
            print(f"{Path(board).name}: {parts} parts and {pins} pins there and back, {nets} items of GND, {sheets} sheets; first probe {first_time * 1000:.0f} ms, then at most {slow * 1000:.0f} ms")


if __name__ == "__main__":
    system(sys.argv[1])
    people(sys.argv[1])
    for board in sys.argv[2:]:
        project(sys.argv[1], board)
    print("Selections and cross-probing passed")
