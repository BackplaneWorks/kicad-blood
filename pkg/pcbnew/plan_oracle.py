"""`pcbnew.plan` against KiCad's own api-server: random plans over real boards, and random
proposals, updates, approvals and stops of them by an agent and by the person. Each command
is given to the engine on the plan KiCad had before it; the plans, answers and refusals after
it and the audit of every plan (with parts at the corridors' ends) are compared.

  plan_oracle.py PROBE BOARD.kicad_pcb ... [--seed N] [--rounds N]   boards are copied, never written

PROBE is `blood build drc_probe.check.main`. One difference is meant: KiCad lets an agent's
proposal replace the person's note, the engine and the IPC server do not."""
import json, random, re, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "kicad_ipc" / "test"))
from kipc import Client, fields, ld, one, varint
from zone_test import ORACLE, session

PLAN = "kiapi.backplane.plan."
STATES = ["proposed", "proposed", "approved", "rejected", "routing", "routed", "verified", "failed"]
NAMES = {"corridors": "c", "planes": "p", "groups": "g", "splits": "s", "notes": "n", "constraints": "k"}


def on_board(text):
    """{reference: nets of its pads}"""
    out = {}
    for block in re.split(r"\n\t\(footprint ", text)[1:]:
        block = block.split("\n\t)\n")[0]
        ref = re.search(r'\(property "Reference" "([^"]*)"', block)
        nets = re.findall(r'\n\t\t\t\(net (?:\d+ )?"([^"]+)"\)', block)
        if ref and nets:
            out.setdefault(ref[1], set()).update(nets)
    return out


class Maker:
    def __init__(self, rng, parts, layers):
        self.rng, self.parts, self.layers = rng, parts, layers
        self.refs = sorted(parts)
        self.nets = sorted({n for v in parts.values() for n in v})

    def spot(self):
        r = self.rng
        if r.random() < 0.7:
            return [100 + r.randrange(9) * 2.5, 60 + r.randrange(7) * 2.5]
        return [round(r.uniform(90, 130), 7), round(r.uniform(50, 80), 7)]

    def path(self, least=2):
        return [self.spot() for _ in range(self.rng.randint(least, 5))]

    def person(self):
        return self.rng.choice(["person", "agent:x", "agent:zones", ""])

    def item(self, array, i):
        r = self.rng
        x = {"id": f"{NAMES[array]}-{i}"}
        some = lambda p, k, v: x.update({k: v}) if r.random() < p else None
        if array == "corridors":
            ref = r.choice(self.refs)
            x.update(layer=r.choice(self.layers), path=self.path(), group=f"g-{r.randrange(4)}")
            some(.6, "width", round(r.choice([0, .3, 1.2, 2.4]) * r.choice([1, .98, .985]), 7))
            some(.7, "from", r.sample(self.refs, min(len(self.refs), r.randint(1, 2))))
            some(.7, "to", [r.choice(self.refs), "NOT1"][:r.randint(1, 2)])
            some(.3, "vias", self.path(1))
            some(.3, "escapes", [{"at": self.spot(), "ref": ref}])
            some(.3, "progress", dict(routed=r.randrange(3), total=3))
            some(.3, "order", r.randrange(5))
            some(.2, "notes", None)
        elif array == "planes":
            x.update(layer=r.choice(self.layers), outline=[self.path(3)], net=r.choice(self.nets))
            some(.3, "priority", r.randrange(4))
        elif array == "groups":
            near = sorted(self.parts[r.choice(self.refs)])
            x["nets"] = [r.choice(near + ["/gone", r.choice(self.nets)]) for _ in range(r.randint(0, 7))]
            some(.5, "name", r.choice(["", "bus", "Ünï"]))
            some(.3, "diff_pairs", [["/A", "/B"]])
            some(.3, "max_skew", .25)
        elif array == "splits":
            x.update(layer=r.choice(self.layers), path=self.path())
            some(.3, "gap", .4)
        elif array == "notes":
            x.update(at=self.spot(), text="é")
        else:
            some(.5, "ref", "U1")
        if array in ("corridors", "planes"):
            some(.2, "edited", True)
        if array in ("corridors", "planes", "groups"):
            some(.8, "status", r.choice(STATES))
            some(.2, "locked", True)
        if array in ("corridors", "planes", "notes", "constraints"):
            some(.6, "author", self.person())
        return x

    def plan(self, most):
        r = self.rng
        p = {a: [self.item(a, i) for i in r.sample(range(5), r.randint(0, most))] for a in NAMES}
        p["layers"] = [dict(layer=l, role=r.choice(["signal", "power"]), status=r.choice(STATES), note=r.choice(["", "x"]))
                       for l in r.sample(self.layers, r.randint(0, len(self.layers)))]
        return p

    def op(self, array):
        r, i = self.rng, self.rng.randrange(6)
        verb = r.choice(["add", "add", "set", "set", "set", "delete", "status", "progress", "odd"])
        x = {"op": verb, "id": f"{NAMES[array]}-{i}"}
        item = self.item(array, i)
        if verb == "add":
            if r.random() < .5:
                del item["id"]
            x.update(kind=r.choice([array[:-1]] * 9 + ["odd"]), item=item)
        elif verb == "set":
            x["fields"] = {k: r.choice([v, v, v, None]) if k not in ("layer", "path", "at", "outline", "id") else v
                           for k, v in item.items() if k != "id" and r.random() < .6}
        elif verb == "status":
            x["status"] = r.choice(STATES + ["odd"])
        elif verb == "progress":
            x.update(routed=1, total=2)
        return x


