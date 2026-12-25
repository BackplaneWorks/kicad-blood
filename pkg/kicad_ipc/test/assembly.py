"""Exercise the native assembly commands over NNG, using KiCad for mate transforms."""
import json
import math
import os
import re
from pathlib import Path
import subprocess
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

            project = Path(__file__).resolve().parents[3]
            common = subprocess.check_output(
                ["git", "rev-parse", "--path-format=absolute", "--git-common-dir"],
                cwd=project, text=True).strip() if (project / ".git").exists() else project / ".git"
            demo = (Path(common).parent / ".ref/Backplane_KiCad/demos/multiboard-mezzanine/system.kicad_mbasm")
            if demo.is_file():
                for command in ("GetAssembly", "ResolveAssemblyMates"):
                    manifests = []
                    for side in (oracle, native):
                        status, _, kind, data = side.ask(BP + command, ld(1, str(demo)))
                        assert status == "AS_OK" and kind == BP + "AssemblyResponse"
                        assert one(data, 1) == 1, data
                        assert not one(data, 6)
                        manifests.append(json.loads(one(data, 3)))
                    assert manifests[0] == manifests[1], manifests
                    assert manifests[1]["instances"][1]["transform"]["translation"] == [36, -5, 11.6]
                print("Native mezzanine projection matched KiCad")
            else:
                print("Skipping native assembly demo (missing KiCad reference tree)")

            missing = Path(root) / "missing.json"
            for side in (oracle, native):
                for payload in (b"", ld(1, str(missing))):
                    error = side.ask(BP + "GetAssembly", payload)[3]
                    assert one(error, 1) == 2 and one(error, 5)
                destination = Path(root) / "blocked.kicad_mbasm"
                inline = {"schema": 1, "instances": [{"id": "a", "source": native.path}]}
                denied = call(side, "SaveAssembly", inline, ld(1, str(destination)))
                assert one(denied, 1) == 2 and b"JSON destination" in one(denied, 5), denied
                assert not destination.exists()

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
            # Three times the same board, each with its own parts where their models are found.
            solids = sum(line.count("MANIFOLD_SOLID_BREP(") for line in step)
            assert solids >= 3 and solids % 3 == 0, solids
            block = demo.parent.parent / "backplane-assembly/mechanical-block.step"
            if block.is_file():
                part = {"kind": "part", "id": "block", "source": str(block),
                        "transform": {"translation": [10, 5, 3], "rotation": [0, 0, 90]}}
                parts = {"schema": 1, "instances": [part]}
                for side in (oracle, native):
                    result = call(side, "ExportAssemblyStep", parts, ld(3, str(out)))
                    assert one(result, 1) == 1, result
                    assert out.read_bytes().count(b"MANIFOLD_SOLID_BREP(") == 1
                mixed = {"schema": 1, "instances": [part, {"id": "pcb", "source": native.path}]}
                result = call(native, "ExportAssemblyStep", mixed, ld(3, str(out)))
                assert one(result, 1) == 1, result
                data = out.read_text()
                assert data.count("MANIFOLD_SOLID_BREP(") == 1 + solids // 3
                assert data.count("NEXT_ASSEMBLY_USAGE_OCCURRENCE(") >= 2
                assert "CARTESIAN_POINT('',(10.000000,5.000000,3.000000))" in data
                assert "DIRECTION('',(0.000000,1.000000,0.000000))" in data

            folder = Path(root) / "sub"
            folder.mkdir()
            child = folder / "child.json"
            relative = os.path.relpath(native.path, folder)
            child.write_text(json.dumps({
                "schema": 1,
                "instances": [{"id": "a", "source": relative,
                               "transform": {"translation": [1, 2, 3], "rotation": [90, 0, 0]}},
                              {"id": "b", "source": relative}],
                "mates": [{"id": "m", "first_instance": "a", "second_instance": "b",
                           "first": [0, 5, 0], "second": [0, 0, 0]}],
            }))
            nested = {"schema": 1, "instances": [
                {"id": k, "kind": "assembly", "source": str(child),
                 "transform": {"translation": [x, 20, 0], "rotation": [0, 0, 90]}}
                for k, x in [("left", 10), ("right", 100)]],
                "electrical": {"links": [{"endpoints": [dict(pins[0], instance="left/a"),
                                                        dict(pins[1], instance="right/b")]}]}}
            results = [call(side, sync, nested) for side in (oracle, native)]
            assert all(one(r, 1) == 1 for r in results), results
            assert json.loads(one(results[0], 6)) == json.loads(one(results[1], 6))
            lists = []
            for side in (oracle, native):
                response = call(side, "ListAssemblyComponents", nested, ld(3, "right/b"))
                assert one(response, 1) == 1, response
                lists.append(json.loads(one(response, 6)))
                bad = call(side, "ListAssemblyComponents", nested, ld(3, "unknown"))
                assert one(bad, 1) == 2 and one(bad, 5) == b"assembly instance not found: unknown"
            for a, b in zip(lists[0]["components"], lists[1]["components"], strict=True):
                assert a == b, (a, b)
            assert lists[0] == lists[1]
            flat = {"schema": 1, "instances": [
                {"id": f"i{x}_{z}", "source": native.path,
                 "transform": {"translation": [x, 21, z], "rotation": [roll, 0, 90]}}
                for x in (8, 98) for z, roll in [(3, 90), (8, 0)]]}

            def points(model):
                result = call(native, "ExportAssemblyStep", model, ld(3, str(out)))
                assert one(result, 1) == 1, result
                data = out.read_text()
                assert data.count("MANIFOLD_SOLID_BREP(") == 4 * (solids // 3)
                xyz = re.findall(r"CARTESIAN_POINT\([^,]*,\s*\(([^)]+)\)", data)
                assert xyz
                return [tuple(round(float(v), 6) for v in pt.split(",")) for pt in xyz]

            assert points(nested) == points(flat)
            child.write_text(json.dumps({"schema": 1, "instances": [
                {"id": "loop", "kind": "assembly", "source": "child.json"}]}))
            for side in (oracle, native):
                failure = call(side, sync, nested)
                assert one(failure, 1) == 2 and one(failure, 5) == b"nested assembly cycle at: child.json", failure

            doc = ld(1, b"\x08\x03" + ld(4, native.file))
            reply = native.ask(BP + "plan.VerifyPlan", doc)
            assert reply[0] == "AS_OK" and reply[2] == BP + "plan.VerifyPlanResponse", reply[:3]
            print("Assembly mate, electrical snapshot, STEP and VerifyPlan checks passed")
        finally:
            native.close()
            oracle.close()


if __name__ == "__main__":
    run(*sys.argv[1:])
