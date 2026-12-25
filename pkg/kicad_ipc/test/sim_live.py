"""Compare schematic simulation reads and run an actual divider on disposable copies.

Usage: sim_live.py SERVER path/to/demos/simulation/rectifier/rectifier.kicad_sch
       sim_live.py SERVER path/to/demos/simulation   (compare all demo sheets)
"""
from contextlib import contextmanager
import difflib
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import time

from kipc import Client, RUNTIME, decode, fields, ld, one, varint

SIM = "kiapi.backplane.sim."
DECK = "Divider\nV1 in 0 6\nR1 in out 1k\nR2 out 0 2k\n.end\n"


def number(index, value):
    return varint(index << 3) + varint(value)


@contextmanager
def session(binary, sheet):
    with tempfile.TemporaryDirectory() as root:
        project = Path(root) / "project"
        shutil.copytree(sheet.parent, project)
        sock = root + "/s"
        cache = Path(root) / "cache"
        env = dict(os.environ, XDG_CACHE_HOME=str(cache), KICAD_SHARE=str(Path(RUNTIME) / "share/kicad"))
        p = subprocess.Popen(binary + ["--socket", sock, "--parent-pid", str(os.getpid())],
                             env=env, stdout=subprocess.DEVNULL)
        try:
            client = Client(sock)
            end = time.monotonic() + 10
            while True:
                st, msg, _, data = client.send("kiapi.common.commands.OpenDocument",
                                               number(1, 1) + ld(2, str(project / sheet.name)))
                if st != "AS_NOT_READY" or time.monotonic() > end:
                    break
                time.sleep(0.025)
            assert st == "AS_OK", (st, msg)
            doc = ld(1, one(data, 1))
            if len(binary) == 1:
                st, _, _, caps = client.send("kiapi.backplane.GetCapabilities")
                assert st == "AS_OK"
                assert {b"sim-run", b"sim-run-points-cap", b"sim-thin-minmax"} <= {
                    v for n, _, v in fields(caps) if n == 5}
                for cmd in ("RunSimulation", "GetSimulationResult", "StopSimulation",
                            "GetSimulationSetup", "GetSimulationModels", "GetSimulationNetlist"):
                    assert (SIM + cmd).encode() in [v for n, _, v in fields(caps) if n == 6]

            def call(op, args=b"", expect="AS_OK"):
                st, msg, ty, data = client.send(SIM + op, doc + args)
                assert st == expect, (op, st, msg)
                if op == "GetSimulationNetlist" and st == "AS_OK" and len(binary) > 1:
                    data = expand_ibis_cache(data, cache)
                return ty, data

            yield call, str(project), client
            client.send("kiapi.backplane.Shutdown", number(1, 1))
            assert p.wait(10) == 0
        finally:
            if p.poll() is None:
                p.kill()
                p.wait(10)


def expand_ibis_cache(data, cache):
    """KiCad writes transient IBIS subcircuits, Blood sends their text inline."""
    deck = one(data, 1)
    if b".cache" not in deck:
        return data
    expanded = []
    positions = {}
    line_count = 0
    for i, line in enumerate(deck.splitlines(keepends=True), 1):
        positions[i] = line_count + 1
        match = re.fullmatch(rb'\.include "([^"]+/ibis/[^"/]+\.cache)"', line.strip())
        if match:
            source = Path(os.fsdecode(match[1])).resolve()
            assert source.is_relative_to(cache.resolve()), source
            line = source.read_bytes()
        expanded.append(line)
        line_count += line.count(b"\n")

    def pack(message, rewrite):
        out = bytearray()
        for n, wire, value in fields(message):
            value = rewrite(n, value)
            if wire == 2:
                out.extend(ld(n, value))
            else:
                assert wire == 0
                out.extend(number(n, value))
        return bytes(out)

    def rewrite(n, value):
        if n == 1:
            return b"".join(expanded)
        if n == 8:
            return pack(value, lambda k, v: positions[v] if k == 4 and v else v)
        return value

    return pack(data, rewrite)


