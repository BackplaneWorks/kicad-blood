"""Compare schematic simulation reads and run an actual divider on disposable copies.

Usage: sim_live.py SERVER path/to/demos/simulation/rectifier/rectifier.kicad_sch
"""
from contextlib import contextmanager
import difflib
import os
from pathlib import Path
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
        p = subprocess.Popen(binary + ["--socket", sock, "--parent-pid", str(os.getpid())],
                             stdout=subprocess.DEVNULL)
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
                return ty, data

            yield call, str(project)
            client.send("kiapi.backplane.Shutdown", number(1, 1))
            assert p.wait(10) == 0
        finally:
            if p.poll() is None:
                p.kill()
                p.wait(10)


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
    long_run = run(".tran 1n 200u", number(11, 0) + number(9, 3000) + number(12, 20))
    _, stopped = call("StopSimulation", number(2, one(long_run, 15)))
    assert one(stopped, 1) == 1
    assert one(collect(long_run), 1) == 8
    print("Rectifier, 4 V divider, AC, async transient, thinning, cap, invalid run and cancellation passed")


if __name__ == "__main__":
    sheet = Path(sys.argv[2]).resolve()
    with session([RUNTIME + "/bin/kicad-cli", "api-server"], sheet) as oracle:
        expected = read(*oracle)
    with session([sys.argv[1]], sheet) as blood:
        actual = read(*blood)
        for a, b in zip(expected, actual):
            assert a == b, "\n".join(difflib.unified_diff(a.splitlines(), b.splitlines()))[:800]
        print("All five simulation queries match kicad-cli")
        simulate(blood[0])
