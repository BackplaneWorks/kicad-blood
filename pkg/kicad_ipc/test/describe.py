"""Compare live command discovery, type declarations and descriptor closure."""
import os
import sys
import tempfile

from oracle_diff import C, DESC, RUNTIME, Side, fields, ld, one

BP = "kiapi.backplane."


def run(server, board):
    os.environ["KICAD_API_DESCRIPTOR"] = DESC
    with tempfile.TemporaryDirectory() as root:
        ref = Side("oracle", [RUNTIME + "/bin/kicad-cli", "api-server"], root, board)
        local = Side("native", [server], root, board)
        try:
            for side in (ref, local):
                assert side.ask(C + "OpenDocument", b"\x08\x03" + ld(2, side.path))[0] == "AS_OK"

            def both(command, payload):
                answers = [side.ask(BP + command, payload) for side in (ref, local)]
                assert answers[0][:3] == answers[1][:3], answers
                return (answers[0][3], answers[1][3])

            for name in ("GetBoardOrigin", "GetBoardLayerName", "GetChanges", "Ping", "GetItemsById"):
                a, b = both("DescribeApi", ld(1, name.lower()))
                assert one(a, 1) == one(b, 1) and one(b, 3) == 1, (name, a, b)
            for name in ("GetBoardOrigin", "GetItems", "BoardOriginType", "Ping", "Vector2", "DocumentSpecifier"):
                a, b = both("DescribeTypes", ld(1, name))
                assert a == b, (name, a, b)
            for query in ("GetBoardOrigin", "", "GetBoardLayerName"):
                a, b = both("SearchApi", ld(1, query))
                assert a == b, (query, a, b)
            a, b = both("DescribeTypes", ld(1, "GetBoardOrigin") + b"\x10\x01\x18\x01")
            names = lambda result: [one(v, 1) for n, _, v in fields(result) if n == 1]
            assert names(a) == names(b), (names(a), names(b))
            assert set(names(one(a, 3))) == set(names(one(b, 3)))
            print("API discovery passed")
        finally:
            local.close()
            ref.close()


if __name__ == "__main__":
    run(*sys.argv[1:])
