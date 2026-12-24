"""The server's own API descriptor: complete for what it serves, the same as
KiCad's where both describe a type, and enough for a client without api.desc.

  api_descriptor_test.py SERVER BOARD.kicad_pcb   the board is copied, never written"""
import json, os, shutil, subprocess, sys, tempfile
from pathlib import Path
from kipc import DESC, Client, fields, ld, one

SCALAR_KINDS = {11, 14}


def types(data):
    """{full name: (kind, map entry, rows)} with a row per field or value."""
    out, files = {}, {}

    def walk(m, prefix, kind, file):
        name = prefix + "." + one(m, 1).decode()
        files[name] = file
        if kind == "enum":
            out[name] = (kind, 0, {(one(v, 2, 0), one(v, 1)) for n, _, v in fields(m) if n == 2})
            return
        groups = [one(v, 1) for n, _, v in fields(m) if n == 8]
        rows = set()
        for n, _, v in fields(m):
            if n == 2:
                held = any(k == 9 for k, _, _ in fields(v))
                rows.add((one(v, 3, 0), one(v, 1), one(v, 4, 0), one(v, 5, 0), one(v, 6), one(v, 17, 0),
                          groups[one(v, 9, 0)] if held else None))
            elif n in (3, 4):
                walk(v, name, "message" if n == 3 else "enum", file)
        out[name] = (kind, one(one(m, 7), 7, 0), rows)

    imports = {}
    for n, _, f in fields(data):
        file, pkg = one(f, 1).decode(), one(f, 2).decode()
        imports[file] = {v.decode() for k, _, v in fields(f) if k == 3}
        assert imports[file] <= imports.keys(), f"{file} comes before what it imports"
        for k, _, m in fields(f):
            if k in (4, 5):
                walk(m, pkg, "message" if k == 4 else "enum", file)
    return out, files, imports


def main(server, board):
    env = {k: v for k, v in os.environ.items() if k not in ("KICAD_API_DESCRIPTOR", "KICAD_RUNTIME")}
    data = subprocess.check_output([server, "--api-descriptor"], env=env)
    mine, files, imports = types(data)
    theirs, _, _ = types(Path(DESC).read_bytes())
    wrong = [n for n in mine if mine[n] != theirs.get(n)]
    assert not wrong, (len(wrong), wrong[0], mine[wrong[0]], theirs.get(wrong[0]))
    for name, (kind, _, rows) in mine.items():
        for row in rows if kind == "message" else ():
            if row[3] in SCALAR_KINDS:
                to = row[4].decode()[1:]
                assert to in mine, (name, row)
                assert files[to] == files[name] or files[to] in imports[files[name]], (name, to, "not imported")

    with tempfile.TemporaryDirectory(dir=os.environ.get("BP_TMP") or None) as td:
        out = Path(td) / "own.desc"
        assert subprocess.run([server, "--api-descriptor", str(out)], env=env).returncode == 0 and out.read_bytes() == data
        # protoc is strict about references, imports and field numbers.
        r = subprocess.run(["protoc", "--descriptor_set_in=" + str(out), "--encode=kiapi.common.commands.OpenDocument",
                            "common/commands/editor_commands.proto"] , input=b'type: DOCTYPE_PCB path: "x"', capture_output=True)
        assert r.returncode == 0, r.stderr
        r = subprocess.run(["protoc", "--descriptor_set_in=" + str(out), "-o", os.devnull] + sorted(imports), capture_output=True)
        assert r.returncode == 0, r.stderr

        # Alone in a folder, with nothing of KiCad's near it.
        alone = Path(td) / "bin"
        alone.mkdir()
        exe = alone / "kicad-blood-ipc"
        shutil.copy2(server, exe)
        manifest = json.loads(subprocess.check_output([exe, "--describe"], env=env))
        assert {"api-descriptor", "api-introspection"} <= set(manifest["capabilities"]) and "apiDescriptor" not in manifest
        for at in (alone / "share/backplane/api.desc", Path(td) / "share/backplane/api.desc"):
            at.parent.mkdir(parents=True)
            at.write_bytes(data)
            assert json.loads(subprocess.check_output([exe, "--describe"], env=env))["apiDescriptor"] == str(at)
            at.unlink()

        for ext in (".kicad_pcb", ".kicad_sch", ".kicad_pro"):
            shutil.copy(Path(board).with_suffix(ext), td)
        proc = subprocess.Popen([exe, "--socket", td + "/s", "--parent-pid", str(os.getpid())], env=env, stdout=subprocess.DEVNULL)
        try:
            c = Client(td + "/s")
            for kind, ext in ((3, ".kicad_pcb"), (1, ".kicad_sch")):
                path = Path(td) / (Path(board).stem + ext)
                assert c.send("kiapi.common.commands.OpenDocument", bytes([8, kind]) + ld(2, str(path)))[0] == "AS_OK"
            caps = c.send("kiapi.backplane.GetCapabilities")[3]
            named = [v.decode() for n, _, v in fields(caps) if n == 6]
            missing = [n for n in named if not n.startswith("kiapi.backplane.v2.") and n not in mine]
            assert not missing, ("served but not described", missing)
            for n in named:
                if n + "Response" in theirs:
                    assert n + "Response" in mine, n + "Response"
            st, why, _, b = c.send("kiapi.backplane.DescribeTypes", ld(1, "GetItems") + b"\x10\x01\x18\x01")
            assert st == "AS_OK" and one(b, 3), (st, why)
            some = types(one(b, 3))[0]
            assert all(mine[n] == some[n] for n in some) and "kiapi.common.commands.GetItems" in some
        finally:
            proc.terminate()
            proc.wait(timeout=10)
    print(f"ok: {len(mine)} types in {len(data)} bytes, as KiCad has them, and every one of {len(named)} commands described")


if __name__ == "__main__":
    main(*sys.argv[1:])
