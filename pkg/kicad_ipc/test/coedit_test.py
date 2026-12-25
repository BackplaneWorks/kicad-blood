"""One person and several agents edit the same real board and schematic through the socket at the same time, then
KiCad opens what was saved.

usage: python3 coedit_test.py SERVER_BINARY PROJECT.kicad_pcb"""
from decimal import Decimal
import json, os, re, shutil, subprocess, sys, tempfile, threading, time
from kipc import *

V2 = "kiapi.backplane.v2."
CLI = RUNTIME + "/bin/kicad-cli"
checks = 0
IDS_DEFERRED = 100


def ok(what, cond, shown=""):
    global checks
    checks += 1
    if not cond:
        raise SystemExit("FAILED: %s %s" % (what, shown))


class Actor(Client):
    def ask(self, rpc, want="AS_OK", **a):
        st, words, ty, b = self.send(V2 + rpc, ld(1, json.dumps(a)))
        ok(rpc, st == want, (st, words))
        return json.loads(one(b, 1)) if st == "AS_OK" else words

    def notices(self):
        st, _, _, b = self.send("kiapi.backplane.coedit.GetNotices", b"\x10\x01")
        ok("GetNotices", st == "AS_OK", st)
        return [{n: v.decode() for n, w, v in fields(m) if w == 2} for n, _, m in fields(b) if n == 1]