def strings(b, n):
    return [v.decode() for k, _, v in fields(b) if k == n]


def bare(p):
    return {k: ([{**h, "at": ""} for h in v] if k == "history" else v) for k, v in p.items() if k != "board" and k != "derived"}


def rounds(probe, board, seed, count):
    rng, text = random.Random(f"{seed} {Path(board).stem}"), Path(board).read_text()
    parts = on_board(text)
    layers = re.findall(r'\n\t\t\(\d+ "([^"]+\.Cu)" \w+', text)
    if not parts:
        return 0, []
    make, asks, want = Maker(rng, parts, layers), [], []
    with session(ORACLE, board) as (agent, doc, path):
        person = Client(agent.path if hasattr(agent, "path") else str(Path(path).parent / "s"), "person")
        now = None

        def look():
            st, why, _, b = agent.send(PLAN + "GetPlan", ld(1, doc) + b"\x10\x01")
            assert st == "AS_OK", (st, why)
            p = json.loads(one(b, 1))
            asks.append(dict(op="audit", input=bare(p)))
            want.append(("audit", None, p["derived"]["audit"]))
            return bare(p)

        for n in range(count):
            if n % 8 == 0:
                start = dict(make.plan(4), format=1, revision=n, history=[dict(revision=n, actor=rng.choice(["person", "agent:x"]), op="update", items=[f"c-{i}" for i in range(3)])])
                Path(path).with_suffix(".kicad_plan").write_text(json.dumps(start))
                assert agent.send("kiapi.common.commands.RevertDocument", ld(1, doc))[0] == "AS_OK"
                now = look()
            c, name = rng.choice([(agent, "agent:zones"), (person, "person")])
            verb = rng.choice(["ProposePlan", "UpdatePlan", "UpdatePlan", "ApprovePlan", "StopPlanRouting"])
            ask = dict(current=now, client=name)
            if verb == "ProposePlan":
                sent, replace = make.plan(3), rng.random() < .4
                # The one difference that is meant.
                sent["notes"] = [x for x in sent["notes"] if x["id"] not in {y["id"] for y in now["notes"]}]
                ask.update(proposal=sent, replace_proposed=replace)
                body, op = ld(2, json.dumps(sent)) + (b"\x18\x01" if replace else b""), "plan.propose"
            elif verb == "UpdatePlan":
                ops, base = [make.op(rng.choice(list(NAMES))) for _ in range(rng.randint(1, 6))], rng.choice([0, max(0, now["revision"] - 1)])
                ask.update(ops=ops, base=base)
                body, op = (varint(16) + varint(base) if base else b"") + ld(3, json.dumps(ops)), "plan.update"
            elif verb == "ApprovePlan":
                layer, ids, yes = rng.choice(["", rng.choice(layers)]), [f"{rng.choice('cpgs')}-{rng.randrange(6)}" for _ in range(rng.randint(0, 3))], rng.random() < .6
                ask.update(layer=layer, ids=ids, approve=yes)
                body, op = (ld(2, layer) if layer else b"") + b"".join(ld(3, i) for i in ids) + (b"\x20\x01" if yes else b""), "plan.approve"
            else:
                body, op = b"", "plan.stop"
            st, why, _, b = c.send(PLAN + verb, ld(1, doc) + body)
            asks.append(dict(op=op, input=ask))
            now = look() if st == "AS_OK" else now
            asked = want.pop() if st == "AS_OK" else None
            audit = asks.pop() if asked else None
            said = (strings(b, 2), strings(b, 3), json.loads(one(b, 4))) if st == "AS_OK" and verb in ("ProposePlan", "UpdatePlan") else None
            want.append((op, said, now if st == "AS_OK" else why))
            if asked:
                asks.append(audit)
                want.append(asked)
        with tempfile.TemporaryDirectory() as root:
            file = Path(root) / "asks"
            file.write_text("\n".join(json.dumps(a) for a in asks))
            r = subprocess.run([probe, path, "plans", str(file)], capture_output=True, text=True)
    lines = r.stdout.splitlines()
    assert r.returncode == 0 and len(lines) == len(asks), (r.returncode, len(lines), len(asks), r.stderr[:300])
    return len(asks), [x for a, w, l in zip(asks, want, lines) for x in unlike(a, w, json.loads(l))]


