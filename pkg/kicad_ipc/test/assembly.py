"""Exercise the native assembly commands over NNG, using KiCad for mate transforms."""
import json
import math
from pathlib import Path
import sys
import tempfile

from oracle_diff import C, RUNTIME, Side, ld, one

BP = "kiapi.backplane."


def call(side, cmd, model, extra=b""):
    status, words, name, data = side.ask(BP + cmd, ld(2, json.dumps(model)) + extra)
    assert status == "AS_OK" and name == BP + "AssemblyResponse", (cmd, status, words, name)
    return data


def run(server, board):
    with tempfile.TemporaryDirectory() as root:
        oracle = Side("oracle", [RUNTIME + "/bin/kicad-cli", "api-server"], root, board)
        native = Side("native", [server], root, board)
        try:
            for side in (oracle, native):
                assert side.ask(C + "OpenDocument", b"\x08\x03" + ld(2, side.path))[0] == "AS_OK"

            instances = [{"id": key, "source": native.path} for key in ("a", "b", "c")]
            instances[0]["transform"] = {"translation": [50, 20, 0], "rotation": [0, 0, 90]}
            mates = [
                {"id": "child", "first_instance": "b", "second_instance": "c",
                 "first": [1, 2, 3], "second": [3, 1, 2], "type": "axis",
                 "first_axis": [1, 0, 0], "second_axis": [0, 0, 1]},
                {"id": "parent", "first_instance": "a", "second_instance": "b",
                 "first": [10, 0, 0], "second": [0, 2, 0]},
            ]
            manifest = {"schema": 1, "instances": instances, "mates": mates}
            for opposing in (True, False):
                mates[0]["opposing"] = opposing
                outputs = []
                for side in (oracle, native):
                    result = call(side, "ResolveAssemblyMates", manifest)
                    assert one(result, 1) == 1, result
                    outputs.append(json.loads(one(result, 3))["instances"])
                assert len(outputs[0]) == len(outputs[1]) == 3
                for a, b in zip(*outputs):
                    for key in ("translation", "rotation"):
                        for x, y in zip(a["transform"][key], b["transform"][key], strict=True):
                            assert math.isclose(x, y, abs_tol=1e-7), (key, a, b)

            cycle = {"id": "cycle", "first_instance": "c", "second_instance": "a"}
            for side in (oracle, native):
                failure = call(side, "ResolveAssemblyMates", dict(manifest, mates=mates + [cycle]))
                assert one(failure, 1) == 2 and one(failure, 5) == b"assembly mate constraints could not be applied"
                failure = call(side, "ExportAssemblyStep", manifest)
                assert one(failure, 1) == 2 and one(failure, 5) == b"output_path is required"

            pins = [{"instance": k, "reference": "R1", "pad": str(n)} for k,n in zip("abc", [1,2,1])]
            links = [{"name": "test", "endpoints": pins[:2]}, {"endpoints": pins[1:]}]
            wired = dict(manifest, electrical={"links": links})
            sync = "SyncAssemblyElectrical"
            for model, expected in [(manifest, 2), (wired, 1),
                                    (dict(manifest, electrical={"links": [{"endpoints": [pins[0], dict(pins[1], pad="missing")]}]}), 2),
                                    (dict(manifest, electrical={"links": [{"endpoints": [pins[0], None]}]}), 2),
                                    (dict(manifest, electrical={"links": [links[0], dict(links[1], name="bad")]}), 2)]:
                results = [call(side, sync, model) for side in (oracle, native)]
                for result in results:
                    assert one(result, 1) == expected, result
                a, b = [json.loads(one(result, 6)) for result in results]
                assert a == b, (a, b)
                if expected == 1:
                    assert a["changed"] and a["links"][0]["system_net"] == a["links"][1]["system_net"]
                    saved = Path(root) / "snap.json"
                    result = call(native, sync, wired, ld(1, str(saved)) + b"\x18\x01")
                    assert one(result, 1) == 1 and one(result, 2).decode() == str(saved)
                    stored = json.loads(saved.read_bytes())
                    assert stored["electrical"]["snapshot"] == a
                    for side in (oracle, native):
                        assert not json.loads(one(call(side, sync, stored), 6))["changed"]
                    forbidden = Path(root) / "forbidden.kicad_pcb"
                    denied = call(native, sync, wired, ld(1, str(forbidden)) + b"\x18\x01")
                    assert one(denied, 1) == 2 and not forbidden.exists()

            out = Path(root) / "assembly.step"
            exported = call(native, "ExportAssemblyStep", manifest, ld(3, str(out)))
            assert one(exported, 1) == 1 and one(exported, 2).decode() == str(out), exported[:180]
            step = out.read_text().splitlines()
            assert step.count("ISO-10303-21;") == step.count("END-ISO-10303-21;") == 1
            assert sum("=MANIFOLD_SOLID_BREP(" in line for line in step) == 3
            doc = ld(1, b"\x08\x03" + ld(4, native.file))
            reply = native.ask(BP + "plan.VerifyPlan", doc)
            assert reply[0] == "AS_OK" and reply[2] == BP + "plan.VerifyPlanResponse", reply[:3]
            print("Assembly mate, electrical snapshot, STEP and VerifyPlan checks passed")
        finally:
            native.close()
            oracle.close()


if __name__ == "__main__":
    run(*sys.argv[1:])
