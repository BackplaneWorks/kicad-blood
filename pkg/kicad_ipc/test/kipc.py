"""Raw KiCad IPC client: nng REQ0 framing over a unix socket, messages in protobuf text format through protoc."""
import os, socket, struct, subprocess, time

RUNTIME = os.environ.get("KICAD_RUNTIME", os.path.expanduser(
    "~/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4"))
DESC = RUNTIME + "/share/backplane/api.desc"
STATUS = ["AS_UNKNOWN", "AS_OK", "AS_TIMEOUT", "AS_BAD_REQUEST", "AS_NOT_READY", "AS_UNHANDLED",
          "AS_TOKEN_MISMATCH", "AS_BUSY", "AS_UNIMPLEMENTED", "AS_INTERNAL_ERROR"]


def varint(n):
    n &= (1 << 64) - 1
    out = bytearray()
    while n > 127:
        out.append(n & 127 | 128)
        n >>= 7
    out.append(n)
    return bytes(out)


def ld(field, data):
    if isinstance(data, str):
        data = data.encode()
    return varint(field << 3 | 2) + varint(len(data)) + data


def fields(b):
    """[(number, wire type, value)] of one message."""
    i, out = 0, []

    def rd():
        nonlocal i
        n = s = 0
        while True:
            c = b[i]
            i += 1
            n |= (c & 127) << s
            s += 7
            if c < 128:
                return n
    while i < len(b):
        key = rd()
        w = key & 7
        if w == 0:
            v = rd()
        elif w == 2:
            n = rd()
            v = b[i:i + n]
            i += n
        else:
            n = 8 if w == 1 else 4
            v = b[i:i + n]
            i += n
        out.append((key >> 3, w, v))
    return out


def one(b, number, default=b""):
    r = default
    for n, _, v in fields(b):
        if n == number:
            r = v
    return r


def protoc(mode, name, data):
    r = subprocess.run(["protoc", "--descriptor_set_in=" + DESC, "--%s=%s" % (mode, name)],
                       input=data, capture_output=True)
    if r.returncode:
        raise ValueError("%s %s: %s" % (mode, name, r.stderr.decode()))
    return r.stdout


def encode(name, text):
    return protoc("encode", name, text.encode()) if text else b""


def decode(name, data):
    return protoc("decode", name, data).decode()


class Client:
    def __init__(self, path, name="kipc-test", wait=20):
        started = time.monotonic()
        end = started + wait
        while True:
            try:
                self.s = socket.socket(socket.AF_UNIX)
                self.s.connect(path)
                break
            except OSError:
                self.s.close()
                now = time.monotonic()
                if now >= end:
                    raise
                # A full millisecond on the first failed connect masks most
                # of the server's startup. Back off for slower project loads.
                time.sleep(0.00005 if now - started < 0.002 else 0.001)
        self.s.settimeout(120)
        self.name, self.token, self.id = name, "", 0x80000000
        self.s.sendall(b"\0SP\0\0\x30\0\0")
        assert self.take(8) == b"\0SP\0\0\x31\0\0"

    def take(self, n):
        b = bytearray()
        while len(b) < n:
            c = self.s.recv(min(n - len(b), 1 << 20))
            if not c:
                raise EOFError("server closed")
            b += c
        return bytes(b)

    def raw(self, body):
        self.id = 0x80000000 | (self.id + 1) & 0x7fffffff
        self.s.sendall(b"\1" + struct.pack(">QI", len(body) + 4, self.id) + body)
        h = self.take(9)
        assert h[0] == 1
        p = self.take(struct.unpack(">Q", h[1:])[0])
        assert struct.unpack(">I", p[:4])[0] == self.id
        return p[4:]

    def send(self, name, payload=b"", token=None):
        """(status, words, reply type, reply bytes)"""
        head = ld(1, self.token if token is None else token) + ld(2, self.name)
        r = self.raw(ld(1, head) + ld(2, ld(1, "type.googleapis.com/" + name) + ld(2, payload)))
        self.token = one(one(r, 1), 1).decode()
        st, m = one(r, 2), one(r, 3)
        return STATUS[one(st, 1, 0)], one(st, 2).decode(), one(m, 1).decode().split("/")[-1], one(m, 2)

    def call(self, name, text=""):
        """As send, from and to protobuf text."""
        st, words, ty, b = self.send(name, encode(name, text))
        try:
            shown = decode(ty, b) if ty and ty != "google.protobuf.Empty" else ""
        except ValueError:
            shown = repr(b)
        return st, words, ty, shown
