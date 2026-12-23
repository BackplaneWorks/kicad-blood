"""One board, open in the host through the C ABI and served over IPC: a person
and agents edit the same document. Usage: ipc.py LIB KICAD_CLI BOARD"""
import ctypes as c, json, re, statistics, subprocess, sys, tempfile, threading, time, uuid
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "pkg/kicad_ipc/test"))
from kipc import Client, ld, one

lib, cli, source = c.CDLL(str(Path(sys.argv[1]).resolve())), sys.argv[2], Path(sys.argv[3])
U, Z = c.c_uint64, c.c_size_t
OK, HANDLE, SMALL, CLAIMED = 1, -1, -5, -14
V2 = "kiapi.backplane.v2."

class Info(c.Structure):
    _fields_ = [("kind", c.c_uint32), ("dirty", c.c_uint32), ("version", c.c_int64)] + [(n, U) for n in
        ("revision", "items", "prims", "points", "strings", "layers", "undo", "redo", "pending")] + [(n, c.c_int64) for n in ("x0", "y0", "x1", "y1")]
class Pair(c.Structure): _fields_ = [("hi", U), ("lo", U)]

header = (Path(__file__).resolve().parents[1] / "kicad_blood.h").read_text()
BUSY = int(re.search(r"KB_E_BUSY \((-\d+)\)", header)[1])

def s(text):
    raw = text if isinstance(text, bytes) else text.encode()
    return raw, Z(len(raw))

def pair(text):
    n = uuid.UUID(text).int
    return Pair(n >> 64, n & (1 << 64) - 1)

def patient(call):
    """Another thread has the document for a moment."""
    while (rc := call()) == BUSY: time.sleep(0.0002)
    return rc

class Agent(Client):
    """The IPC test client, with the C ABI in place of a socket."""
    def __init__(self, server, name):
        self.server, self.name, self.token, self.waits = server, name, "", 0

    def once(self, body, waited=0):
        reply, size, retry, n = U(), U(), U(), U()
        rc = patient(lambda: lib.kb_ipc_dispatch(self.server, *s(body), U(waited), c.byref(reply), c.byref(size), c.byref(retry)))
        assert rc == OK, rc
        if retry.value: return None, retry.value
        assert patient(lambda: lib.kb_ipc_reply(self.server, reply, None, Z(0), c.byref(n))) == SMALL and n.value == size.value
        buf = c.create_string_buffer(size.value)
        assert patient(lambda: lib.kb_ipc_reply(self.server, reply, buf, Z(size.value), c.byref(n))) == OK
        return buf.raw, 0

    def raw(self, body):
        got, retry = self.once(body)
        assert not retry
        return got

    def ask(self, rpc, want="AS_OK", **a):
        st, words, _, b = self.send(V2 + rpc, ld(1, json.dumps(a)))
        assert st == want, (rpc, st, words)
        return json.loads(one(b, 1)) if st == "AS_OK" else words

def info(doc):
    i = Info()
    assert patient(lambda: lib.kb_doc_info(doc, c.byref(i))) == OK
    return i

def text(doc):
    n = U()
    assert patient(lambda: lib.kb_doc_serialize(doc, None, Z(0), c.byref(n))) == SMALL
    buf = c.create_string_buffer(n.value)
    assert lib.kb_doc_serialize(doc, buf, n, c.byref(n)) == OK
    return buf.raw

def put(doc, actor, uid, sexpr):
    t, rev, p = U(), U(), pair(uid)
    assert patient(lambda: lib.kb_tx_begin(doc, *s(actor), *s("host edit"), c.byref(t))) == OK
    assert patient(lambda: lib.kb_tx_put(doc, t, U(p.hi), U(p.lo), *s(sexpr))) == OK
    return patient(lambda: lib.kb_tx_commit(doc, t, c.byref(rev)))

def changes(doc, since):
    n, buf = U(), c.create_string_buffer(1 << 20)
    assert patient(lambda: lib.kb_changes(doc, U(since), c.c_uint32(0), buf, Z(1 << 20), c.byref(n))) == OK
    return json.loads(buf.raw[:n.value])

