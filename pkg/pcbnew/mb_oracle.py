"""`pcbnew.mb` against KiCad's own api-server and `kicad-cli multiboard`: random damage to
the boards and the schematic of a multi-board project, random edits, checks and changes.
Every answer, every refusal's words and every file written is compared.

  mb_oracle.py PROBE PROJECT_DIR [--seed N] [--rounds N] [--jobs N] [--sabotage]   the project is copied, never written

PROJECT_DIR holds system.kicad_mbsch, system.kicad_mbasm and their boards, as KiCad's demo
multiboard-mezzanine does. PROBE is `blood build drc_probe.check.main`. Contact between exact
solids (a clearance of 0) is not compared: the engine refuses it."""
import json, math, os, random, re, shutil, struct, subprocess, sys, tempfile, time, uuid
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "kicad_ipc" / "test"))
from kipc import RUNTIME, Client, fields, ld, one, varint
from zone_test import ORACLE

ASM = "kiapi.backplane.assembly."
NETS = ["GND", "+3V3", "+5V", "VCC_IO", "UART_TX", "UART_RX", "TX", "RX", "SPI_SCK", "/sub/I2C_SDA", "Net-(J1-Pin_3)",
        "unconnected-(J2-Pad1)", "NC", "", "PWR_GND", "a \\\"b\\\"", "CAN_H", "CAN_L", "agnd", "//GND", "_TX", "_RX"]
SHAPES = ["erc_json", "import_diff_json", "push_diff_json", "netlist_json", "bom_json", "manifest_json"]


def swap_word(rng, text, pattern, new, times=1):
    """Replaces group 1 of some matches by what `new` gives."""
    for _ in range(times):
        found = list(re.finditer(pattern, text))
        if not found:
            return text
        m = rng.choice(found)
        text = text[:m.start(1)] + new(m[1]) + text[m.end(1):]
    return text


def drop(rng, text, pattern):
    found = list(re.finditer(pattern, text))
    if not found:
        return text
    m = rng.choice(found)
    return text[:m.start()] + text[m.end():]


def number(rng):
    return rng.choice([str(rng.randint(-20, 120)), "%.3f" % rng.uniform(-20, 120), "0", "-0", ".5", "1e1", "90", "x"])


def with_uuids(rng, text):
    if "(uuid " in text:
        return text
    text = re.sub(r'(?m)^(\t\t\(pad .*)\)$', lambda m: f'{m[1]} (uuid "{uuid.UUID(int=rng.getrandbits(128))}"))', text)
    return re.sub(r'(?m)^(\t\(footprint "[^"]*")', lambda m: f'{m[1]} (uuid "{uuid.UUID(int=rng.getrandbits(128))}")', text)


def damage_board(rng, text):
    for _ in range(rng.choice([0, 0, 1, 2, 4])):
        k = rng.randrange(11)
        if k == 0:
            text = swap_word(rng, text, r'(?m)^\t\(net \d+ "([^"]*)"\)', lambda _: rng.choice(NETS))
        elif k == 1:
            text = swap_word(rng, text, r'\(pad .* \(net \d+ "([^"]*)"\)', lambda _: rng.choice(NETS), 2)
        elif k == 2:
            text = drop(rng, text, r'(?m)^\t\t\(pad .*\n')
        elif k == 3:
            text = swap_word(rng, text, r'(?m)^\t\t\(at ([^)]*)\)', lambda _: f"{rng.randint(0, 80)} {rng.randint(0, 60)} {rng.choice([0, 90, 180, 33.5])}")
        elif k == 4:
            text = swap_word(rng, text, r'\(property "Reference" "([^"]*)"', lambda _: rng.choice(["J1", "J2", "J9", "X1", "CN4", "U7", "P2", "con1"]))
        elif k == 5:
            text = swap_word(rng, text, r'\(pad "([^"]*)"', lambda _: rng.choice(["1", "2", "10", "A1", "B", ""]), 2)
        elif k == 6:
            text = drop(rng, text, r' \(net \d+ "[^"]*"\)')
        elif k == 7:
            text = swap_word(rng, text, r'\(layer "(F.Cu)"\)', lambda _: "B.Cu")
        elif k == 8:
            text = swap_word(rng, text, r'\(property "Value" "([^"]*)"', lambda _: rng.choice(["Mezz", "PinHeader", "100n, 5%", 'say \\"x\\"', ""]))
        elif k == 9:
            text = swap_word(rng, text, r'\(thickness ([^)]*)\)', lambda _: rng.choice(["1.0", "0.8", "2"]))
        else:
            text = swap_word(rng, text, r'(?m)^(\t\(footprint "[^"]*") ', lambda w: w + " (locked yes)")
    return text


