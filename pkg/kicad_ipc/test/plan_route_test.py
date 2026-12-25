"""RoutePlan and VerifyPlan against KiCad's own api-server, on a plan made from
the board itself: nets already routed, nets with missing connections, a corridor
between two parts, nets that are not there, planes with and without a net.

  plan_route_test.py SERVER [--verify-only] BOARD.kicad_pcb ...   boards are copied, never written

With --verify-only both servers check the same untouched copper, including
a group whose only net is missing. Otherwise one net loses its tracks first. The two routers draw different copper, so a
corridor with something to route is compared by its total alone, and what this server says of the result
is checked by kicad-cli's design rule check of the saved board.

Two planes that overlap are poured in one go here. KiCad pours one by one and
leaves them too close to each other, so those are judged alone: its check must
find no error between them, nor between one and anything but a zone that was on
the board before. Neither server refills those."""
import json, re, shutil, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from kipc import RUNTIME, fields, ld, one, varint
from zone_test import ORACLE, session

PLAN = "kiapi.backplane.plan."
# What the place chosen for a test plane brings with it: pads with room for one
# spoke, and drawn mask openings, which no pour looks at.
SPOT = ("starved_thermal", "solder_mask_bridge")


ABSENT = "/no such net"


def nets_of(text):
    """{net: [part, ...]} of the board's pads."""
    out = {}
    for block in re.split(r"\n\t\(footprint ", text)[1:]:
        block = block.split("\n\t)\n")[0]
        ref = re.search(r'\(property "Reference" "([^"]*)"', block)
        for net in re.findall(r'\n\t\t\t\(net (?:\d+ )?"([^"]+)"\)', block):
            out.setdefault(net, []).append(ref[1] if ref else "")
    return out


def plan_for(text):
    pads = nets_of(text)
    multi = sorted(n for n, r in pads.items() if len(r) > 2)
    pairs = sorted(n for n, r in pads.items() if len(r) == 2)
    one_pad = sorted(n for n, r in pads.items() if len(r) == 1)
    x, y = map(float, re.search(r"\n\t\(footprint .*?\n\t\t\(at ([-\d.]+) ([-\d.]+)", text, re.S).groups())
    box = [[x - 4, y - 4], [x + 4, y - 4], [x + 4, y + 4], [x - 4, y + 4]]
    hole = [[x - 1, y - 1], [x + 1, y - 1], [x + 1, y + 1], [x - 1, y + 1]]
    parts = sorted({r for r in pads[multi[0]] if r})
    groups = {"g-1": pairs[:6], "g-2": multi[:3], "g-3": one_pad[:2] + [ABSENT], "g-4": multi[:1], "g-5": []}
    corridor = lambda i, g, **k: dict(id=f"c-{i}", group=g, layer="F.Cu", path=[[x, y], [x + 2, y + 2]], order=i, status="approved", **k)
    return dict(
        format=1, revision=1,
        groups=[dict(id=k, name=k, nets=v, **({"max_skew": 0.001} if k == "g-2" else {"max_length": 0.5} if k == "g-1" else {})) for k, v in groups.items()],
        corridors=[corridor(1, "g-1"), corridor(2, "g-2"), corridor(3, "g-3"),
                   corridor(4, "g-4", **{"from": parts[:1], "to": parts[1:2]}), corridor(5, "g-5"), corridor(6, "g-none"),
                   dict(corridor(7, "g-1"), status="proposed")],
        planes=[dict(id="p-1", layer="F.Cu", net=multi[0], outline=[box, hole], priority=9, status="approved"),
                dict(id="p-2", layer="F.Cu", net=ABSENT, outline=[box], status="approved"),
                dict(id="p-3", layer="No.Cu", net=multi[0], outline=[box], status="approved"),
                dict(id="p-4", layer="B.Cu", net=multi[0], outline=[box])])


def tokens(text):
    return re.findall(r'"(?:[^"\\]|\\.)*"|[()]|[^\s()]+', text)


def tree(text):
    stack = [[]]
    for t in tokens(text):
        if t == "(":
            stack.append([])
        elif t == ")":
            done = stack.pop()
            stack[-1].append(done)
        else:
            stack[-1].append(t)
    return stack[0][0]


