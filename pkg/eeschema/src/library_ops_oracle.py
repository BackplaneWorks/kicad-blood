"""Replays random library commands on KiCad's API server and on eeschema.library.

    library_ops_oracle.py --kicad INSTALL [--runs N] [--seed N] PROBE

PROBE is `blood build library_probe.ops.main`. Each run makes two equal projects,
sends the same Add/Import/Delete commands to both sides and compares every reply,
then every library file, KiCad's re-save of both sides.
"""

import argparse
import json
import random
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import library_oracle as base


def prop(key, text):
    return f'(property "{key}" "{text}" (at 0 0 0) (effects (font (size 1.27 1.27))))'


def symbol(name, parent, value):
    own = f'(extends "{parent}")' if parent else "(exclude_from_sim no) (in_bom yes) (on_board yes)"
    unit = "" if parent else (f'(symbol "{name}_1_1" (pin input line (at 0 0 0) (length 2.54) '
                              '(name "A" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27))))))')
    return (f'(symbol "{name}" {own} {prop("Reference", "U")} {prop("Value", value)} {prop("Footprint", "")} '
            f'{prop("Datasheet", "")} {prop("Description", value)} {prop("MPN", value)} {unit})')


def symbols(rng):
    names, out = [], []
    for name in rng.sample(["A", "B", "C/1", "D 2", "E.x", "F+", "G"], rng.randint(1, 5)):
        parent = rng.choice(names) if names and rng.random() < 0.4 else ""
        names.append(name)
        out.append(symbol(name, parent, f"v{rng.randint(0, 99)}"))
    return '(kicad_symbol_lib (version 20241209) (generator "x") (generator_version "9.0") ' + "\n".join(out) + ")", names


def footprint(name, rng):
    text = lambda key, value, layer: (f'(property "{key}" "{value}" (at 0 0 0) (layer "{layer}") '
                                      '(effects (font (size 1 1))))')
    return (f'(footprint "{name}" (version 20241229) (generator "x") (layer "F.Cu") {text("Reference", "REF**", "F.SilkS")} '
            f'{text("Value", f"v{rng.randint(0, 99)}", "F.Fab")} (attr smd) '
            '(pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu")))')


def plan(rng):
    """Commands of one run: (op, request)."""
    kind = rng.choice(["symbol", "symbol", "footprint"])
    ending = "kicad_sym" if kind == "symbol" else "pretty"
    out = [("AddLibraryTableEntry", dict(kind=kind, scope="project", nickname=n, uri=f"{n}.{ending}", description="d\"q"))
           for n in ("One", "Two")]
    out.append(("AddLibraryTableEntry", dict(kind=kind, scope="project", nickname="One", uri="x")))
    pool = ["A", "B", "C/1", "D 2", "E.x", "F+", "G", "Nope", "H:1"]
    for _ in range(rng.randint(3, 9)):
        to = rng.choice(["One", "Two", "Two", "One", "Zed"] if rng.random() < 0.2 else ["One", "Two"])
        if rng.random() < 0.3:
            names = rng.sample(pool, rng.randint(1, 2))
            out.append(("DeleteLibraryItems", dict(kind=kind, library=to, names=names)))
            continue
        ask = dict(kind=kind, library=to, overwrite=rng.random() < 0.5, dry_run=rng.random() < 0.2)
        if rng.random() < 0.3:
            ask["source_library"] = "Two" if to == "One" else "One"
        elif kind == "symbol":
            ask["source_text"], _ = symbols(rng)
        else:
            ask["source_text"] = footprint(rng.choice(pool[:7]), rng)
        if rng.random() < 0.4:
            ask["names"] = rng.sample(pool, rng.randint(1, 3))
        if rng.random() < 0.3:
            ask["rename"] = {rng.choice(pool[:7]): rng.choice(["R", 'q"<x>', "a\\b", "A", "y/z", "n:m"])}
        out.append(("ImportLibraryItems", ask))
    return kind, out


def theirs(server, op, ask):
    lib, types = base.module("backplane.library"), base.module("common.types.library_types")
    kind = {"symbol": types.LT_SYMBOL, "footprint": types.LT_FOOTPRINT}[ask["kind"]]
    try:
        if op == "AddLibraryTableEntry":
            request = base.module("common.commands.library_commands").AddLibraryTableEntry(
                entry=types.LibraryTableEntry(nickname=ask["nickname"], uri=ask["uri"], type=kind,
                                              description=ask.get("description", "")), scope=types.LTS_PROJECT)
            reply = server.ask(request, types.LibraryCommandStatus)
            return types.LibraryCommandStatus.Code.Name(reply.code), reply.error_message
        request = getattr(lib, op)(type=kind, **{k: v for k, v in ask.items() if k != "kind"})
        reply = server.ask(request, lib.LibraryItemsResult)
    except RuntimeError as e:
        return "refused", str(e)
    return [(i.id.library_nickname, i.id.entry_name, lib.LibraryItemStatus.Name(i.status), i.source_name, i.replaced, i.message)
            for i in reply.items]