def read(call, project):
    answers = []
    for op, args in (("GetSimulationModels", b""),
                     ("GetSimulationModels", ld(2, "R1") + ld(2, "absent") + number(3, 1)),
                     ("GetSimulationSetup", b""),
                     ("GetSimulationNetlist", b""),
                     ("GetSimulationNetlist", ld(2, ".op") + ld(3, number(3, 0)))):
        ty, reply = call(op, args)
        assert reply
        answers.append(decode(ty, reply).replace(project, "PROJECT"))
    return answers


def simulate(call):
    def run(cmd, args=b""):
        ty, b = call("RunSimulation", ld(2, cmd) + ld(13, DECK) + args)
        assert ty == SIM + "RunSimulationResponse"
        return b

    def collect(b):
        end = time.monotonic() + 15
        while one(b, 1) == 10:
            assert time.monotonic() < end
            _, b = call("GetSimulationResult", number(2, one(b, 15)) + number(3, 100))
        return b

    op = collect(run(".op", number(7, 1)))
    assert one(op, 1) == 1 and b"R1 in out" in one(op, 7), op[:500]
    values = {one(v, 1): struct.unpack("<d", one(v, 3, bytes(8)))[0]
              for n, _, v in fields(op) if n == 5}
    assert abs(values[b"out"] - 4) < 1e-8, values
    call("GetSimulationResult", number(2, one(op, 15) + 3), "AS_BAD_REQUEST")
    pending = run(".tran 1u 1m", number(11, 0) + number(12, 20) + number(16, 1) + ld(5, "v(out)"))
    assert one(pending, 1) == 10
    tran = collect(pending)
    assert one(tran, 1) == 1 and one(tran, 20) == 1, tran[:400]
    samples = [one(v, 6) for n, _, v in fields(tran) if n == 4 and one(v, 1) == b"out"]
    assert len(samples) == 1 and 0 < len(samples[0]) <= 160
    assert all(abs(x - 4) < 1e-8 for x, in struct.iter_unpack("<d", samples[0]))
    capped = collect(run(".tran 1u 1m", number(15, 80)))
    assert one(capped, 1) == 11 and one(capped, 23) == 80
    assert any(one(v, 1) == 16 for n, _, v in fields(capped) if n == 2)
    ac = collect(call("RunSimulation", ld(2, ".ac dec 4 1 100") +
                      ld(13, DECK.replace("0 6", "0 6 AC 1")) + ld(5, "v(out)"))[1])
    assert one(ac, 1) == 1 and one(ac, 12) == 9
    out = next(v for n, _, v in fields(ac) if n == 4 and one(v, 1) == b"out")
    assert all(abs(x - 2/3) < 1e-8 for x in struct.unpack("<9d", one(out, 6)))
    assert not any(struct.unpack("<9d", one(out, 7)))
    rectifier = collect(call("RunSimulation", number(12, 20))[1])
    assert one(rectifier, 1) == 1 and one(rectifier, 12) > 20
    long_run = run(".tran 1n 1m", number(11, 0) + number(9, 3000) + number(12, 20))
    _, stopped = call("StopSimulation", number(2, one(long_run, 15)))
    assert one(stopped, 1) == 1
    assert one(collect(long_run), 1) == 8
    print("Rectifier, 4 V divider, AC, async transient, thinning, cap, invalid run and cancellation passed")