def shaped(p):
    """The engine's plan as KiCad writes one: some values are left out when they are not set."""
    p = bare(p)
    for c in p.get("corridors", []):
        if not any(c["progress"].values()):
            del c["progress"]
        if not c["edited"]:
            del c["edited"]
    return p


def unlike(ask, want, got):
    op, said, value = want
    if op == "audit":
        mine = dict(warnings=[dict(kind=i["kind"], layer=i["layer"], items=[x for x in (i["item_a"], i["item_b"]) if x], text=i["message"], at=i["at"]) for i in got["issues"]],
                    buses=[dict(group=x["group_id"], nets=x["net_count"], min_length=x["min_length_mm"], max_length=x["max_length_mm"], skew=x["skew_mm"]) for x in got["buses"]])
        return [(op, k, mine[k], value[k]) for k in mine if mine[k] != value[k]]
    if isinstance(value, str):
        # KiCad's words for what its JSON library refuses are the library's.
        return [] if got.get("error") else [(op, "accepted", ask["input"].get("ops") or ask["input"].get("proposal"), value)]
    if got.get("error"):
        return [(op, "refused", got["error"], ask["input"].get("ops") or ask["input"].get("proposal"))]
    out = []
    if said and said != (got["applied"], got["refused"], json.loads(got["reasons_json"])):
        out.append((op, "answer", (got["applied"], got["reasons_json"]), said))
    mine = shaped(got if op == "plan.stop" else got["plan"])
    return out + [(op, k, mine.get(k), value[k]) for k in value if mine.get(k) != value[k]]


if __name__ == "__main__":
    args = sys.argv[1:]
    opt = lambda name, d: int(args.pop(args.index(name) + 1)) if name in args else d
    seed, count = opt("--seed", 1), opt("--rounds", 80)
    args = [a for a in args if not a.startswith("--")]
    total = bad = 0
    with ThreadPoolExecutor(3) as pool:
        for board, (n, off) in zip(args[1:], pool.map(lambda b: rounds(args[0], b, seed, count), args[1:])):
            total, bad = total + n, bad + len(off)
            for x in off[:3]:
                print(Path(board).stem, x[0], x[1], "\n   ours ", str(x[2])[:700], "\n   KiCad", str(x[3])[:700])
    print(f"{total} answers of {len(args) - 1} boards, {bad} differ")
    sys.exit(1 if bad else 0)