with tempfile.TemporaryDirectory() as tmp:
    path = Path(tmp) / source.name
    path.write_bytes(source.read_bytes())
    doc, server = U(), U()
    assert lib.kb_doc_open(*s(str(path)), c.byref(doc)) == OK
    start, count = text(doc), info(doc).items
    net = re.search(rb'^\t\(segment\n.*?(\(net [^\n]*\))\n.*?^\t\)', start, re.M | re.S)[1].decode()
    track = lambda uid, y, w=0.2: f'(segment (start 500 {y}) (end 510 {y}) (width {w}) (layer "F.Cu") {net} (uuid "{uid}"))'
    new = lambda: str(uuid.uuid4())

    assert lib.kb_ipc_new(*s("gui"), c.byref(server)) == OK
    t = time.perf_counter()
    assert lib.kb_ipc_attach(server, doc, *s(str(path))) == OK
    attach_ms = (time.perf_counter() - t) * 1e3
    a, b, gui = Agent(server, "agent:a"), Agent(server, "agent:b"), Agent(server, "gui")

    # An agent's commit is in the open board at once, with its name on it.
    first = new()
    r = a.ask("AtomicCommit", base_seq=0, description="route", edits=[{"id": first, "sexpr": track(first, 500)}])
    assert r["status"] == "OK" and r["seq"] == 1
    i = info(doc)
    assert (i.items, i.revision, i.dirty) == (count + 1, 1, 1)
    log = changes(doc, 0)["changes"]
    assert [x["actor"] for x in log] == ["agent:a"] and log[0]["created"] == [first] and log[0]["bounds"]
    # The person's edit is in the agents' document at once.
    second = new()
    assert put(doc, "", second, track(second, 501)) == OK
    got = b.ask("GetItem", uuids=[second])
    assert got["seq"] == 2 and "501" in got["items"][0]["sexpr"]
    assert [e["seq"] for e in b.ask("SubscribeEvents", since_seq=0)["events"]] == [1, 2]

    # Claims made on either side bind the other.
    token, p = U(), pair(second)
    assert lib.kb_claim(doc, *s(""), c.c_uint32(1), c.byref(p), Z(1), None, Z(0), U(60000), c.byref(token)) == OK
    assert [(x["human"], x["uuids"]) for x in a.ask("ListClaims")["claims"]] == [(True, [second])]
    r = a.ask("AtomicCommit", base_seq=2, edits=[{"id": second, "sexpr": track(second, 501, 0.3)}])
    assert r["status"] != "OK" and r["seq"] == 2, r
    assert lib.kb_claim_release(doc, *s(""), token) == OK
    assert a.ask("ClaimItems", uuids=[first])["status"] == "ok"
    assert put(doc, "agent:host", first, track(first, 500, 0.4)) == CLAIMED
    p = pair(first)
    assert lib.kb_claim(doc, *s(""), c.c_uint32(1), c.byref(p), Z(1), None, Z(0), U(60000), c.byref(token)) == OK
    assert b"preempted" in a.send("kiapi.backplane.coedit.GetNotices", b"\x10\x01")[3]
    assert lib.kb_claim_release(doc, *s(""), token) == OK

    # A waiting subscriber hears of the person's edit.
    body = ld(1, ld(2, "agent:b")) + ld(2, ld(1, "type.googleapis.com/" + V2 + "SubscribeEvents") + ld(2, ld(1, json.dumps({"since_seq": 2, "wait_ms": 5000}))))
    none, retry = b.once(body)
    assert none is None and 0 < retry <= 5000
    third = new()
    assert put(doc, "", third, track(third, 502)) == OK
    got, retry = b.once(body, waited=10)
    assert not retry and third.encode() in got

    # Undo goes by actor, whichever side asks.
    assert gui.ask("UndoActor")["status"] == "OK" and info(doc).items == count + 2
    assert lib.kb_undo(doc, *s("agent:a")) == OK and info(doc).items == count + 1
    assert lib.kb_undo(doc, *s("")) == OK and text(doc) == start

    # Either side saves, and the other neither calls it modified nor refuses.
    fourth = new()
    seq = info(doc).revision
    assert a.ask("AtomicCommit", base_seq=seq, edits=[{"id": fourth, "sexpr": track(fourth, 503)}])["status"] == "OK"
    save = ld(1, b"\x08\x03" + ld(4, path.name))
    r = a.send("kiapi.common.commands.SaveDocument", save)
    assert r[0] == "AS_OK" and info(doc).dirty == 0 and path.read_bytes() == text(doc), r
    assert put(doc, "", second, track(second, 504)) == OK
    time.sleep(0.02)
    assert lib.kb_doc_save(doc, *s(str(path))) == OK and info(doc).dirty == 0
    assert a.ask("AtomicCommit", base_seq=info(doc).revision, edits=[{"id": first, "sexpr": track(first, 505)}])["status"] == "OK"
    assert info(doc).dirty == 1
    r = a.send("kiapi.common.commands.SaveDocument", save)
    assert r[0] == "AS_OK" and info(doc).dirty == 0, r

    # No client can take the document away, the person's included.
    held = text(doc)
    for who in (a, gui):
        for kind, payload in (("common.commands.CloseDocument", save), ("common.commands.CloseAllDocuments", b""), ("common.commands.RevertDocument", save),
                              ("backplane.Shutdown", b""), ("common.commands.OpenDocument", b"\x08\x03" + ld(2, str(path)))):
            r = who.send("kiapi." + kind, payload)
            assert r[0] == "AS_BUSY", (kind, r)
    assert text(doc) == held

    # Four agents on their own threads while the person edits and redraws.
    base, before, rounds, failed = info(doc).revision, info(doc).items, 25, []
    def work(k):
        try:
            me = Agent(server, f"agent:{k}")
            for n in range(rounds):
                uid = new()
                r = me.ask("AtomicCommit", base_seq=base, edits=[{"id": uid, "sexpr": track(uid, 600 + k * 100 + n)}])
                assert r["status"] == "OK", r
        except BaseException as e: failed.append(e)
    crew = [threading.Thread(target=work, args=(k,)) for k in range(4)]
    for x in crew: x.start()
    for n in range(rounds):
        uid = new()
        assert put(doc, "", uid, track(uid, 550 + n)) == OK
        info(doc)
    for x in crew: x.join()
    assert not failed, failed[0]
    assert info(doc).items == before + 5 * rounds and info(doc).revision == base + 5 * rounds
    log = changes(doc, base)["changes"]
    assert {w: sum(x["actor"] == w for x in log) for w in ("", "agent:0", "agent:3")} == {"": rounds, "agent:0": rounds, "agent:3": rounds}
    assert lib.kb_doc_save(doc, *s(str(path))) == OK
    subprocess.run([cli, "pcb", "export", "pos", "-o", Path(tmp) / "pos", path], check=True, capture_output=True)
    for who in ["", *(f"agent:{k}" for k in range(4))]:
        for _ in range(rounds): assert lib.kb_undo(doc, *s(who)) == OK
    assert text(doc) == held

    # A route preview runs without the document, so it cannot lock the person out.
    seq = info(doc).revision
    a.send(V2 + "RunInteractiveRoute", ld(1, "{}"))
    assert info(doc).revision == seq and [e["seq"] for e in b.ask("SubscribeEvents", since_seq=seq - 1)["events"]] == [seq]

    ping = ld(1, ld(2, "agent:a")) + ld(2, ld(1, "type.googleapis.com/kiapi.common.commands.Ping"))
    took = []
    for _ in range(200):
        t = time.perf_counter(); a.once(ping); took.append((time.perf_counter() - t) * 1e3)
    # A closed document leaves the server; the server goes on.
    assert lib.kb_doc_close(doc) == OK
    assert a.ask("ListDocuments") in ([], {"documents": []})
    assert lib.kb_ipc_detach(server, doc) != OK and lib.kb_ipc_close(server) == OK and lib.kb_ipc_close(server) == HANDLE
    print(f"{source.name}: person and agents share one document over C ABI and IPC; attach {attach_ms:.1f} ms, request {statistics.median(took):.3f} ms")