def isolation(call, project, client, sheet):
    """A second document cannot collect or stop the first document's run."""
    other = Path(project).parent / "second"
    shutil.copytree(sheet.parent, other)
    path = other / sheet.name

    def opened():
        status, msg, _, body = client.send("kiapi.common.commands.OpenDocument",
                                          number(1, 1) + ld(2, str(path)))
        assert status == "AS_OK", (status, msg)
        return ld(1, one(body, 1))

    doc = opened()
    _, first = call("RunSimulation", ld(2, ".op") + ld(13, DECK) + number(11, 5000))
    assert one(first, 1) == 1
    for run_id in (0, one(first, 15)):
        assert client.send(SIM + "GetSimulationResult", doc + number(2, run_id))[0] == "AS_BAD_REQUEST"
    status, msg, _, result = client.send(SIM + "RunSimulation", doc + ld(2, ".op") +
                                         ld(13, DECK.replace("0 6", "0 9")) + number(11, 5000) + number(7, 1))
    assert status == "AS_OK" and one(result, 1) == 1, (status, msg, result[:200])
    assert call("GetSimulationResult")[1] == first
    _, pending = call("RunSimulation", ld(2, ".tran 1n 1m") + ld(13, DECK) + number(11, 0))
    assert one(pending, 1) == 10
    status, _, _, stopped = client.send(SIM + "StopSimulation", doc)
    assert status == "AS_OK" and not one(stopped, 1, 0)
    assert one(call("StopSimulation")[1], 1) == 1
    assert client.send(SIM + "GetSimulationResult", doc)[3] == result
    assert one(call("GetSimulationResult", number(3, 5000))[1], 1) == 8
    # Close one of two active runs. The surviving solver must still be stoppable.
    long_run = ld(2, ".tran 1n 1m") + ld(13, DECK) + number(11, 0) + number(12, 20)
    assert one(client.send(SIM + "RunSimulation", doc + long_run)[3], 1) == 10
    assert one(call("RunSimulation", long_run)[1], 1) == 10
    assert client.send("kiapi.common.commands.CloseDocument", doc)[0] == "AS_OK"
    assert one(call("StopSimulation")[1], 1) == 1
    assert client.send(SIM + "GetSimulationResult", opened())[0] == "AS_BAD_REQUEST"
    print("Independent simulation results, cancellation and close/reopen passed")


def edit_workbook(call, project):
    # Work only on the session's disposable rectifier copy.
    for invalid in (b"", ld(2, "bad"), number(7, 1), ld(8, "bad"), ld(2, ".op") + number(6, 999)):
        call("SetSimulationSetup", invalid, expect="AS_BAD_REQUEST")
    edit = (ld(2, ".ac dec 10 1 1Meg") + ld(3, number(3, 0) + number(5, 1))
            + ld(4, "V(out)") + ld(5, ld(1, "MAX V(out)") + ld(2, "3~V")))
    replies = []
    for args in (edit, edit, ld(8, "pspice"), number(6, 0) + number(7, 1)):
        ty, data = call("SetSimulationSetup", args)
        replies.append(decode(ty, data).replace(project, "PROJECT"))
        assert one(data, 1) == one(call("GetSimulationSetup")[1], 1)
    return replies


def compare(server, sheet, run_solver):
    with session([RUNTIME + "/bin/kicad-cli", "api-server"], sheet) as oracle:
        expected = read(*oracle[:2])
        if sheet.name == "rectifier.kicad_sch":
            saved = edit_workbook(*oracle[:2])
    with session([server], sheet) as blood:
        actual = read(*blood[:2])
        for i, (a, b) in enumerate(zip(expected, actual), 1):
            diff = "\n".join(difflib.unified_diff(a.splitlines(), b.splitlines())) if a != b else ""
            assert a == b, f"{sheet.name} query {i}\n{diff[:800]}"
        print(sheet.name, "all five simulation queries match kicad-cli")
        if run_solver:
            simulate(blood[0])
            isolation(*blood, sheet)
    if sheet.name == "rectifier.kicad_sch":
        with session([server], sheet) as fresh:
            got = edit_workbook(*fresh[:2])
            for a, b in zip(saved, got):
                assert a == b, "\n".join(difflib.unified_diff(a.splitlines(), b.splitlines()))[:1000]
            print("Simulation setup validation, tab edits and readback match kicad-cli")


if __name__ == "__main__":
    source = Path(sys.argv[2]).resolve()
    if source.is_dir():
        sheets = sorted(source.rglob("*.kicad_sch"))
        assert sheets, source
        for sheet in sheets:
            compare(sys.argv[1], sheet, sheet.name == "rectifier.kicad_sch")
    else:
        compare(sys.argv[1], source, True)
