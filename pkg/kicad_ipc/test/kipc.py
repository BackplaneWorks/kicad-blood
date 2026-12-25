"""Raw KiCad IPC client: nng REQ0 framing over a unix socket (or Windows named pipe), messages in protobuf text format through protoc."""
import os, socket, struct, subprocess, sys, time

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


def _format_winpipe_name(path):
    """Match pkg/kicad_ipc_server/winpipe.c format_pipe_name."""
    raw = str(path)
    if raw.startswith("ipc://"):
        raw = raw[6:]
    if not (raw.startswith("\\\\.\\pipe\\") or raw.startswith("//./pipe/")):
        raw = "\\\\.\\pipe\\" + raw.lstrip("/\\")
    return raw.replace("/", "\\")


class _WinPipeSocket:
    """Minimal socket-like wrapper over a Windows byte-stream named pipe (ctypes only)."""

    def __init__(self, path):
        import ctypes
        from ctypes import wintypes

        k32 = ctypes.WinDLL("kernel32", use_last_error=True)
        k32.CreateFileW.argtypes = [
            wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p,
            wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE,
        ]
        k32.CreateFileW.restype = wintypes.HANDLE
        k32.ReadFile.argtypes = [
            wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD,
            ctypes.POINTER(wintypes.DWORD), ctypes.c_void_p,
        ]
        k32.ReadFile.restype = wintypes.BOOL
        k32.WriteFile.argtypes = [
            wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD,
            ctypes.POINTER(wintypes.DWORD), ctypes.c_void_p,
        ]
        k32.WriteFile.restype = wintypes.BOOL
        k32.CloseHandle.argtypes = [wintypes.HANDLE]
        k32.CloseHandle.restype = wintypes.BOOL
        k32.WaitNamedPipeW.argtypes = [wintypes.LPCWSTR, wintypes.DWORD]
        k32.WaitNamedPipeW.restype = wintypes.BOOL

        self._k32 = k32
        self._ctypes = ctypes
        self._wintypes = wintypes
        self._handle = None
        pipe_name = _format_winpipe_name(path)
        invalid = wintypes.HANDLE(-1).value
        h = k32.CreateFileW(pipe_name, 0xC0000000, 0, None, 3, 0, None)
        if h == invalid:
            err = ctypes.get_last_error()
            if err == 231:  # ERROR_PIPE_BUSY
                k32.WaitNamedPipeW(pipe_name, 50)
            raise OSError(err, f"CreateFileW({pipe_name}) failed: WinError {err}")
        self._handle = h

    def settimeout(self, _timeout):
        pass

    def sendall(self, data):
        view = memoryview(data)
        written = self._wintypes.DWORD(0)
        offset = 0
        while offset < len(view):
            chunk = bytes(view[offset:])
            ok = self._k32.WriteFile(
                self._handle, chunk, len(chunk), self._ctypes.byref(written), None
            )
            if not ok or written.value == 0:
                err = self._ctypes.get_last_error()
                raise OSError(err, f"WriteFile failed: WinError {err}")
            offset += written.value

    def recv(self, n):
        buf = self._ctypes.create_string_buffer(n)
        got = self._wintypes.DWORD(0)
        ok = self._k32.ReadFile(
            self._handle, buf, n, self._ctypes.byref(got), None
        )
        if not ok:
            err = self._ctypes.get_last_error()
            if err in (109, 232):  # ERROR_BROKEN_PIPE / ERROR_NO_DATA
                return b""
            raise OSError(err, f"ReadFile failed: WinError {err}")
        return buf.raw[:got.value]

    def close(self):
        if self._handle is not None:
            self._k32.CloseHandle(self._handle)
            self._handle = None


class Client:
    def __init__(self, path, name="kipc-test", wait=20):
        started = time.monotonic()
        end = started + wait
        use_pipe = os.name == "nt" or sys.platform == "win32"
        while True:
            self.s = None
            try:
                if use_pipe:
                    self.s = _WinPipeSocket(path)
                else:
                    self.s = socket.socket(socket.AF_UNIX)
                    self.s.connect(path)
                break
            except OSError:
                if self.s is not None:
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
