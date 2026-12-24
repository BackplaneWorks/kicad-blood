"""Compare the same selected UUIDs against the live fork and router_probe.selection.main."""
import json
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True
pkg = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(pkg / "kicad_ipc/test"))
from oracle_diff import Side, C, RUNTIME, ld, fields, one

pair = runpy.run_path(str(pkg / "kicad_ffi/router_abi_test.py"))["pair"]


def oracle(board, ids):
    with tempfile.TemporaryDirectory() as d:
        server = Side("oracle", [RUNTIME + "/bin/kicad-cli", "api-server"], d, str(board))
        try:
            status, msg, _, _ = server.ask(C + "OpenDocument", b"\x08\x03" + ld(2, server.path))
            if status != "AS_OK":
                raise RuntimeError(msg)
            body = ld(1, b"\x08\x03" + ld(4, server.file)) + b"".join(ld(2, ld(1, uid)) for uid in ids)
            status, msg, _, data = server.ask("kiapi.backplane.OptimizeTracks", body)
            if status != "AS_OK":
                raise RuntimeError(msg)
            added = {one(v,1) for k,_,v in fields(data) if k == 4}
            doc = b"\x08\x03" + ld(4,server.file)
            status, msg, _, reply = server.ask(C+"GetItems", ld(1,ld(1,doc))+ld(2,b"\x0b"))
            if status != "AS_OK":
                raise RuntimeError(msg)
            geometry = []
            for k, _, v in fields(reply):
                if k != 3:
                    continue
                m = one(v,2)
                if one(one(m,1),1) in added:
                    geometry.append(sorted(tuple(one(one(m,p),a,0) for a in (1,2)) for p in (2,3)))
            return [one(data, k, 0) for k in (1, 2, 6, 7, 8)] + [
                sum(k == 4 for k, _, _ in fields(data)),
                sorted(one(v, 1).decode() for k, _, v in fields(data) if k == 5), sorted(geometry)]
        finally:
            # This private server has unsaved changes and no editor to
            # answer a save prompt. Discard the isolated project.
            server.p.terminate()
            server.p.wait(10)


def compare(binary, board):
    ids = pair(board.read_text())[:2]
    ref = oracle(board, ids)
    actual = json.loads(subprocess.check_output([binary, board.with_suffix(""), *ids]))
    got = [actual[key] for key in ("considered", "optimized", "skipped_diff_pair", "skipped_arcs", "skipped_locked")]
    got.extend([len(actual["changed"]), sorted(actual["removed"])])
    got.append(sorted(sorted((s[k]["x"],s[k]["y"]) for k in ("a","b")) for s in actual["changed"]))
    if ref[-1] != got[-1]:
        print("expected",ref[-1],"actual",got[-1])
    print(board.name, "KiCad", ref[:-2], "Blood", got[:-2],
          "missing", set(ref[-2])-set(got[-2]), "extra", set(got[-2])-set(ref[-2]), flush=True)
    return ref == got


if __name__ == "__main__":
    if len(sys.argv) < 3:
        raise SystemExit(__doc__)
    sys.exit(int(not all([compare(sys.argv[1], Path(p)) for p in sys.argv[2:]])))
