"""Compares pcbnew.footprint_library with KiCad's SaveFootprintToLibrary.

    footprint_library_oracle.py --cli KICAD_CLI --scripts FORK/scripts PROBE BOARD...

PROBE is `blood build library_probe.footprints.main`. KiCad saves every footprint
of each board through its API server. The probe's files are read and written again
by `kicad-cli fp upgrade`, so both sides are in KiCad's words, then compared child
by child. Order and new UUIDs are ignored. Needs protoc, pynng and protobuf.
"""

import argparse
import collections
import concurrent.futures
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

FOOTPRINT = re.compile(
    r'^\t\(footprint "[^\n]*\n(?:\t\t\([^\n]*\n|\t\t\t[^\n]*\n|\t\t\)\n)*?\t\t\(uuid "([^"]+)"\)', re.M)


def parse(text):
    stack, out = [[]], None
    for token in re.findall(r'"(?:\\.|[^"\\])*"|[()]|[^\s()"]+', text):
        if token == "(":
            stack.append([])
        elif token == ")":
            done = stack.pop()
            stack[-1].append(done)
        else:
            stack[-1].append(token)
    return stack[0][0]


def show(node):
    return node if isinstance(node, str) else "(" + " ".join(map(show, node)) + ")"


def children(path):
    tree = parse(path.read_text())
    if tree[0] == "kicad_footprint_lib":
        tree = next(x for x in tree if isinstance(x, list) and x[0] == "footprint")
    out = collections.Counter()
    for child in tree[2:]:
        if isinstance(child, list) and child[0] in ("version", "generator", "generator_version"):
            continue
        if isinstance(child, list) and child[0] == "property":
            # KiCad's API adds an empty "Field0" of its own to each saved footprint.
            if child[1] == '"Field0"':
                continue
        if isinstance(child, list):
            child = [x for x in child if not (isinstance(x, list) and x[0] == "render_cache")]
        out[show(child)] += 1
    return out


def save_all(cli, scripts, board, folder):
    sys.path.insert(0, str(scripts))
    from backplane_ipc_test_support import IpcSession
    ids = FOOTPRINT.findall(board.read_text())
    with IpcSession(cli) as api:
        project = api.module("common.commands.project_commands")
        types = api.module("common.types.base_types")
        library = api.module("backplane.footprint_library")
        copy = api.root / board.name
        shutil.copy(board, copy)
        document = api.request(project.OpenDocument(type=types.DOCTYPE_PCB, path=str(copy)),
                               project.OpenDocumentResponse).document
        for uuid in ids:
            api.request(library.SaveFootprintToLibrary(
                board=document, footprint_id=types.KIID(value=uuid), library=str(folder), name=uuid,
                overwrite=True, create_library_if_missing=True), library.SaveFootprintToLibraryResponse)
    return ids


def check(opt, board):
    """Compares one board. Returns its number of differences and the text to print."""
    lines, bad = [], 0
    with tempfile.TemporaryDirectory(prefix="footprint-library-") as work:
        work = Path(work)
        reference = (opt.reference or work) / board.stem / "o.pretty"
        ids = FOOTPRINT.findall(board.read_text())
        if not reference.is_dir():
            save_all(opt.cli, opt.scripts, board, reference)
        ours, again = work / "ours.pretty", work / "again.pretty"
        subprocess.run([opt.probe.resolve(), board, ours], check=True)
        run = subprocess.run([opt.cli, "fp", "upgrade", "--force", "-o", again, ours],
                             capture_output=True, text=True)
        if run.returncode:
            return 1, f"{board.name}: kicad-cli refuses our library: {(run.stdout + run.stderr)[-2000:]}"
        for uuid in ids:
            name = uuid + ".kicad_mod"
            theirs, mine = children(reference / name), children(again / name)
            if theirs == mine:
                continue
            bad += 1
            if bad <= opt.show:
                lines.append(f"   {uuid}")
                for sign, rows in (("kicad", theirs - mine), ("ours ", mine - theirs)):
                    lines += [f"     {sign} {row[:400]}" for row in list(rows)[:3]]
        lines.append(f"{board.name}: {len(ids) - bad} of {len(ids)} footprints identical")
    return bad, "\n".join(lines)


def main():
    args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    args.add_argument("--cli", required=True, type=Path)
    args.add_argument("--scripts", required=True, type=Path)
    args.add_argument("--reference", type=Path, help="keep KiCad's files here and reuse them")
    args.add_argument("--show", type=int, default=6)
    args.add_argument("probe", type=Path)
    args.add_argument("boards", nargs="+", type=Path)
    opt = args.parse_args()
    # One process per board: each has a KiCad server and bindings of its own.
    bad = 0
    with concurrent.futures.ProcessPoolExecutor(max_workers=min(4, len(opt.boards))) as pool:
        for count, text in pool.map(check, [opt] * len(opt.boards), opt.boards):
            print(text, flush=True)
            bad += count
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