def damage_schematic(rng, text):
    word = lambda *w: lambda _: rng.choice(w)
    for _ in range(rng.choice([0, 1, 2, 5])):
        k = rng.randrange(12)
        if k == 0:
            text = swap_word(rng, text, r'\(pin "[^"]*" "[^"]*" "([^"]*)"', word(*NETS))
        elif k == 1:
            text = swap_word(rng, text, r'\((?:from|to|system)_net "([^"]*)"\)', word(*NETS), 3)
        elif k == 2:
            text = drop(rng, text, r'(?m)^ +\(pin(?:_map)? .*\n')
        elif k == 3:
            text = swap_word(rng, text, r'\(type (\w+)\)', word("wire", "cable", "HARNESS", "direct", "odd"))
        elif k == 4:
            text = swap_word(rng, text, r'\((?:from|to) "[^"]*" "([^"]*)"\)', word("J1", "J2", "J9"))
        elif k == 5:
            text = swap_word(rng, text, r'\(pcb_at ([^)]*)\)', lambda _: " ".join(number(rng) for _ in range(rng.randint(1, 4))))
        elif k == 6:
            text = swap_word(rng, text, r'\(source_hash "([^"]*)"\)', word("", "abc", "0123456789abcdef"))
        elif k == 7:
            text = swap_word(rng, text, r'\(swapped (\w+)\)', word("yes", "no", "1", "maybe"), 2)
        elif k == 8:
            text = swap_word(rng, text, r'\((?:pcb|schematic) "([^"]*)"\)', word("gone.kicad_pcb", "", "motherboard/../motherboard/motherboard.kicad_pcb"))
        elif k == 9:
            text = drop(rng, text, r'(?m)^ +\((?:title|label|value|footprint|side|at|size|board_size|cable_length|wire_gauge) .*\n')
        elif k == 10:
            text = swap_word(rng, text, r'\(pin "([^"]*)"', word("1", "11", "A2", "x"))
        else:
            text = swap_word(rng, text, r'\(pin_map "([^"]*)"', word("1", "3", "77", ""))
    return text


def refresh(text, hashes):
    """The boards' true hashes, so that pushes are not refused as stale."""
    for name, h in hashes.items():
        text = re.sub(r'(\(module "%s"(?:(?!\n  \)).)*?\(source_hash )"[^"]*"' % re.escape(name), lambda m: f'{m[1]}"{h}"', text, flags=re.S)
    return text


def record(rng, kind, name):
    pin = lambda n: f'(pin "{n}" "P{n}" "{rng.choice(NETS)}" {rng.choice(["power_in", "GND", "passive", "nc", "odd"])} {number(rng)} {number(rng)})'
    if kind == "pin":
        return pin(name)
    entry = lambda n: f'(entry "{n}" (value "v;w") (pcb_at {number(rng)} {number(rng)}) {" ".join(pin(i) for i in range(1, rng.randint(1, 5)))})'
    if kind == "entry":
        return entry(name)
    if kind == "module":
        return f'(module "{name}" (title "T") (pcb "motherboard/motherboard.kicad_pcb") {entry("J1")})'
    if kind == "connection":
        return f'(connection "{name}" (type cable) (cable_length {number(rng)}) (from "motherboard" "J1") (to "sensor_mezzanine" "J1") (pin_map "1" "{rng.choice([1, 2, 99])}" (swapped yes)))'
    if kind == "instance":
        return f'(board_instance "{name}" (pcb "sensor_mezzanine/sensor_mezzanine.kicad_pcb") (fixed {rng.choice(["yes", "no", "1"])}) (translation {number(rng)} {number(rng)} {number(rng)}) (rotation {number(rng)} 0 {number(rng)}))'
    return (f'(connector_mate "{name}" (from "{rng.choice(["motherboard", "sensor_mezzanine", "power_io_board", "b9"])}" "{rng.choice(["J1", "J2", "J3"])}")'
            f' (to "{rng.choice(["power_io_board", "sensor_mezzanine"])}" "J1") (standoff {number(rng)}) (offset {number(rng)} {number(rng)})'
            f' (flip {rng.choice(["yes", "no"])}) (rotate {number(rng)}))')


