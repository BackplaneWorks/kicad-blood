"""Concurrent whole-list and named edits on independent copies of a board."""
from pathlib import Path
import sys
import tempfile

from oracle_diff import B, C, CO, RUNTIME, Side, encode, fields, ld, one

GET = B + "GetCustomDesignRules"
SET = B + "SetCustomDesignRules"
EDIT = CO + "EditCustomRules"


def run(server, board):
    with tempfile.TemporaryDirectory() as root:
        ref = Side("oracle", [RUNTIME + "/bin/kicad-cli", "api-server"], root, board)
        local = Side("native", [server], root, board)
        try:
            for side in (ref, local):
                assert side.ask(C + "OpenDocument", b"\x08\x03" + ld(2, side.path))[0] == "AS_OK"
            doc = ld(1, b"\x08\x03" + ld(4, local.file))

            def check(op, data="", other=False):
                payload = doc + (encode(op, data) if isinstance(data, str) else data)
                a, b = [s.ask(op, payload, other) for s in (ref, local)]
                assert a[0] == "AS_OK" and a == b, (op, data, a, b)
                return a[3]

            cancel = "kiapi.backplane.embed.CancelProgress"
            for body in (b"", b"\x08\x09"):
                expected = ref.ask(cancel, body)
                assert expected[0] == "AS_BAD_REQUEST" and local.ask(cancel, body) == expected
            # A headless board has no selected items. SketchRoute needs some,
            # whereas OptimizeTracks can return an empty successful response.
            for name in ("SketchRoute", "OptimizeTracks"):
                for body in (b"", doc, doc + ld(2, ld(1, "00000000-0000-4000-8000-999999999999"))):
                    op = "kiapi.backplane." + name
                    assert ref.ask(op, body) == local.ask(op, body), (op, body)
            for name in ("GetBoardStructure", "plan.GetPlan", "rigid_flex.GetRigidFlexState", "openems.GetOpenEmsSettings",
                         "ListAssemblyComponents"):
                answer = local.ask("kiapi.backplane." + name, doc)
                assert answer[0] == "AS_OK" and answer[2].endswith("Response"), (name, answer[:3])
            # A PCB path is not a multi-board document. Match the headless refusal.
            mb = "kiapi.backplane.assembly."
            invalid = doc + ld(2, local.path)
            expected = ref.ask(mb + "GetMultiBoard", invalid)
            assert expected[0] == "AS_BAD_REQUEST" and local.ask(mb + "GetMultiBoard", invalid) == expected
            source = ld(2, str(Path(root) / "test.kicad_mbsch")) + ld(3, "(kicad_mbsch (version 20261208))")
            check(mb + "EditMultiBoard", source)
            check(mb + "ValidateMultiBoard", source)
            status, msg, kind, result = local.ask("kiapi.backplane.plan.RoutePlan", doc)
            assert status == "AS_OK" and kind == "kiapi.backplane.plan.RoutePlanResponse", msg
            assert one(result, 1) == 1 and not one(result, 7)  # Empty plan is complete.
            # Exercise solver validation independently of available OpenCL devices.
            for name, body in (("SetOpenEmsSettings", doc), ("RunOpenEmsSim", doc + ld(2, ld(1, "invalid")))):
                op = "kiapi.backplane.openems." + name
                expected = ref.ask(op, body)
                assert expected[0] == "AS_BAD_REQUEST" and local.ask(op, body) == expected
            for name in ("SaveFootprintToLibrary", "ReplicateLayout"):
                assert local.ask("kiapi.backplane." + name, doc)[0] != "AS_UNHANDLED"
            check(GET)
            check(EDIT, '''upsert {name:"Width" condition:"A.NetName == 'GND'"
                  constraints {type:CRCT_TRACK_WIDTH numeric {min:200000 opt:300000 max:400000}}
                  severity:RS_WARNING single_layer:BL_F_Cu comments:"example"}''')
            snapshot = check(GET, other=True)
            check(EDIT, 'upsert {name:"Gap" constraints {type:CRCT_CLEARANCE numeric {min:0}}} insert:RIP_FIRST')
            # The second client replaces all rules it knows. Gap must survive.
            old = b"".join(ld(2, v) for n, _, v in fields(snapshot) if n == 2)
            check(SET, old + encode(SET, 'rules {name:"Zone" constraints {type:CRCT_ZONE_CONNECTION zone_connection:ZCS_FULL}}'), True)
            check(EDIT, '''upsert {name:"Ban" constraints {type:CRCT_DISALLOW
                  disallow {types:CRDT_TRACKS types:CRDT_THROUGH_VIAS}}} insert:RIP_BEFORE insert_before:"Zone"''')
            check(EDIT, 'remove:"Width"')
            file = Path(local.path).with_suffix(".kicad_dru")
            saved = file.read_bytes()
            assert b'"Gap"' in saved and b'"Width"' not in saved
            check(EDIT, 'insert:RIP_BEFORE insert_before:"absent" upsert{name:"new"}')
            check(EDIT, 'insert:RIP_BEFORE insert_before:"Ban" remove:"Ban"')
            check(EDIT, 'upsert{}')
            assert saved == file.read_bytes()
            check(GET)
            print("Custom rule comparisons passed")
        finally:
            local.close()
            ref.close()


if __name__ == "__main__":
    run(*sys.argv[1:])
