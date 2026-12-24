"""Compares eeschema.symbol_format with KiCad on whole symbol libraries.

    library_oracle.py --kicad INSTALL PROBE LIBRARY...

PROBE is `blood build library_probe.symbols.main`. A LIBRARY is a .kicad_sym file or
a .kicad_symdir folder. Two results are checked, symbol by symbol:
  same  the library read and written again, against `kicad-cli sym upgrade`
  flat  every symbol freed of its parents, against ImportLibraryItems into an empty
        library over KiCad's API server
Both sides pass through `kicad-cli sym upgrade` first, so they are in KiCad's words.
Needs protoc, pynng and protobuf.
"""

import argparse
import collections
import concurrent.futures
import importlib
import os
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HEAD = '(kicad_symbol_lib (version %s) (generator "oracle") (generator_version "10.99")\n'


def bindings(kicad, into):
    from google.protobuf import descriptor_pb2

    desc = kicad / "share/backplane/api.desc"
    names = [f.name for f in descriptor_pb2.FileDescriptorSet.FromString(desc.read_bytes()).file
             if not f.name.startswith("google/")]
    subprocess.run(["protoc", f"--descriptor_set_in={desc}", f"--python_out={into}", *names], check=True)
    sys.path.insert(0, str(into))


def module(name):
    return importlib.import_module(name + "_pb2")


class Server:
    def __init__(self, cli, root):
        import pynng

        self.envelope, self.token = module("common.envelope"), ""
        env = {k: v for k, v in os.environ.items() if k not in ("DISPLAY", "WAYLAND_DISPLAY")}
        for var, name in (("HOME", "home"), ("XDG_DATA_HOME", "data"), ("XDG_CACHE_HOME", "cache"),
                          ("XDG_CONFIG_HOME", "config"), ("KICAD_CONFIG_HOME", "config/kicad")):
            (root / name).mkdir(parents=True, exist_ok=True)
            env[var] = str(root / name)
        self.log = open(root / "log", "w")
        socket = root / "s"
        self.process = subprocess.Popen([cli, "api-server", "--socket", str(socket)], env=env,
                                        stdout=self.log, stderr=subprocess.STDOUT)
        start = time.time()
        while not socket.is_socket():
            if self.process.poll() is not None or time.time() - start > 30:
                raise RuntimeError((root / "log").read_text())
            time.sleep(0.05)
        self.socket = pynng.Req0(dial=f"ipc://{socket}", block_on_dial=True, send_timeout=300000, recv_timeout=300000)

    def ask(self, command, kind):
        request = self.envelope.ApiRequest()
        request.header.client_name, request.header.kicad_token = "oracle", self.token
        request.message.Pack(command)
        self.socket.send(request.SerializeToString())
        answer = self.envelope.ApiResponse.FromString(self.socket.recv())
        self.token = answer.header.kicad_token
        if answer.status.status != self.envelope.AS_OK:
            raise RuntimeError(answer.status.error_message)
        reply = kind()
        answer.message.Unpack(reply)
        return reply

    def close(self):
        self.socket.close()
        self.process.terminate()
        self.process.wait()
        self.log.close()


def upgrade(cli, source, out):
    done = subprocess.run([cli, "sym", "upgrade", "--force", "-o", str(out), str(source)], capture_output=True, text=True)
    if not out.exists():
        raise RuntimeError(done.stdout + done.stderr)
    text = out.read_text()
    if '"Field42"' in text and not out.stem.endswith("_2"):
        # KiCad invents two empty fields on the first save of some old symbols; the next save drops them.
        return upgrade(cli, out, Path(f"{out}_2.kicad_sym"))
    return text


def symbols(text):
    """Name to text, from KiCad's own layout, plus the names in order."""
    found = re.findall(r'^\t(\(symbol "((?:\\.|[^"\\])*)"\n.*?^\t\))', text, re.M | re.S)
    return {name: body for body, name in found}, [name for _, name in found]


def one_file(path, out):
    if path.is_file():
        return path
    version, bodies = 0, []
    for f in sorted(path.glob("*.kicad_sym")):
        text = f.read_text()
        version = max(version, int(re.search(r"\(version (\d+)", text)[1]))
        bodies.append(text[text.index("(symbol "):text.rindex(")")])
    out.write_text(HEAD % version + "\n".join(bodies) + "\n)\n")
    return out