def start(server, root, tag, *args):
    sock = os.path.join(root, tag + ".sock")
    p = subprocess.Popen([server, "--socket", sock, *args], stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    return p, sock


def width(sexpr, nm):
    return re.sub(r"\(width [^)]*\)", "(width %g)" % (nm / 1e6), sexpr, count=1)


def fresh(n):
    return "%08x-2222-4222-8222-222222222222" % n


def segment(like, n, y):
    net = re.search(r'\(net "(?:[^"\\]|\\.)*"\)', like).group(0)
    return '(segment (start 500 %d) (end 510 %d) (width 0.2) (layer "F.Cu") %s (uuid "%s"))' % (y, y, net, fresh(n))


def stop(p, c):
    try:
        c.send("kiapi.backplane.Shutdown")
    except (EOFError, OSError):
        pass
    ok("clean exit", p.wait(20) == 0, p.stderr.read())


def board(server, root, path):
    p, sock = start(server, root, "pcb", "--parent-pid", str(os.getpid()), "--human-client", "gui", path)
    human, a, b = Actor(sock, "gui"), Actor(sock, "agent:a"), Actor(sock, "agent:b")
    segs = a.ask("ListItems", kinds=["segment"], sexpr=True)
    seq, segs = segs["seq"], segs["items"]
    ok("tracks to edit", len(segs) >= 40, len(segs))
    change = lambda i, nm: {"id": segs[i]["id"], "sexpr": width(segs[i]["sexpr"], nm)}
    text = lambda i: a.ask("GetItem", uuids=[segs[i]["id"]])["items"][0]["sexpr"]

    a.ask("PcbRunDrc", want="AS_BAD_REQUEST", text="ignored")
    full = a.ask("PcbRunDrc")
    ok("board DRC", full["ok"], full)
    known = {row["key"]: row["rev"] for row in full["violations"]}
    delta = b.ask("StreamIncrementalDrc", known=known)
    ok("unchanged board DRC", not delta["changed"] and not delta["removed"], delta)

    # Edits made from the same revision to different tracks all go in.
    r = a.ask("AtomicCommit", base_seq=seq, edits=[change(0, 211000)], description="a widens")
    ok("first commit", r["status"] == "OK" and r["seq"] == seq + 1, r)
    r = b.ask("AtomicCommit", base_seq=seq, edits=[{"id": fresh(1), "sexpr": segment(segs[0]["sexpr"], 1, 500)}])
    ok("disjoint commit rebases", r["status"] == "OK" and r["seq"] == seq + 2, r)
    delta = a.ask("StreamIncrementalDrc", known=known)
    current = b.ask("PcbRunDrc")
    for key in delta["removed"]:
        del known[key]
    known.update((row["key"], row["rev"]) for row in delta["changed"])
    ok("unsaved board DRC sees the added track", any(fresh(1) in row["uuids"] for row in current["violations"]))
    ok("incremental matches full DRC", known == {row["key"]: row["rev"] for row in current["violations"]})
    ev = a.ask("SubscribeEvents", since_seq=seq, max_events=10)["events"]
    ok("events", [e["actor"] for e in ev] == ["agent:a", "agent:b"] and ev[1]["rebased"] and ev[1]["created"] == [fresh(1)], ev)
    ok("event nets", ev[1]["touched_nets"] and ev[1]["dirty_bbox"], ev[1])

    # The same track from an old revision is a conflict, and nothing of it lands.
    r = b.ask("AtomicCommit", base_seq=seq, edits=[change(5, 222000), change(0, 222000)])
    k = r["conflict"]
    ok("merge conflict", r["status"] == "STALE" and k["code"] == "MERGE_CONFLICT", r)
    ok("conflict names the other", k["conflicting_actor"] == "agent:a" and k["conflicting_uuids"] == [segs[0]["id"]], k)
    ok("all or nothing", text(5) == segs[5]["sexpr"])

    # Claims: overlap fails with the owner's name, the owner still edits, the person takes over.
    now = r["seq"]
    g = a.ask("ClaimItems", uuids=[segs[1]["id"]], ttl_ms=60000)
    ok("claim", g["status"] == "ok" and g["token"], g)
    g2 = b.ask("ClaimItems", uuids=[segs[1]["id"]])
    ok("claim conflict", g2["status"] == "conflict" and g2["conflict"]["conflicting_actor"] == "agent:a" and g2["token"] == 0, g2)
    r = b.ask("AtomicCommit", base_seq=now, edits=[change(1, 233000)])
    ok("foreign claim blocks", r["conflict"]["code"] == "LEASE_CONFLICT" and r["conflict"]["conflicting_actor"] == "agent:a", r)
    ok("not another's to release", not b.ask("ReleaseClaim", token=g["token"])["ok"])
    ok("heartbeat", a.ask("HeartbeatClaim", token=g["token"], ttl_ms=60000)["ok"])
    ok("listed", [c["token"] for c in b.ask("ListClaims")["claims"]] == [g["token"]])
    r = human.ask("UpdatePresence", selected_uuids=[segs[1]["id"]], active_layer="F.Cu", cursor_nm={"x": 1, "y": 2})
    ok("the person takes over", r["preempted_tokens"] == [g["token"]], r)
    n = a.notices()
    ok("the agent is told", any(x.get(1) == "preempted" for x in n), n)
    ok("told once", not any(x.get(1) == "preempted" for x in a.notices()))
    r = a.ask("AtomicCommit", base_seq=now, edits=[change(1, 234000)])
    ok("the person's selection holds", r["status"] == "BUSY", r)
    ok("presence", any(x["is_human"] and x["cursor_nm"] == {"x": 1, "y": 2} for x in b.ask("GetPresence")["actors"]))
    human.ask("UpdatePresence", selected_uuids=[])
    r = a.ask("AtomicCommit", base_seq=now, edits=[change(1, 234000)])
    ok("free again", r["status"] == "OK", r)

    # Areas: a claim on one place leaves the rest open.
    g = a.ask("ClaimRegion", bbox_nm={"x1": 499000000, "y1": 599000000, "x2": 511000000, "y2": 601000000}, layers=["F.Cu"])
    r = b.ask("AtomicCommit", base_seq=r["seq"], edits=[{"id": fresh(2), "sexpr": segment(segs[0]["sexpr"], 2, 600)}])
    ok("area claim blocks", r["status"] == "BUSY" and r["conflict"]["conflicting_bbox_nm"], r)
    r = b.ask("AtomicCommit", base_seq=r["seq"], edits=[{"id": fresh(2), "sexpr": segment(segs[0]["sexpr"], 2, 610)}])
    ok("elsewhere is open", r["status"] == "OK", r)

    # Routing keeps out of the claim or refuses; it lands as one undoable change.
    names = re.search(r'\(net "((?:[^"\\]|\\.)*)"\)', segs[0]["sexpr"]).group(1)
    t = {"net": 1, "width": 150000, "layers": 1, "clearance": 150000}
    leg = lambda y: {"op": "route.batch", "world": [], "ids": [fresh(i) for i in range(16, 17)], "names": [{"net": 1, "name": names}],
                     "layers": [{"mask": 1, "name": "F.Cu"}], "drill": 300000,
                     "connections": [{"start": {"x": 500000000, "y": y}, "finish": {"x": 505000000, "y": y}, "trace": t, "offset": {"x": 0, "y": 0}}]}
    q = b.ask("RunSketchRoute", **{k: leg(650000000)[k] for k in ("world", "connections")})
    ok("route preview", q["status"] == "done" and q["progress"] and q["result"], q)
    q = b.ask("CommitRoute", base_seq=r["seq"], input=leg(600000000))
    ok("route into a claim", q["status"] != "OK" and q["seq"] == r["seq"], q)
    q = b.ask("CommitRoute", base_seq=r["seq"], input=leg(650000000))
    ok("off-board route fails DRC", q["status"] == "DRC_ERROR" and q["seq"] == r["seq"] and q["issues"], q)
    ok("failed route stays out of the document", b.ask("GetItem", uuids=[fresh(16)])["missing"] == [fresh(16)])

    # Reconnect a real straight track. Avoid the tracks edited elsewhere in this test.
    source = next(seg for seg in segs[40:] if '(layer "F.Cu")' in seg["sexpr"]
                  and '(net "' in seg["sexpr"] and '(locked yes)' not in seg["sexpr"])
    raw = source["sexpr"]
    nm = lambda value: int(Decimal(value) * 1000000)
    def endpoint(key):
        x, y = re.search(r'\(' + key + r' ([-.\d]+) ([-.\d]+)\)', raw).groups()
        return {"x": nm(x), "y": nm(y)}
    reconnect = leg(0)
    reconnect["names"][0]["name"] = json.loads(re.search(r'\(net ("(?:[^"\\]|\\.)*")\)', raw).group(1))
    connection = reconnect["connections"][0]
    connection.update(start=endpoint("start"), finish=endpoint("end"))
    connection["trace"]["width"] = nm(re.search(r'\(width ([.\d]+)\)', raw).group(1))
    gap = b.ask("AtomicCommit", base_seq=r["seq"], edits=[{"id": source["id"], "delete": True}])
    ok("open gap", gap["status"] == "OK", gap)
    q = b.ask("CommitRoute", base_seq=gap["seq"], input=reconnect)
    ok("route commits", q["status"] == "OK" and q["touched_uuids"] == [fresh(16)], q)
    u = b.ask("UndoActor")
    ok("route undone", u["status"] == "OK" and b.ask("GetItem", uuids=[fresh(16)])["missing"] == [fresh(16)], u)
    ok("route redone", b.ask("RedoActor")["status"] == "OK")
    a.ask("ReleaseClaim", token=g["token"])

    # Undo is each actor's own, and what another built on stays.
    seq = a.ask("ListDocuments")["documents"][0]["seq"]
    ok("a edits", a.ask("AtomicCommit", base_seq=seq, edits=[change(10, 241000)])["status"] == "OK")
    ok("b edits", b.ask("AtomicCommit", base_seq=seq, edits=[change(11, 242000)])["status"] == "OK")
    u = a.ask("UndoActor")
    ok("own undo", u["status"] == "OK" and text(10) == segs[10]["sexpr"] and "0.242" in text(11), u)
    ok("own redo", a.ask("RedoActor")["status"] == "OK" and "0.241" in text(10))
    s = a.ask("ListDocuments")["documents"][0]["seq"]
    ok("b builds on a", b.ask("AtomicCommit", base_seq=s, edits=[change(10, 243000)])["status"] == "OK")
    u = a.ask("UndoActor")
    ok("dependent edit kept", u["status"] == "DEPENDENCY" and u["conflict"]["conflicting_actor"] == "agent:b" and "0.243" in text(10), u)

    # The person's hold defers an agent's edit; it lands when they let go.
    human.ask("SetHolds", uuids=[segs[12]["id"]])
    ok("agents cannot hold for the person", "person" in a.ask("SetHolds", want="AS_BAD_REQUEST", uuids=[]))
    s = a.ask("ListDocuments")["documents"][0]["seq"]
    r = a.ask("AtomicCommit", base_seq=s, edits=[change(12, 251000)])
    ok("an atomic commit cannot half wait", r["status"] == "BUSY" and r["conflict"]["conflicting_uuids"] == [segs[12]["id"]], r)
    # Held and claimed by another: refused whole, the free item stays too.
    pair = ld(1, ld(1, b"\x08\x03")) + ld(2, ld(1, segs[15]["id"])) + ld(2, ld(1, segs[12]["id"]))
    g = b.ask("ClaimItems", uuids=[segs[12]["id"]])
    st = a.send("kiapi.common.commands.DeleteItems", pair)[0]
    ok("refused whole", st == "AS_BUSY" and b.ask("GetItem", uuids=[segs[15]["id"]])["items"], st)
    b.ask("ReleaseClaim", token=g["token"])
    a.notices()
    st, words, _, x = a.send("kiapi.common.commands.DeleteItems", ld(1, ld(1, b"\x08\x03")) + ld(2, ld(1, segs[12]["id"])))
    ok("a v1 delete waits", st == "AS_OK" and one(one(x, 3), 2) == IDS_DEFERRED, (st, words, x))
    ok("not yet", b.ask("GetItem", uuids=[segs[12]["id"]])["items"])
    human.ask("SetHolds", uuids=[])
    ok("landed", b.ask("GetItem", uuids=[segs[12]["id"]])["missing"])
    n = [x[1] for x in a.notices()]
    ok("told so", n[0] == "deferred" and len(n) == 2, n)

    # A waiting subscriber is answered by the change, not by its deadline.
    s = a.ask("ListDocuments")["documents"][0]["seq"]
    got = []
    w = Actor(sock, "agent:watch")
    th = threading.Thread(target=lambda: got.append((w.ask("SubscribeEvents", since_seq=s, wait_ms=10000), time.time())))
    th.start()
    time.sleep(0.2)
    ok("still waiting", not got)
    a.ask("AtomicCommit", base_seq=s, edits=[change(13, 252000)])
    landed = time.time()
    th.join(15)
    ok("woken", got and len(got[0][0]["events"]) == 1 and got[0][1] - landed < 0.5, got)
    t0 = time.time()
    e = w.ask("SubscribeEvents", since_seq=s + 1, wait_ms=300)
    ok("deadline", not e["events"] and 0.25 < time.time() - t0 < 2, time.time() - t0)

    # Checkpoint, and refusals.
    ok("checkpoint", a.ask("CreateCheckpoint", name="c")["ok"])
    before = text(14)
    s = a.ask("ListDocuments")["documents"][0]["seq"]
    s = a.ask("AtomicCommit", base_seq=s, edits=[change(14, 261000)])["seq"]
    g = b.ask("ClaimItems", uuids=[segs[20]["id"]])
    a.ask("RestoreCheckpoint", want="AS_BUSY", name="c", base_seq=s)
    b.ask("ReleaseClaim", token=g["token"])
    r = a.ask("RestoreCheckpoint", name="c", base_seq=s)
    ok("restored", r["status"] == "OK" and text(14) == before, r)
    a.ask("AtomicCommit", want="AS_BAD_REQUEST", base_seq=s, edits=[{"id": fresh(9), "sexpr": "(layers)"}])
    a.ask("AtomicCommit", want="AS_BAD_REQUEST", base_seq=s, actor_id="agent:b", edits=[change(0, 1)])
    a.ask("ClaimItems", want="AS_BAD_REQUEST", uuids=[], is_human=True)
    st = a.send(V2 + "AtomicCommit", ld(1, "{nope"))[0]
    ok("bad JSON", st == "AS_BAD_REQUEST", st)
    st = a.send(V2 + "NoSuchCommand", ld(1, "{}"))[0]
    ok("unknown command", st == "AS_UNHANDLED", st)

    # Queries see committed work.
    h = a.ask("SpatialBBoxQuery", box_nm={"x1": 499000000, "y1": 609000000, "x2": 511000000, "y2": 611000000})
    ok("box query", [x["uuid"] for x in h["hits"]] == [fresh(2)] and h["hits"][0]["kind"] == "track", h)
    h = a.ask("SpatialNearest", point_nm={"x": 505000000, "y": 612000000}, kinds=["track"])
    ok("nearest", h["hit"]["uuid"] == fresh(2) and abs(h["dist_nm"] - 1900000) < 2, h)
    h = a.ask("SpatialWithinClearance", target_box_nm={"x1": 505000000, "y1": 612000000, "x2": 506000000, "y2": 613000000}, clearance_nm=1000000)
    ok("too far", not h["hits"], h)

    # Six agents at once, each on its own tracks from one stale revision: nobody waits, nothing is lost.
    s = a.ask("ListDocuments")["documents"][0]["seq"]
    bad = []

    def work(n):
        try:
            c = Actor(sock, "agent:%d" % n)
            for i in range(5):
                k = 100 + n * 10 + i
                r = c.ask("AtomicCommit", base_seq=s, edits=[{"id": fresh(k), "sexpr": segment(segs[0]["sexpr"], k, 700 + n * 20 + i * 2)}])
                if r["status"] != "OK":
                    bad.append(r)
        except BaseException as e:
            bad.append(e)
    ts = [threading.Thread(target=work, args=(n,)) for n in range(6)]
    t0 = time.time()
    [t.start() for t in ts]
    [t.join(60) for t in ts]
    took = time.time() - t0
    ok("six agents", not bad, bad[:2])
    ok("every edit counted", a.ask("ListDocuments")["documents"][0]["seq"] == s + 30)
    ids = [fresh(100 + n * 10 + i) for n in range(6) for i in range(5)]
    ok("none lost", not a.ask("GetItem", uuids=ids)["missing"])

    files = {}
    for f in ("gerbers", "drill", "pos", "bom", "dxf", "svg", "pdf", "step"):
        files[f] = a.ask("Export", format=f)["files"]
        ok("export " + f, files[f] and all(x["contents"] for x in files[f]), f)
    ok("exports hold the edit", any("X500000000Y-610000000" in x["contents"] for x in files["gerbers"]))
    dxf = a.ask("Export", format="dxf", layers=["F.Cu", "Edge.Cuts"])["files"][0]["contents"]
    ok("stackup of the unsaved board", a.ask("QueryStackupImpedance"))

    st, words, *_ = a.send("kiapi.common.commands.SaveDocument", ld(1, b"\x08\x03"))
    ok("save", st == "AS_OK", (st, words))
    stop(p, a)
    saved = open(path).read()
    ok("all saved", all(i in saved for i in ids) and "0.242" in saved)
    out = os.path.join(root, "saved.dxf")
    r = subprocess.run([CLI, "pcb", "export", "dxf", "--mode-single", "--output-units", "mm", "-l", "F.Cu,Edge.Cuts", "-o", out, path], capture_output=True, text=True)
    ok("live DXF is KiCad's of the saved board", r.returncode == 0 and open(out).read() == dxf, r.stderr)
    r = subprocess.run([CLI, "pcb", "export", "pos", path, "-o", os.path.join(root, "pos.csv")], capture_output=True, text=True)
    ok("KiCad opens the board", r.returncode == 0, r.stderr)
    r = subprocess.run([CLI, "pcb", "upgrade", "--force", path], capture_output=True, text=True)
    kept = open(path).read()
    ok("KiCad keeps every edit", r.returncode == 0 and all(i in kept for i in ids + [fresh(16)]), r.stderr)
    print("  board: 30 commits from 6 agents in %.0f ms" % (took * 1000))


def sheet(server, root, path):
    p, sock = start(server, root, "sch", "--parent-pid", str(os.getpid()), path)
    a, b = Actor(sock, "agent:a"), Actor(sock, "agent:b")
    seq = a.ask("ListItems")["seq"]
    label = '(%s "V2TEST" %s(at 25.4 25.4 0) (effects (font (size 1.27 1.27))) (uuid "%s"))'
    a.ask("AtomicCommit", want="AS_BAD_REQUEST", base_seq=seq, edits=[{"id": fresh(1), "sexpr": label % ("global_label", "(shape input) ", fresh(1))}])
    r = a.ask("AtomicCommit", base_seq=seq, edits=[{"id": fresh(1), "sexpr": label % ("label", "", fresh(1))}])
    ok("local label", r["status"] == "OK", r)
    r = b.ask("AtomicCommit", base_seq=seq, edits=[{"id": fresh(2), "sexpr": '(wire (pts (xy 25.4 25.4) (xy 38.1 25.4)) (stroke (width 0) (type default)) (uuid "%s"))' % fresh(2)}])
    ok("wire beside it", r["status"] == "OK", r)
    r = b.ask("SchRunErc")
    ok("ERC sees unsaved work", "V2TEST" in json.dumps(r), str(r)[:300])
    r = b.ask("SchExportNetlist")
    # The new net has no pins, so a netlist leaves it out.
    ok("netlist beside unsaved work", r["netlist"].startswith("(export"), str(r)[:300])
    for q in ("SchGetHierarchy", "SchQueryConnectivity"):
        ok(q + " with unsaved work", a.ask(q))
    for f in ("bom", "svg", "pdf"):
        ok("export " + f, a.ask("Export", format=f)["files"][0]["contents"])
    st, words, *_ = a.send("kiapi.common.commands.SaveDocument", ld(1, b"\x08\x01"))
    ok("save", st == "AS_OK", (st, words))
    for q in ("SchGetHierarchy", "SchQueryConnectivity", "SchExportNetlist"):
        ok(q, a.ask(q))
    stop(p, a)
    out = os.path.join(root, "n.net")
    r = subprocess.run([CLI, "sch", "export", "netlist", path, "-o", out], capture_output=True, text=True)
    ok("KiCad opens the schematic", r.returncode == 0, r.stderr)
    ok("both edits saved", all(fresh(n) in open(path).read() for n in (1, 2)))


def lifecycle(server, root, path):
    times, controls = [], []
    # Include exec, socket creation, REQ0 negotiation and a complete Ping.
    # The independent control is diagnostic only and never subtracted.
    for i in range(101):
        t0 = time.perf_counter_ns()
        subprocess.run(["/usr/bin/true"], check=True)
        controls.append((time.perf_counter_ns() - t0) / 1e6)
        t0 = time.perf_counter_ns()
        p, sock = start(server, root, "t%d" % i)
        c = Client(sock, "timer")
        ok("ping", c.send("kiapi.common.commands.Ping")[0] == "AS_OK")
        times.append((time.perf_counter_ns() - t0) / 1e6)
        if i == 0:
            q = subprocess.run([server, "--socket", sock], capture_output=True, text=True)
            ok("a live socket is refused", q.returncode == 2 and "another server" in q.stderr, q.stderr)
        stop(p, c)
        c.s.close()
        p.stderr.close()
        ok("socket removed", not os.path.exists(sock))
    times.sort()
    controls.sort()
    print("  start to first answer: median %.3f ms, p95 %.3f ms, max %.3f ms of 101"
          % (times[50], times[95], times[-1]))
    print("  process control: median %.3f ms, p95 %.3f ms, max %.3f ms"
          % (controls[50], controls[95], controls[-1]))
    ok("median start to first answer under 2 ms", times[50] < 2, times[50])
    t0 = time.time()
    p, sock = start(server, root, "idle", "--idle-exit", "1")
    ok("idle exit", p.wait(10) == 0 and time.time() - t0 > 0.9)
    gone = subprocess.Popen(["true"])
    gone.wait()
    p, sock = start(server, root, "orphan", "--parent-pid", str(gone.pid))
    ok("ends with its parent", p.wait(10) == 0)
    import socket as so
    left = os.path.join(root, "left.sock")
    s = so.socket(so.AF_UNIX)
    s.bind(left)
    s.close()
    p = subprocess.Popen([server, "--socket", left], stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    time.sleep(0.1)
    c = Client(left, "x")
    ok("a dead socket is replaced", c.send("kiapi.common.commands.Ping")[0] == "AS_OK")
    stop(p, c)


def main(server, pcb):
    with tempfile.TemporaryDirectory(prefix="ipcc") as root:
        folder, stem = os.path.split(pcb[:-len(".kicad_pcb")])
        for f in os.listdir(folder):
            if f.endswith((".kicad_pcb", ".kicad_sch", ".kicad_pro", ".kicad_dru")):
                shutil.copy(os.path.join(folder, f), root)
        lifecycle(server, root, None)
        board(server, root, os.path.join(root, stem + ".kicad_pcb"))
        sheet(server, root, os.path.join(root, stem + ".kicad_sch"))
    print("%d co-editing checks passed" % checks)


main(os.path.abspath(sys.argv[1]), sys.argv[2])