def area(pts):
    p = [(float(q[1]), float(q[2])) for q in pts[1:]]
    return abs(sum(a[0] * b[1] - b[0] * a[1] for a, b in zip(p, p[1:] + p[:1]))) / 2


def zone_of(board, zone_id):
    """(what the zone says, area of its copper)"""
    z = next(z for z in board if z[0] == "zone" and ["uuid", f'"{zone_id}"'] in z)
    said = sorted(json.dumps(x) for x in z[1:] if x[0] not in ("uuid", "filled_polygon"))
    return said, sum(area(next(q for q in x if q[0] == "pts")) for x in z if x[0] == "filled_polygon")


def plain(net):
    """A net's name as the design rule report prints it."""
    return net.replace("{slash}", "/")


def checked(path):
    """KiCad's own design rule report of a saved board"""
    out = Path(path).with_suffix(".drc.json")
    subprocess.run([RUNTIME + "/bin/kicad-cli", "pcb", "drc", "--format", "json", "--all-track-errors", "--severity-all", "-o", out, path],
                   check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    return json.loads(out.read_text())


def findings(path):
    """{net: errors}, nets with a missing connection"""
    got = checked(path)
    nets = lambda v: [m[1] for i in v["items"][:2] if (m := re.search(r"\[([^\]]*)\]", i["description"]))]
    errors = {}
    for v in got["violations"]:
        for n in nets(v) if v["severity"] == "error" and not v.get("excluded") else []:
            errors[n] = errors.get(n, 0) + 1
    return errors, {n for v in got["unconnected_items"] for n in nets(v)}


def verify_only(server, board):
    """Compare all report fields before routing can change the two boards."""
    source = Path(board).read_text()
    assert json.dumps(ABSENT) not in source
    plan = plan_for(source)
    plan["groups"].append(dict(id="gone", name="removed", nets=[ABSENT]))
    plan["corridors"].append(dict(plan["corridors"][0], id="removed", group="gone", status="verified"))

    def verify(argv):
        with session(argv, board) as (client, doc, copy):
            file = Path(copy).with_suffix(".kicad_plan")
            file.write_text(json.dumps(plan))
            assert client.send("kiapi.common.commands.RevertDocument", ld(1, doc))[0] == "AS_OK"
            st, why, kind, body = client.send(PLAN + "VerifyPlan", ld(1, doc))
            assert st == "AS_OK" and kind == PLAN + "VerifyPlanResponse", (st, why, kind)
            if argv != ORACLE:
                assert b"removed" not in [v for n, _, v in fields(body) if n == 1]
                saved = json.loads(file.read_text())
                assert next(c for c in saved["corridors"] if c["id"] == "removed")["status"] == "routed"
            return json.loads(one(body, 2))

    native, reference = verify([server]), verify(ORACLE)
    assert native.keys() == reference.keys() == {g["id"] for g in plan["groups"]}
    for group in plan["groups"]:
        key = group["id"]
        expected = reference[key].copy()
        # KiCad 17.4 skips unknown nets. We must never certify a missing net.
        if ABSENT in group["nets"]:
            expected["ok"] = False
        assert native[key] == expected, (key, native[key], expected)
    print(f"{Path(board).stem}: {len(native)} VerifyPlan groups passed including missing-net demotion")
    return 0


def drive(argv, board, plan, judge):
    with session(argv, board) as (c, doc, path):
        file = Path(path).with_suffix(".kicad_plan")
        file.write_text(json.dumps(plan))
        assert c.send("kiapi.common.commands.RevertDocument", ld(1, doc))[0] == "AS_OK"
        steps, made = [], []
        for _ in range(60):
            st, why, _, b = c.send(PLAN + "RoutePlan", ld(1, doc) + b"\x18\x06" + varint(32) + varint(1500))
            assert st == "AS_OK", (st, why)
            made = [v.decode() for n, _, v in fields(b) if n == 7]
            report = json.loads(one(b, 8, b"") or b"{}")
            steps.append(dict(done=one(b, 1, 0), stopped=one(b, 2, 0), corridor=one(b, 3, b"").decode(),
                              routed=one(b, 4, 0), total=one(b, 5, 0), failed=one(b, 6, 0), report=report))
            if one(b, 1, 0):
                break
        st, why, _, b = c.send(PLAN + "VerifyPlan", ld(1, doc))
        assert st == "AS_OK", (st, why)
        verify = json.loads(one(b, 2))
        assert c.send("kiapi.common.commands.SaveDocument", ld(1, doc))[0] == "AS_OK"
        board_tree = tree(Path(path).read_text())
        saved = json.loads(file.read_text())
        rows = {i["id"]: (i["status"], i.get("progress")) for k in ("corridors", "planes") for i in saved[k]}
        return steps, verify, [zone_of(board_tree, i) for i in made], rows, findings(path) if judge else None


def without_tracks(board, root):
    """A copy with one two-pad net's tracks gone, and the net."""
    text = Path(board).read_text()
    two = sorted(n for n, r in nets_of(text).items() if len(r) == 2)
    for net in two:
        less = re.sub(r"\n\t\(segment\n(?:\t\t.*\n)*\t\)", lambda m: "" if f'(net "{net}")' in m[0] else m[0], text)
        if less != text:
            break
    copy = Path(root) / Path(board).name
    copy.write_text(less)
    for ext in (".kicad_pro", ".kicad_dru"):
        if Path(board).with_suffix(ext).exists():
            shutil.copy(Path(board).with_suffix(ext), root)
    return copy, net


def compare(server, board):
    bad, name = [], Path(board).stem
    with tempfile.TemporaryDirectory(prefix="plan-") as root:
        copy, cut = without_tracks(board, root)
        gaps = findings(copy)[1]
        plan = plan_for(copy.read_text())
        plan["groups"].append(dict(id="g-9", nets=[cut]))
        plan["corridors"].append(dict(plan["corridors"][0], id="c-9", group="g-9", order=0))
        plan["groups"][0]["nets"] = [n for n in plan["groups"][0]["nets"] if n != cut]
        with ThreadPoolExecutor(2) as pool:
            a, b = pool.submit(drive, [server], copy, plan, True), pool.submit(drive, ORACLE, copy, plan, False)
            (steps, verify, zones, rows, (errors, loose)), (ksteps, kverify, kzones, krows, _) = a.result(), b.result()
    # Corridors both engines had copper to draw for.
    wanted = {g["id"] for g in plan["groups"] if any(plain(n) in gaps for n in g["nets"])}
    drawn = {c["id"] for c in plan["corridors"] if c["group"] in wanted}
    for s, k in zip(steps, ksteps):
        for x in (s, k):
            for i in drawn:
                x["report"].pop(i, None)
        if s["corridor"] in drawn:
            for i in ("routed", "failed"):
                s.pop(i), k.pop(i)
        if s != k:
            bad.append(("step", s, k))
    if len(steps) != len(ksteps):
        bad.append(("steps", len(steps), len(ksteps)))
    for (said, copper), (ksaid, kcopper) in zip(zones, kzones):
        if said != ksaid:
            bad.append(("zone", [x for x in said if x not in ksaid], [x for x in ksaid if x not in said]))
        if abs(copper - kcopper) > max(0.02, 0.005 * kcopper):
            bad.append(("zone copper", copper, kcopper))
    if len(zones) != len(kzones):
        bad.append(("zones", len(zones), len(kzones)))
    for g in plan["groups"]:
        mine, ref = verify[g["id"]], kverify[g["id"]]
        want = dict(ref, drc=sum(errors.get(plain(n), 0) for n in g["nets"]), unrouted=len(loose.intersection(map(plain, g["nets"]))))
        if g["id"] in wanted:
            want.update({k: mine[k] for k in ("min_length", "max_length", "skew")})
        want["ok"] = (ABSENT not in g["nets"] and not want["drc"] and not want["unrouted"] and want["max_length"] <= (g.get("max_length") or 1e9)
                      and want["skew"] <= (g.get("max_skew") or 1e9))
        if any(abs(mine[k] - want[k]) > 1e-9 for k in want):
            bad.append(("verify " + g["id"], mine, want))
    ok = {g["id"]: verify[g["id"]]["ok"] for g in plan["groups"]}
    for c in plan["corridors"]:
        st, progress = rows[c["id"]]
        if c["id"] not in drawn and progress != krows[c["id"]][1]:
            bad.append((c["id"], progress, krows[c["id"]][1]))
        want = c["status"] if c["status"] == "proposed" else "verified" if ok.get(c["group"]) else "routed"
        if c["id"] not in drawn and st != want:
            bad.append((c["id"], st, want))
    for p in plan["planes"]:
        st, ref = rows[p["id"]][0], krows[p["id"]][0]
        if st != ("routed" if ref == "verified" and errors.get(plain(p["net"])) else ref):
            bad.append((p["id"], st, ref))
    done, kdone = ([sum(x[c][1][k] for c in drawn if x[c][1] and x[c][0] != "proposed") for k in ("routed", "total")] for x in (rows, krows))
    print(f"{name}: {len(steps)} steps, {len(zones)} planes; nets of corridors with gaps: {done[0]} of {done[1]} whole here, "
          f"{kdone[0]} of {kdone[1]} in KiCad;", "the rest equal" if not bad else f"{len(bad)} DIFFER")
    for what, x, y in bad[:6]:
        print("  ", what, "\n     ours ", str(x)[:600], "\n     KiCad", str(y)[:600])
    return len(bad)


def overlapping(server, board):
    text = Path(board).read_text()
    pads = nets_of(text)
    a, b = sorted(pads, key=lambda n: (-len(pads[n]), n))[:2]
    xy = [tuple(map(float, m)) for m in re.findall(r"\n\t\(footprint .*?\n\t\t\(at ([-\d.]+) ([-\d.]+)", text, re.S)]
    x, y = sorted(xy)[len(xy) // 2]
    box = lambda dx: [[[x - 6 + dx, y - 6], [x + 6 + dx, y - 6], [x + 6 + dx, y + 6], [x - 6 + dx, y + 6]]]
    plan = dict(format=1, revision=1, groups=[dict(id="g-1", name="g-1", nets=[a, b])], corridors=[],
                planes=[dict(id="p-1", layer="F.Cu", net=a, outline=box(0), priority=19, status="approved"),
                        dict(id="p-2", layer="F.Cu", net=b, outline=box(4), priority=18, status="approved")])
    with tempfile.TemporaryDirectory(prefix="planes-") as root:
        copy = Path(root) / Path(board).name
        for ext in (".kicad_pcb", ".kicad_pro", ".kicad_dru"):
            if Path(board).with_suffix(ext).exists():
                shutil.copy(Path(board).with_suffix(ext), root)
        with session([server], copy) as (c, doc, path):
            Path(path).with_suffix(".kicad_plan").write_text(json.dumps(plan))
            assert c.send("kiapi.common.commands.RevertDocument", ld(1, doc))[0] == "AS_OK"
            made = []
            while not made:
                st, why, _, b = c.send(PLAN + "RoutePlan", ld(1, doc) + b"\x18\x06" + varint(32) + varint(1500))
                assert st == "AS_OK", (st, why)
                made = [v.decode() for n, _, v in fields(b) if n == 7]
                assert made or not one(b, 1, 0), "no planes"
            assert c.send("kiapi.common.commands.SaveDocument", ld(1, doc))[0] == "AS_OK"
            zones = [zone_of(tree(Path(path).read_text()), i)[1] for i in made]
            bad = []
            for v in checked(path)["violations"]:
                said = [i["description"] for i in v["items"]]
                if v["severity"] != "error" or v["type"] in SPOT or not any("'plan:" in t for t in said): continue
                if all("'plan:" in t or "Zone '" not in t for t in said): bad.append((v["type"], v["description"], said))
    print(f"{Path(board).stem}: overlapping planes {[round(z, 2) for z in zones]} mm2,", "clear of each other and the rest" if not bad else f"ERRORS {bad[:3]}")
    return len(bad) + (len(zones) != 2) + (zones[0] <= 0)


if __name__ == "__main__":
    if sys.argv[2:3] == ["--verify-only"]:
        if not sys.argv[3:]:
            sys.exit("expected at least one board")
        for board in sys.argv[3:]:
            verify_only(sys.argv[1], board)
        sys.exit(0)
    with ThreadPoolExecutor(3) as pool:
        sys.exit(1 if sum(pool.map(lambda b: compare(sys.argv[1], b) + overlapping(sys.argv[1], b), sys.argv[2:])) else 0)