def edit(rng, assembly, text):
    if assembly:
        if rng.random() < .35:
            return {"action": "resolve"}
        kind = rng.choice(["instance", "mate", "mate", "odd"] if rng.random() < .1 else ["instance", "mate"])
        name = rng.choice(re.findall(r'\((?:board_instance|connector_mate) "([^"]*)"', text) + ["new"])
    else:
        links = re.findall(r'\(connection "([^"]*)"', text) + ["none"]
        k = rng.random()
        if k < .3:
            return {"action": rng.choice(["swap", "reverse", "auto_map"]), "kind": "connection", "id": rng.choice(links), "row_a": rng.randrange(5), "row_b": rng.randrange(5)}
        if k < .4:
            return {"action": "discover", "kind": "module", "id": rng.choice(["", "extra", "motherboard"]), "record": rng.choice(["power_io_board/power_io_board.kicad_pcb", "sensor_mezzanine/sensor_mezzanine.kicad_pro", "gone.kicad_pcb", ""])}
        kind = rng.choice(["module", "entry", "pin", "connection"])
        name = {"module": rng.choice(["motherboard", "sensor_mezzanine", "new"]), "entry": rng.choice(["J1", "J2", "J5"]), "pin": rng.choice(["1", "2", "42"]), "connection": rng.choice(links)}[kind]
    action = rng.choice(["update", "update", "create", "delete", "odd"] if rng.random() < .3 else ["update", "create"])
    if rng.random() < .75:
        # Mostly the action that fits.
        there = f'"{name}"' in text
        action = "update" if there else "create"
    e = {"action": action, "kind": kind, "id": name, "record": record(rng, kind, name if rng.random() < .95 else "other")}
    if not assembly:
        e.update(module=rng.choice(["motherboard", "sensor_mezzanine"]), entry=rng.choice(["J1", "J2"]))
    return e


def wire(e):
    b = b""
    for i, k in enumerate(["action", "kind", "id", "module", "entry", "record"], 1):
        if e.get(k):
            b += ld(i, e[k])
    for i, k in ((7, "row_a"), (8, "row_b")):
        if e.get(k):
            b += varint(i << 3) + varint(e[k])
    return b


def double(b):
    return struct.unpack("<d", b)[0] if b else 0.0


def shown(b):
    """MultiBoardResponse as the probe writes it."""
    out = {k: one(b, i).decode() for i, k in enumerate(["source"] + SHAPES, 1)}
    names = ["first_instance", "first_component", "second_instance", "second_component"]
    out["collisions"] = [{**{k: one(v, i).decode() for i, k in enumerate(names, 1)}, "clearance_mm": double(one(v, 5))} for n, _, v in fields(b) if n == 8]
    out["alignment"] = [{"mate_id": one(v, 1).decode(), "from_pin": one(v, 2).decode(), "to_pin": one(v, 3).decode(),
                         "lateral_error_mm": double(one(v, 4)), "z_gap_mm": double(one(v, 5)), "aligned": bool(one(v, 6, 0))} for n, _, v in fields(b) if n == 9]
    return out


def same(a, b):
    if isinstance(a, dict) and isinstance(b, dict):
        return a.keys() == b.keys() and all(same(a[k], b[k]) for k in a)
    if isinstance(a, list) and isinstance(b, list):
        return len(a) == len(b) and all(map(same, a, b))
    if isinstance(a, float) or isinstance(b, float):
        return isinstance(a, (int, float)) and isinstance(b, (int, float)) and math.isclose(a, b, rel_tol=1e-9, abs_tol=1e-9)
    return a == b


SABOTAGE = False