def compare(kicad, ours, show, label):
    (theirs, order), (mine, my_order) = symbols(kicad), symbols(ours)
    bad = 0
    for name in {**theirs, **mine}:
        a, b = theirs.get(name, ""), mine.get(name, "")
        if a == b:
            continue
        bad += 1
        if show[0] > 0:
            show[0] -= 1
            x, y = a.splitlines(), b.splitlines()
            at = next((i for i, (p, q) in enumerate(zip(x, y)) if p != q), min(len(x), len(y)))
            print(f"  {label} {name} line {at}:\n    KiCad {x[max(0, at - 2):at + 4]}\n    ours  {y[max(0, at - 2):at + 4]}")
    return len(theirs), bad, order == my_order


def check(kicad, probe, chunk, shows):
    cli = str(kicad / "bin/kicad-cli")
    lib, types, base = module("backplane.library"), module("common.types.library_types"), module("common.types.base_types")
    tables, project = module("common.commands.library_commands"), module("common.commands.project_commands")
    show, rows = [shows], []
    with tempfile.TemporaryDirectory(prefix="symbols-") as t:
        root = Path(t)
        (root / "p.kicad_pro").write_text("{}")
        (root / "p.kicad_sch").write_text('(kicad_sch (version 20250114) (generator "eeschema") (generator_version "9.0") '
                                          '(uuid "11111111-2222-3333-4444-555555555555") (paper "A4") (lib_symbols) '
                                          '(sheet_instances (path "/" (page "1"))))\n')
        server = Server(cli, root)
        try:
            server.ask(project.OpenDocument(type=base.DOCTYPE_SCHEMATIC, path=str(root / "p.kicad_sch")),
                       project.OpenDocumentResponse)
            for i, path in enumerate(chunk):
                work = root / str(i)
                work.mkdir()
                try:
                    source = one_file(path, work / "source.kicad_sym")
                    want = upgrade(cli, source, work / "want.kicad_sym")
                except Exception as e:
                    rows.append((path, f"KiCad cannot read it: {str(e).strip()[-90:]}"))
                    continue
                ran = subprocess.run([probe, str(source), str(work)])
                if ran.returncode:
                    rows.append((path, f"probe failed ({ran.returncode})"))
                    continue
                same = compare(want, upgrade(cli, work / "same.kicad_sym", work / "s.kicad_sym"), show, f"{path.name} same")
                server.ask(tables.AddLibraryTableEntry(
                    entry=types.LibraryTableEntry(nickname=f"L{i}", uri=f"{i}/to.kicad_sym", type=types.LT_SYMBOL),
                    scope=types.LTS_PROJECT), types.LibraryCommandStatus)
                server.ask(lib.ImportLibraryItems(type=types.LT_SYMBOL, source_path=str(source), library=f"L{i}"),
                           lib.LibraryItemsResult)
                flat = compare(upgrade(cli, work / "to.kicad_sym", work / "k.kicad_sym"),
                               upgrade(cli, work / "flat.kicad_sym", work / "f.kicad_sym"), show, f"{path.name} flat")
                rows.append((path, same, flat))
        finally:
            server.close()
    return rows


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--kicad", type=Path, required=True)
    ap.add_argument("--show", type=int, default=5)
    ap.add_argument("--jobs", type=int, default=6)
    ap.add_argument("probe")
    ap.add_argument("library", nargs="+", type=Path)
    args = ap.parse_args()
    total = collections.Counter()
    with tempfile.TemporaryDirectory(prefix="bindings-") as t:
        bindings(args.kicad, Path(t))
        chunks = [args.library[i::args.jobs] for i in range(args.jobs)]
        with concurrent.futures.ProcessPoolExecutor(args.jobs) as pool:
            runs = [pool.submit(check, args.kicad, os.path.abspath(args.probe), c, args.show) for c in chunks if c]
            for run in runs:
                for row in run.result():
                    if len(row) == 2:
                        total["unread"] += 1
                        print(row[0], row[1])
                        continue
                    path, same, flat = row
                    total["libraries"] += 1
                    for kind, (count, bad, order) in (("same", same), ("flat", flat)):
                        total[f"{kind} symbols"] += count
                        total[f"{kind} different"] += bad
                        total[f"{kind} out of order"] += not order
                    if same[1] or flat[1] or not same[2] or not flat[2]:
                        print(path, "same", same, "flat", flat)
    print(dict(total))
    return bool(total["same different"] + total["flat different"] + total["same out of order"] + total["flat out of order"])


if __name__ == "__main__":
    sys.exit(main())
