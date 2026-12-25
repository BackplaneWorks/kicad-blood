"""Messages as indented lines, with every google.protobuf.Any in them opened, which protoc does not do."""
import functools, os, re, struct, subprocess
from kipc import RUNTIME


@functools.lru_cache(None)
def schema():
    """{message: {number: (name, type, type name, repeated)}}, {enum: {number: name}} of KiCad's own descriptors."""
    include = next(d for d in ("/usr/include", "/usr/local/include", os.path.expanduser("~/.local/include")) if os.path.exists(d + "/google/protobuf/descriptor.proto"))
    out = subprocess.run(["protoc", "-I", include, "--decode=google.protobuf.FileDescriptorSet", include + "/google/protobuf/descriptor.proto"],
                         stdin=open(RUNTIME + "/share/backplane/api.desc", "rb"), capture_output=True, text=True, check=True).stdout
    messages, enums, stack, package = {}, {}, [], ""
    for line in map(str.strip, out.splitlines()):
        if line.endswith("{"):
            stack.append({"kind": line[:-2]})
            continue
        if line == "}":
            x = stack.pop()
            at = ".".join([package] + [s["name"] for s in stack if s["kind"] in ("message_type", "nested_type", "enum_type")])
            if x["kind"] == "field" and "number" in x:
                messages.setdefault(at, {})[int(x["number"])] = (x["name"], x.get("type"), x.get("type_name", "").lstrip("."), x.get("label") == "LABEL_REPEATED")
            elif x["kind"] == "value":
                enums.setdefault(at, {})[int(x.get("number", 0))] = x["name"]
            continue
        m = re.match(r'(\w+): "?(.*?)"?$', line)
        if m and stack:
            stack[-1].setdefault(m[1], m[2])
            if m[1] == "package" and len(stack) == 1:
                package = m[2]
    return messages, enums


def varint_at(data, i):
    v = s = 0
    while True:
        b = data[i]
        i += 1
        v |= (b & 127) << s
        s += 7
        if b < 128:
            return v, i


def scalar(v, kind, name):
    if kind == "TYPE_ENUM":
        return schema()[1].get(name, {}).get(v, v)
    if kind == "TYPE_BOOL":
        return bool(v)
    if kind and kind.startswith(("TYPE_SINT", "TYPE_INT")) and v >> 63:
        return v - (1 << 64)
    return v


def text(name, data, pad=""):
    """The lines of a message, in the order of the wire."""
    if name == "google.protobuf.Any":
        fields, i = {}, 0
        while i < len(data):
            tag, i = varint_at(data, i)
            n, i = varint_at(data, i)
            fields[tag >> 3] = data[i:i + n]
            i += n
        kind = fields.get(1, b"").decode().split("/")[-1]
        return [f"{pad}[{kind}]"] + text(kind, fields.get(2, b""), pad + "  ")
    known, out, i = schema()[0].get(name, {}), [], 0
    while i < len(data):
        tag, i = varint_at(data, i)
        label, kind, of, many = known.get(tag >> 3, (str(tag >> 3), None, "", False))
        if tag & 7 == 0:
            v, i = varint_at(data, i)
            out.append(f"{pad}{label}: {scalar(v, kind, of)}")
        elif tag & 7 == 1:
            out.append(f"{pad}{label}: {struct.unpack('<d', data[i:i + 8])[0]!r}")
            i += 8
        elif tag & 7 == 5:
            out.append(f"{pad}{label}: {struct.unpack('<f', data[i:i + 4])[0]!r}")
            i += 4
        else:
            n, i = varint_at(data, i)
            body = data[i:i + n]
            i += n
            if kind == "TYPE_MESSAGE":
                out += [f"{pad}{label}"] + text(of, body, pad + "  ")
            elif kind in ("TYPE_STRING", "TYPE_BYTES", None):
                out.append(f"{pad}{label}: {body[:300]!r}")
            else:
                row, j = [], 0
                while j < n:
                    v, j = varint_at(body, j)
                    row.append(str(scalar(v, kind, of)))
                out.append(f"{pad}{label}: {' '.join(row)}")
    return out