def spoiled(rng, x):
    """One answer with one character or number of it wrong, to see that the comparison notices."""
    k = rng.choice([k for k, v in x.items() if v] or [None])
    if k and isinstance(x[k], str):
        i = rng.randrange(len(x[k]))
        x[k] = x[k][:i] + ("#" if x[k][i] != "#" else "%") + x[k][i + 1:]
    elif k == "pads":
        x[k].popitem()
    elif k and isinstance(x[k][0], str):
        x[k][0] += "#"
    elif k and isinstance(x[k][0], dict):
        for n, v in x[k][0].items():
            if isinstance(v, float):
                x[k][0][n] = v + 1e-6
    return x


class Case:
    """The project twice, one for each program, under paths of one length."""
    def __init__(self, probe, project, rng, root):
        self.probe, self.rng = probe, rng
        self.kicad, self.ours = Path(root, "kicad"), Path(root, "blood")
        shutil.copytree(project, self.kicad)
        for f in self.kicad.rglob("*.kicad_pcb"):
            f.write_text(damage_board(rng, with_uuids(rng, f.read_text())))
        s = self.kicad / "system.kicad_mbsch"
        s.write_text(damage_schematic(rng, s.read_text()))
        shutil.copytree(self.kicad, self.ours)

    def files(self, root):
        return {str(f.relative_to(root)): f.read_bytes() for f in sorted(root.rglob("*")) if f.suffix in (".kicad_pcb", ".kicad_mbsch", ".kicad_mbasm")}

    def ask(self, *asked):
        lines = "\n".join(json.dumps(q) for q in asked).replace(str(self.kicad), str(self.ours))
        f = self.ours / "asked.json"
        f.write_text(lines)
        r = subprocess.run([self.probe, "multiboard", str(f)], capture_output=True, text=True)
        assert r.returncode == 0, (r.returncode, r.stderr, lines[:2000])
        return [json.loads(x) for x in r.stdout.replace(str(self.ours), str(self.kicad)).splitlines()]

    def cli(self, *args):
        out = self.kicad / "out"
        if out.exists():
            out.unlink()
        r = subprocess.run([RUNTIME + "/bin/kicad-cli", "multiboard", *args, "-o", str(out), str(self.kicad / "system.kicad_mbsch")], capture_output=True, text=True)
        return out.read_text() if out.exists() else None, r.stderr, r.returncode