def ours(probe, project, commands):
    lines = "".join(f"{op}\t{json.dumps({**ask, 'project': str(project), 'env': {}})}\n" for op, ask in commands)
    done = subprocess.run([probe], input=lines, capture_output=True, text=True)
    if done.returncode:
        raise RuntimeError(f"probe failed ({done.returncode}) {done.stderr[-300:]}")
    out = []
    for (op, _), line in zip(commands, done.stdout.splitlines()):
        reply = json.loads(line)
        if reply["error"]:
            out.append(("refused", reply["error"]))
        elif op == "AddLibraryTableEntry":
            out.append((reply["code"], reply["message"]))
        else:
            out.append([(i["library"], i["name"], i["status"], i["source_name"], i["replaced"], i["message"]) for i in reply["items"]])
    return out


def content(cli, project, kind, work):
    out = {"table": (project / ("sym-lib-table" if kind == "symbol" else "fp-lib-table")).read_text()}
    for name in ("One", "Two"):
        if kind == "symbol":
            source = project / f"{name}.kicad_sym"
            text = base.upgrade(cli, source, work / f"{name}.kicad_sym")
            out[name] = base.symbols(text)[0]
            continue
        folder = project / f"{name}.pretty"
        subprocess.run([cli, "fp", "upgrade", "--force", "-o", str(work / f"{name}.pretty"), str(folder)], capture_output=True)
        out[name] = {f.name: "\n".join(x for x in f.read_text().splitlines() if "(uuid" not in x)
                     for f in sorted((work / f"{name}.pretty").glob("*"))}
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--kicad", type=Path, required=True)
    ap.add_argument("--runs", type=int, default=20)
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--show", type=int, default=5)
    ap.add_argument("probe")
    args = ap.parse_args()
    cli, rng, bad, replies, items = str(args.kicad / "bin/kicad-cli"), random.Random(args.seed), 0, 0, 0
    with tempfile.TemporaryDirectory(prefix="libops-") as t:
        root = Path(t)
        (root / "b").mkdir()
        base.bindings(args.kicad, root / "b")
        project, types = base.module("common.commands.project_commands"), base.module("common.types.base_types")
        for run in range(args.runs):
            kind, commands = plan(rng)
            work = root / str(run)
            for side in ("kicad", "ours", "ku", "ou"):
                (work / side).mkdir(parents=True)
            (work / "kicad/p.kicad_pro").write_text("{}")
            (work / "kicad/p.kicad_sch").write_text('(kicad_sch (version 20250114) (generator "eeschema") (generator_version "9.0") '
                                                    '(uuid "11111111-2222-3333-4444-555555555555") (paper "A4") (lib_symbols) '
                                                    '(sheet_instances (path "/" (page "1"))))\n')
            server = base.Server(cli, work)
            try:
                server.ask(project.OpenDocument(type=types.DOCTYPE_SCHEMATIC, path=str(work / "kicad/p.kicad_sch")),
                           project.OpenDocumentResponse)
                want = [theirs(server, op, ask) for op, ask in commands]
            finally:
                server.close()
            got = ours(args.probe, work / "ours", commands)
            for (op, ask), a, b in zip(commands, want, got):
                replies += 1
                items += len(a) if isinstance(a, list) else 0
                if a != b:
                    bad += 1
                    if args.show > 0:
                        args.show -= 1
                        print(f"run {run} {op} {str({k: v for k, v in ask.items() if k != 'source_text'})}\n  KiCad {a}\n  ours  {b}")
            a, b = content(cli, work / "kicad", kind, work / "ku"), content(cli, work / "ours", kind, work / "ou")
            for name in a:
                if a[name] != b[name]:
                    bad += 1
                    if args.show > 0:
                        args.show -= 1
                        print(f"run {run} {kind} library {name} differs:\n  KiCad {str(a[name])[:900]}\n  ours  {str(b[name])[:900]}")
    print(dict(runs=args.runs, replies=replies, items=items, different=bad))
    return bool(bad)


if __name__ == "__main__":
    sys.exit(main())
