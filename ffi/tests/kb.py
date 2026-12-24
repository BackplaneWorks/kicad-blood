"""Shared ctypes wrapper for the C ABI tests."""
import ctypes as C, json, os, struct, subprocess, tempfile, uuid

CLI = os.environ.get('KICAD_CLI', os.path.expanduser('~/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli'))
U64, SZ, S = C.c_uint64, C.c_size_t, C.c_char_p
SMALL = -5


class Lib:
    def __init__(self, path):
        self.c = C.CDLL(path)

    def sized(self, fn, *args):
        """Ask for the size, then for the bytes."""
        n = U64()
        rc = fn(*args, None, SZ(0), C.byref(n))
        if rc == 1:
            return b''
        assert rc == SMALL, (fn.__name__, rc)
        buf = C.create_string_buffer(n.value)
        rc = fn(*args, buf, SZ(len(buf)), C.byref(n))
        assert rc == 1, (fn.__name__, rc)
        return buf.raw[:n.value]

    def engine(self, op, req):
        a, b = op.encode(), json.dumps(req).encode()
        return json.loads(self.sized(self.c.kb_engine_dispatch, a, SZ(len(a)), b, SZ(len(b))))


class Doc:
    def __init__(self, lib, path):
        self.lib, self.path, self.h = lib, str(path), U64()
        p = self.path.encode()
        rc = lib.c.kb_doc_open(p, SZ(len(p)), C.byref(self.h))
        assert rc == 1, (path, rc)

    def close(self):
        assert self.lib.c.kb_doc_close(self.h) == 1

    def text(self):
        return self.lib.sized(self.lib.c.kb_doc_serialize, self.h).decode()

    def op(self, op, **req):
        a, b = op.encode(), json.dumps(dict(req, path=self.path)).encode()
        return json.loads(self.lib.sized(self.lib.c.kb_doc_engine_dispatch, self.h, a, SZ(len(a)), b, SZ(len(b))))

    def scene(self, fmt, since=2**64 - 1):
        return self.lib.sized(self.lib.c.kb_scene_export, self.h, C.c_uint32(fmt), U64(since))

    def begin(self, actor='', label='test'):
        tx, a, l = U64(), actor.encode(), label.encode()
        assert self.lib.c.kb_tx_begin(self.h, a, SZ(len(a)), l, SZ(len(l)), C.byref(tx)) == 1
        return tx

    def put(self, tx, uid, sexpr):
        t = sexpr.encode()
        assert self.lib.c.kb_tx_put(self.h, tx, *ids(uid), t, SZ(len(t))) == 1

    def delete(self, tx, uid):
        assert self.lib.c.kb_tx_delete(self.h, tx, *ids(uid)) == 1

    def commit(self, tx):
        rev = U64()
        rc = self.lib.c.kb_tx_commit(self.h, tx, C.byref(rev))
        assert rc == 1, ('commit', rc)
        return rev.value

    def undo(self, actor=''):
        a = actor.encode()
        return self.lib.c.kb_undo(self.h, a, SZ(len(a)))

    def apply(self, edits, actor='', label='test'):
        tx = self.begin(actor, label)
        for e in edits:
            self.put(tx, e['uuid'], e['sexpr']) if e['sexpr'] else self.delete(tx, e['uuid'])
        return self.commit(tx)


def ids(uid):
    n = uuid.UUID(uid).int
    return U64(n >> 64), U64(n & (2**64 - 1))