class Server:
    def __init__(self, board):
        self.dir = tempfile.TemporaryDirectory(prefix="mb-", dir=os.environ.get("TMPDIR"))
        sock = self.dir.name + "/s"
        self.proc = subprocess.Popen(ORACLE + ["--socket", sock, "--parent-pid", str(os.getpid())], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.c = Client(sock, "agent:mb")
        end = time.monotonic() + 10
        while True:
            r = self.c.send("kiapi.common.commands.OpenDocument", varint(8) + varint(3) + ld(2, str(board)))
            if r[0] != "AS_NOT_READY" or time.monotonic() > end:
                break
            time.sleep(.025)
        assert r[0] == "AS_OK", r[:2]
        self.doc = varint(8) + varint(3) + ld(4, board.name)

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.proc.terminate()
        self.proc.wait(timeout=10)
        self.dir.cleanup()

    def ask(self, name, body):
        st, why, _, b = self.c.send(ASM + name, ld(1, self.doc) + body)
        return shown(b) if st == "AS_OK" else {"error": why}

    def nets(self):
        """{uuid of a pad: its net} of the open board"""
        r = self.c.send("kiapi.common.commands.SaveDocumentToString", ld(1, self.doc))
        assert r[0] == "AS_OK", r[:2]
        out = {}
        for pad in re.split(r"\n\t\t\(pad ", one(r[3], 2).decode())[1:]:
            pad = pad.split("\n\t\t)")[0]
            net = re.search(r'\n\t\t\t\(net (?:\d+ )?"((?:[^"\\]|\\.)*)"\)', pad)
            out[re.search(r'\(uuid "([^"]*)"', pad)[1]] = net[1].replace('\\"', '"') if net else ""
        return out


def judge(what, theirs, ours):
    """What differs, as text, or None."""
    if ("error" in theirs) != ("error" in ours):
        return f"{what}: KiCad {str(theirs)[:300]} | ours {str(ours)[:300]}"
    if "error" in theirs:
        return None if theirs["error"] == ours["error"] else f"{what}: refused with {theirs['error']!r} | {ours['error']!r}"
    for k in theirs:
        a, b = theirs[k], ours[k]
        if k == "manifest_json" and a and b:
            a, b = json.loads(a), json.loads(b)
        if not same(a, b):
            if isinstance(a, str):
                for x, y in zip(a.split("\n") + [""], b.split("\n") + [""]):
                    if x != y:
                        return f"{what}.{k}: {x!r} | {y!r}"
            return f"{what}.{k}: {str(a)[:400]} | {str(b)[:400]}"


def run(probe, project, seed, tally):
    rng, wrong = random.Random(seed), []

    def note(what, theirs, ours):
        if SABOTAGE:
            # The manifest is left alone: a wrong character in it may not be JSON any more.
            ours = spoiled(random.Random(rng.random()), {k: json.loads(json.dumps(v)) for k, v in ours.items() if k in theirs and k != "manifest_json"})
            ours.update({"manifest_json": theirs["manifest_json"]} if "manifest_json" in theirs else {})
        d = judge(what, theirs, ours)
        k = what + (" refused: " + re.sub(r"[:'].*| in .*| for .*", "", theirs["error"]) if "error" in theirs else "")
        tally[k] = tally.get(k, 0) + 1
        if d:
            wrong.append(f"seed {seed} {d}")

    with tempfile.TemporaryDirectory(prefix="mb-", dir=os.environ.get("TMPDIR")) as root:
        case = Case(probe, project, rng, root)
        sch, asm, board = (case.kicad / x for x in ("system.kicad_mbsch", "system.kicad_mbasm", rng.choice(["motherboard/motherboard.kicad_pcb"] + 2 * ["sensor_mezzanine/sensor_mezzanine.kicad_pcb", "power_io_board/power_io_board.kicad_pcb"])))
        # The command line, on the files alone.
        texts = case.ask({"op": "texts", "path": str(sch)})[0]
        note("cli erc", {"erc": case.cli("erc", "--format", "text")[0]}, texts)
        note("cli bom", {"csv": case.cli("export-bom", "--format", "csv")[0]}, texts)
        try:
            server = Server(board)
        except AssertionError as e:
            tally["board not opened by KiCad"] = tally.get("board not opened by KiCad", 0) + 1
            server = None
        if server:
            with server:
                for path in (sch, asm):
                    q = {"op": "get", "path": str(path)}
                    note("get", server.ask("GetMultiBoard", ld(2, str(path))), case.ask(q)[0])
                    for _ in range(6):
                        text = path.read_text()
                        q = {"op": "edit", "path": str(path), "edits": [edit(rng, path == asm, text) for _ in range(rng.randint(1, 3))], "save": rng.random() < .3}
                        body = ld(2, str(path)) + b"".join(ld(4, wire(e)) for e in q["edits"]) + (varint(5 << 3) + varint(1) if q["save"] else b"")
                        if rng.random() < .2:
                            q["expected_source"] = rng.choice([text, case.ask({"op": "get", "path": str(path)})[0].get("source", "x")])
                            body += ld(6, q["expected_source"])
                        t, o = server.ask("EditMultiBoard", body), case.ask(q)[0]
                        note("edit " + path.suffix[-3:], t, o)
                        for source in {t.get("source", ""), ""}:
                            gap = rng.choice([.2, 1., 5.])
                            t = server.ask("ValidateMultiBoard", ld(2, str(path)) + (ld(3, source) if source else b"") + varint(4 << 3 | 1) + struct.pack("<d", gap))
                            v = case.ask({"op": "validate", "path": str(path), "source": source, "min_clearance_mm": gap})[0]
                            note("validate " + path.suffix[-3:], t, v)
                            if path == sch and "error" not in t:
                                for push in (False, True):
                                    diff = t["push_diff_json" if push else "import_diff_json"]
                                    ids = [a["id"] for a in json.loads(diff)["actions"] if rng.random() < .6 and (not push or a["module"] == board.stem or rng.random() < .05)]
                                    if rng.random() < .05:
                                        ids.append("ECO_IMP_999")
                                    if rng.random() < .05:
                                        diff += " "
                                    body = ld(2, str(path)) + (ld(3, source) if source else b"") + ld(5, diff) + b"".join(ld(6, i) for i in ids) + (varint(4 << 3) + varint(1) if push else b"")
                                    before = server.nets() if push else {}
                                    x = server.ask("ApplyMultiBoardEco", body)
                                    x = {k: w for k, w in x.items() if k in ("source", "error")}
                                    y = case.ask({"op": "push" if push else "import", "path": str(path), "source": source, "expected_diff_json": diff, "action_ids": ids, "board": str(board)})[0]
                                    if push:
                                        after = server.nets()
                                        if "error" not in x:
                                            x["pads"] = {u: n for u, n in after.items() if before[u] != n}
                                            server.c.send("kiapi.common.commands.UndoCommit", b"")
                                        if "error" not in y:
                                            y["pads"] = {u: n for u, n in y["pads"] if before.get(u) != n}
                                        moved = before != after
                                        note("push" + (" of %d" % len(x["pads"]) if "pads" in x else ""), x, y)
                                        if moved:
                                            # Each push starts from the file: this server's board is spent.
                                            break
                                    else:
                                        note("import", x, y)
                                else:
                                    continue
                                break
                        else:
                            continue
                        server.__exit__()
                        server.__init__(board)
        if case.files(case.kicad) != case.files(case.ours):
            wrong.append(f"seed {seed} saved files differ")
            return wrong
        if rng.random() < .8:
            hashes = {}
            for m in re.findall(r'\n  \(module "([^"]*)"', sch.read_text()):
                hashes[m] = case.ask({"op": "edit", "path": str(sch), "source": "(kicad_mbsch)", "edits": [{"action": "discover", "kind": "module", "id": "x", "record": f"{m}/{m}.kicad_pcb"}]})[0].get("source", "")
                found = re.search(r'\(source_hash "([^"]*)"', hashes[m])
                hashes[m] = found[1] if found else ""
            text = refresh(sch.read_text(), hashes)
            for r in (case.kicad, case.ours):
                (r / "system.kicad_mbsch").write_text(text)
        for way in ("push", "import"):
            was = case.files(case.kicad)
            # Refused work is not saved, but the boards before the refusal are written.
            o = case.ask({"op": "eco " + way, "path": str(sch)})[0]
            diff, err, code = case.cli("eco", "--direction", way, "--apply")
            t = {"diff": diff, "errors": re.findall(r"ECO error: (.*)", err)}
            if o["errors"]:
                o["diff"] = None
            else:
                (case.ours / "system.kicad_mbsch").write_text(o["source"].replace(str(case.kicad), str(case.ours)))
            note("cli eco " + way + (" stopped" if t["errors"] else ""), t, o)
            a, b = case.files(case.kicad), case.files(case.ours)
            tally["boards written by eco push"] = tally.get("boards written by eco push", 0) + (way == "push" and any(a[f] != was[f] for f in a if f.endswith("pcb")))
            for f in a:
                if a[f] != b[f]:
                    wrong.append(f"seed {seed} cli eco {way} wrote {f} differently")
    return wrong


def main():
    global SABOTAGE
    args = sys.argv[1:]
    take = lambda name, default: int(args.pop(args.index(name) + 1)) if name in args else default
    seed, rounds, jobs = take("--seed", 1), take("--rounds", 20), take("--jobs", 3)
    SABOTAGE = "--sabotage" in args
    probe, project = [a for a in args if not a.startswith("--")][:2]

    def one_round(i):
        tally = {}
        return run(os.path.abspath(probe), project, seed + i, tally), tally

    tally, wrong = {}, []
    with ThreadPoolExecutor(jobs) as pool:
        for w, t in pool.map(one_round, range(rounds)):
            wrong += w
            for k, n in t.items():
                tally[k] = tally.get(k, 0) + n
    for w in wrong[:40]:
        print(w[:700])
    print(json.dumps(tally, sort_keys=True, indent=1))
    # What only counts rounds is no answer.
    answers = sum(n for k, n in tally.items() if not k.startswith("board"))
    print(f"{answers} answers, {len(wrong)} differ")
    return bool(wrong)


if __name__ == "__main__":
    sys.exit(main())
