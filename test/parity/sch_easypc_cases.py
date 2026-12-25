#!/usr/bin/env python3
"""Random Easy-PC / DesignSpark schematics and projects, for `sch_import_diff.py`.

    sch_easypc_cases.py FOLDER [COUNT] [SEED]     makes FOLDER/<n>.sch, and FOLDER/p<n>/<n>.prj with several sheets

KiCad has no such schematic among its test files. These are written the way its reader takes them: one archive in which
objects come at their first mention, for versions from 2000 to 30001, in a compound file. KiCad refuses a file with a
single byte too many or too few, so what it reads is right."""
import random, struct, sys
from pathlib import Path

BIG = 0x7fffffff
LISTS = set("""CDesignList CAttributeNameArray CTextStyleArray CAttributeArray CFreeCopperArray CFreeTextArray CValuePositionArray CFreePadArray
CSymbolArray CComponentArray CSymbolInstanceArray CComponentInstanceArray CPadInstanceArray CNodeArray CConnectionArray CBusArray
CBusTerminalArray CNetArray CLayerArray CNetClassArray CLineStyleArray CTrackStyleArray CPadStyleArray""".split())
ARRAYS = {"CDesignArray", "CGateArray", "CGateMapArray", "CGatePinArray"}
SHAPES = {"CCommonShape", "CDesignShape", "CTrack"}
POINTS = {"CShapeSegment", "CTrackSegment"}
MEMBERS = {"CUnits", "CDesignColours", "CRoutingParameters", "CCheckParameters", "CPlacementParameters", "CManufactureData", "CDesignParameters", "COldWorkingGrid"}
OWN = {"CSymbol", "CScmComponent", "CPcbComponent"}
THERMAL = "o o a o a o a o a 12 o"


class O:
    def __init__(self, kind, parent=None, **k):
        self.kind, self.parent, self.attrs = kind, parent, None
        self.format = 30001
        self.__dict__.update(k)

    def __getattr__(self, name):
        return None

    @property
    def item(self):
        return self.kind not in LISTS | ARRAYS | SHAPES | POINTS | MEMBERS


def words(kind, parent, items):
    return O(kind, parent, items=items)


class Archive:
    """Writes what KiCad's loaders read, and keeps the same state as they do."""

    def __init__(self, r, product):
        self.r, self.product, self.out = r, product, bytearray()
        self.at, self.classes, self.slots = {}, {}, 1
        self.wide = False
        self.shape_format, self.reading, self.version, self.schema = 3, -1, 0, 0

    def raw(self, b): self.out += b
    def u8(self, v): self.out.append(v & 255)
    def u16(self, v): self.raw(struct.pack("<H", v))
    def i32(self, v): self.raw(struct.pack("<i", v))
    def u32(self, v): self.raw(struct.pack("<I", v))
    def flag(self, v): self.i32(1 if v else 0) if self.wide else self.u8(1 if v else 0)
    def count(self, n): self.u16(n) if n < 0xffff else (self.u16(0xffff), self.u32(n))
    def junk(self, n): self.raw(self.r.randbytes(n) if self.r.random() < .5 else bytes(n))

    def text(self, s):
        try:
            b = s.encode("cp1252")
            n = len(b)
            head = b""
        except UnicodeEncodeError:
            b = s.encode("utf-16le")
            n = len(b) // 2
            head = b"\xff\xfe\xff"
        self.raw(head + (bytes([n]) if n < 255 else b"\xff" + struct.pack("<H", n)) + b)

    def skip(self, ops):
        i = 0
        while i < len(ops):
            op = ops[i]
            i += 1
            if op == " ":
                continue
            n = ""
            while i < len(ops) and ops[i].isdigit():
                n += ops[i]
                i += 1
            for _ in range(int(n or 1)):
                if op == "b": self.flag(self.r.random() < .5)
                elif op == "1": self.junk(1)
                elif op == "i": self.junk(4)
                elif op == "f": self.junk(8)
                elif op == "s": self.text(self.r.choice(["", "x", "some words", "é"]))
                elif op == "o": self.obj(None)
                elif op == "a":
                    k = self.r.choice([0, 0, 3])
                    self.count(k)
                    self.junk(4 * k)

    def rows(self, v, rows):
        for a, b, ops in rows:
            if a <= v <= b:
                self.skip(ops)

    def fmt(self, o):
        if o.kind in OWN:
            return o.format
        up = o.parent
        if o.item:
            if up is None: return self.version
            if not (up.item or up.kind in SHAPES | POINTS): return self.reading
            return self.fmt(up)
        if o.kind in LISTS:
            if up is None: return self.version
            return self.fmt(up) if up.item else self.reading
        if o.kind in SHAPES:
            return self.fmt(up) if up is not None and up.item else 0
        if o.kind in MEMBERS:
            return self.version if up is None else self.reading
        return self.reading

    def obj(self, o):
        if o is None:
            return self.u16(0)
        if id(o) in self.at:
            n = self.at[id(o)]
            return self.u16(n) if n < 0x7fff else (self.u16(0x7fff), self.u32(n))
        schema = 2 if o.kind in OWN | SHAPES and not o.old_schema else 1
        if o.kind in self.classes:
            n, schema = self.classes[o.kind]
            self.u16(0x8000 | n) if n < 0x7fff else (self.u16(0x7fff), self.u32(0x80000000 | n))
        else:
            self.u16(0xffff)
            self.u16(schema)
            self.u16(len(o.kind))
            self.raw(o.kind.encode())
            self.classes[o.kind] = (self.slots, schema)
            self.slots += 1
        self.at[id(o)] = self.slots
        self.slots += 1
        self.fill(o, schema)

    def fill(self, o, schema):
        before, self.schema = self.schema, schema
        getattr(self, "w_" + o.kind, None)(o) if hasattr(self, "w_" + o.kind) else self.w_list(o) if o.kind in LISTS else self.w_array(o)
        self.schema = before

    def inside(self, kind, owned=True):
        v = self.version if owned else self.reading
        if kind == "CCheckParameters" and v <= 12999: return
        if kind != "COldWorkingGrid" or not owned or v >= 0x835:
            self.obj(None)
            if kind != "CRoutingParameters": v = self.version
        if kind == "CUnits": self.skip("i2")
        elif kind == "COldWorkingGrid": self.junk(12 if v >= 9000 else 8)
        elif kind == "CRoutingParameters":
            if v >= 3000: self.count(2); self.junk(16)
            else: self.skip("i6 b6 i4" if v >= 0x839 else "i6")
        elif kind == "CPlacementParameters":
            if v > 0x1f41: self.i32(self.r.choice([0, 3, -1])); self.junk(4 * max(0, struct.unpack("<i", self.out[-4:])[0]))
            else: self.skip("b4 i4")
        elif kind == "CManufactureData":
            if v >= 10000: self.count(2); self.text("a"); self.text("b"); self.skip("a")
        elif kind == "CCheckParameters": self.count(1); self.junk(8)
        elif kind == "CDesignParameters":
            self.i32(1); self.junk(4)
            if v > 8999: self.text("w"); self.skip("a")
            self.rows(v, [(13000, BIG, "1"), (14000, BIG, "s"), (0x36b2, BIG, "s"), (17000, BIG, "s")])
            if v > 17999: self.skip(THERMAL)
            if v >= 22000: self.junk(4)
        elif kind == "CDesignColours":
            if v > 17999:
                self.i32(2); self.junk(16)
                for n in (0, 1, 2): self.i32(n); self.junk(5 * n)
                return self.skip("o a s f")
            self.rows(v, [(0, BIG, "i2 b i6"), (9000, BIG, "i"), (0, BIG, "b i b i b i5 b i b8"), (0, 0x837, "b"), (0x838, BIG, "b2"), (2001, BIG, "i b"),
                (3000, BIG, "i b"), (6000, BIG, "b2 i3"), (7000, BIG, "o a b i b17"), (7001, BIG, "b"), (8000, BIG, "b4"), (8000, 0x1f42, "b2"), (8000, BIG, "b s"),
                (0x1f43, BIG, "b8 i4"), (9000, BIG, "b i"), (9001, BIG, "b i"), (0x2712, BIG, "b6 f"), (0x2716, BIG, "b"), (0x2717, BIG, "i2 b i2 b i2 b i b i b i b"),
                (12001, BIG, "i b"), (0x2ee6, BIG, "i b"), (0x3e81, BIG, "i b"), (13000, BIG, "b2 i b3 i i b2 i b2"), (0x32c9, BIG, "i b"), (14000, BIG, "i b i b b21"),
                (14001, BIG, "b"), (0x36b3, BIG, "b2"), (15000, BIG, "i b2 i b4"), (16001, BIG, "b2"), (17000, BIG, "b i b i")])

    def inside_item(self, kind, v, ops):
        # An item without an owner in place.
        self.obj(None); self.obj(None)
        self.skip("o2" if self.version > 28999 else "o" if self.version > 0x835 else "")
        self.rows(self.version, ops)

    def grid(self, kind):
        self.inside_item(kind, 0, {"CScreenGrid": [(0, BIG, "i"), (9000, BIG, "i b3"), (13000, BIG, "b")], "CDesignView": [(0, BIG, "i3")],
            "CGrid": [(0, BIG, "s b i2 b i2 b i b2 i5 b"), (17000, BIG, "b"), (20000, BIG, "b")], "CComponentRules": [(0, BIG, "o")], "CComponentColours": [(0, BIG, "o")]}[kind])

    # ---- objects

    def w_list(self, o):
        self.obj(o.parent)
        if self.fmt(o) > 0x839:
            for x in o.items: self.obj(x)
            self.u16(0)
        else:
            self.count(len(o.items))
            for x in o.items: self.obj(x)
        self.skip({"CAttributeArray": "o", "CFreePadArray": "b2 i", "CNetArray": "i", "CLayerArray": "i"}.get(o.kind, ""))

    def w_array(self, o):
        self.obj(o.parent)
        self.count(len(o.items))
        for x in o.items: self.obj(x)

    def itm(self, o):
        self.obj(o.parent)
        v = self.fmt(o)
        self.obj(o.attrs)
        self.skip("o2" if v > 28999 else "o" if v > 0x835 else "")
        return self.fmt(o)

    def versioned(self, o, v):
        if self.schema >= 2:
            self.i32(v)
            o.format = v
        else:
            o.format = 0
        self.reading, self.wide = o.format, not o.format > 7999
        self.itm(o)
        if o.format == 0:
            self.i32(v)
            o.format = self.reading = v

    def outline(self, o, f):
        self.shape_format = f
        pts = o.points
        if f < 2: self.count(len(pts))
        o.head = pts[0] if pts else None
        for i, p in enumerate(pts): p.next = pts[i + 1] if i + 1 < len(pts) else pts[0] if o.closed else None
        for p in pts: self.obj(p)
        if f >= 2:
            self.u16(0)
            if f > 2: self.u8(1 if o.closed else 0)

    def w_segment(self, o):
        self.i32(o.x); self.i32(o.y); self.i32(o.angle or 0); self.flag(o.left)
        if self.shape_format < 3: self.obj(o.next)
        self.obj(o.shape)
        if o.kind == "CTrackSegment": self.obj(o.style); self.flag(0)
    w_CShapeSegment = w_CTrackSegment = w_segment

    def w_shape(self, o):
        early = self.schema > 1
        if early: self.obj(o.parent)
        f = 1
        if early and o.parent is not None and o.parent.item:
            v = self.fmt(o.parent)
            f = 3 if v >= 27001 else 2 if v >= 2106 else 1
        self.outline(o, f)
        if not early: self.obj(o.parent)
        owned = o.parent is not None and o.parent.item
        if o.kind == "CTrack":
            self.skip("o2")
            if owned:
                v = self.fmt(o.parent)
                if v > 8002: self.flag(0)
                if v > 8999: self.junk(1)
        elif owned and self.fmt(o.parent) > 12001: self.u16(0)
    w_CDesignShape = w_CTrack = w_shape

    def w_CAttributeName(self, o):
        v = self.itm(o)
        self.text(o.name)
        self.rows(v, [(8001, BIG, "s"), (0x2ee4, BIG, "i")])

    def w_CAttribute(self, o):
        self.itm(o); self.obj(o.named); self.text(o.value); self.flag(o.shown)

    def w_CLineStyle(self, o):
        v = self.itm(o)
        self.text("line"); self.i32(o.size)
        if v > 10999: self.junk(12)

    def w_CTrackStyle(self, o):
        self.itm(o); self.text("track"); self.i32(o.size)

    def w_CTypeFont(self, o):
        self.itm(o); self.junk(0x9c)

    def w_CTextStyle(self, o):
        v = self.itm(o)
        self.text("text"); self.i32(o.size); self.i32(o.pen)
        if v > 4999:
            self.flag(0); self.obj(o.font)
            if v < 0x32c9: return
            self.skip("a")
        if v > 21999: self.i32(o.pitch); self.i32(o.stretch); self.u8(1 if o.varied else 0)
        if v > 29999: self.text("")

    def w_CPadStyle(self, o):
        v = self.itm(o)
        self.text("dot"); self.i32(o.size); self.skip("i3 o")
        if v > 8999: self.flag(1); self.junk(4)
        if v > 12000: self.i32(0); self.junk(8); self.u8(0)
        if v > 17999: self.junk(4)
        if v > 23999: self.junk(4)

    def connect(self, o, v):
        self.i32(o.x); self.i32(o.y); self.obj(o.style); self.obj(o.node); self.i32(o.angle or 0)
        if v > 8002: self.flag(0)
        if v > 8999: self.junk(12 if v > 15000 else 8)

    def w_CJunction(self, o): self.connect(o, self.itm(o))

    def w_CBusTerminal(self, o):
        self.connect(o, self.itm(o)); self.i32(o.x2); self.i32(o.y2)

    def shape_item(self, o, v):
        self.obj(o.style); self.flag(o.filled); self.obj(o.shape)
        if v > 12000: self.obj(None)
        if v >= 8000: self.junk(16)

    def w_CFreeCopper(self, o):
        self.shape_item(o, self.itm(o)); self.obj(None)
        v = self.fmt(o)
        self.obj(None)
        if v > 3999: self.junk(4)
        if v > 5999: self.flag(0)
        if v > 10000: self.junk(4)
        if v > 17999: self.flag(0)
        if v > 19999: self.flag(0)

    def w_CBus(self, o):
        self.shape_item(o, self.itm(o))
        v = self.fmt(o)
        if v > 16000: self.text(o.name)
        self.i32(len(o.nets))
        for n in o.nets: self.obj(n)
        self.obj(o.ends)
        if v > 16001: self.obj(None)

    def place(self, o):
        self.obj(o.style); self.flag(o.mirrored); self.i32(o.x); self.i32(o.y); self.i32(o.angle or 0); self.obj(None); self.i32(o.across or 0)
        if self.fmt(o) > 18999: self.junk(9); self.obj(None)

    def w_CTextPosition(self, o): self.itm(o); self.place(o)
    w_CSymbolName = w_CTextPosition

    def w_CPinName(self, o):
        self.itm(o); self.place(o)
        if self.fmt(o) > 2103: self.flag(o.shown)
    w_CPinNumber = w_CPinName

    def w_CPinNameInstance(self, o):
        self.itm(o); self.obj(o.what)
        if self.fmt(o) > 2103: self.flag(o.shown)
    w_CPinNumberInstance = w_CPinNameInstance

    def w_CFreeText(self, o):
        v = self.itm(o)
        if v > 16000:
            self.place(o); self.text(o.text); self.flag(0)
            if v > 27999: self.flag(0); self.junk(4)
            return
        self.text(o.text); self.i32(o.x); self.i32(o.y); self.flag(o.mirrored); self.i32(o.angle or 0); self.obj(o.style); self.obj(None)
        if self.fmt(o) > 5999: self.flag(0)

    def w_CValuePosition(self, o):
        self.itm(o); self.place(o)
        v = self.fmt(o)
        self.u32(o.types & 0xffffffff) if v < 19000 else self.raw(struct.pack("<Q", o.types))
        self.u8(1 if o.shown else 0)
        if v >= 11002: self.text(o.name or "")

    def w_CNetName(self, o): self.itm(o); self.place(o); self.flag(o.shown)

    def w_CFreePad(self, o):
        self.connect(o, self.itm(o))
        v = self.fmt(o)
        self.obj(None)
        if v < 10003: self.obj(o.old_name); self.obj(o.old_number)
        else: self.obj(o.places)
        self.i32(o.number)
        if 6000 <= v <= 8002: self.flag(0)
        if 8999 < v < 11000: self.flag(0)
        elif v > 8999: self.junk(4)

    def w_CSymbol(self, o):
        self.versioned(o, o.version)
        v = o.format
        first = v >= 22000 or self.product != 0x943e3
        if first: self.text(o.name)
        self.obj(o.shapes); self.obj(o.pads); self.obj(o.texts)
        if not first: self.text(o.name)
        if v > 10002: self.obj(o.places)
        self.i32(o.x); self.i32(o.y); self.junk(4)
        if v < 10003:
            origin = o.origin
            if v > 2999: self.slots += 1
            self.itm(origin)
            self.i32(origin.x); self.i32(origin.y); self.obj(origin.style); self.obj(None)
            if self.fmt(origin) > 2001: self.junk(4); self.flag(0)
        elif v >= 12003:
            self.obj(None)
            tail = True
            if v < 14001:
                self.grid("CScreenGrid"); self.inside("CUnits", False); self.inside("COldWorkingGrid", False)
                tail = v > 12006
            else: self.grid("CGrid"); self.inside("CUnits", False)
            if tail:
                self.flag(0); self.junk(16)
                if v > 12999: self.obj(None)
                if v > 15001: self.text("lib"); self.junk(1)
        if v > 28000: self.obj(None)

    def w_CScmComponent(self, o):
        self.versioned(o, o.version)
        v = o.format
        a, b = o.name, o.package
        if self.product in (0x943e3, 0xcf153, 0xe002e): a, b = b, a
        self.text(a); self.text(b); self.obj(o.gates); self.text(o.start); self.text(o.about)
        if v > 4999: self.junk(4)
        if v > 15001: self.text("lib"); self.junk(1)
        if v > 16999: self.junk(4)
        if v > 21999: self.junk(1)
        o.format = 30001

    def w_CPcbComponent(self, o):
        self.versioned(o, o.version)
        self.text(o.package); self.text(o.footprint); self.obj(o.maps); self.text("pack"); self.junk(4)
        if o.format > 2003: self.text("lib")
        if o.format > 21999: self.obj(None)
        o.format = 30001

    def w_CComponent(self, o): self.itm(o); self.obj(o.board); self.obj(o.scm)

    def w_CGate(self, o):
        self.itm(o); self.text(o.name); self.i32(len(o.pins))
        for p in o.pins: self.text(p)
        if self.fmt(o) > 2003: self.text("lib")

    def w_CGateMap(self, o):
        v = self.itm(o)
        if v > 8999: return self.obj(o.pins)
        self.i32(len(o.numbers))
        for n in o.numbers: self.i32(n)

    def w_CGatePin(self, o):
        if self.itm(o) < 12005: self.i32(int(o.pad) if o.pad.lstrip("-").isdigit() else 7)
        else: self.text(o.pad)
        self.text(o.number); self.text("")
        if self.fmt(o) > 22999: self.u32(o.types)

    def w_CSymbolInstance(self, o):
        v = self.itm(o)
        self.i32(o.x); self.i32(o.y); self.obj(o.symbol); self.obj(None); self.obj(o.pads); self.obj(None)
        self.obj(o.old_name if v < 10003 else o.places)
        self.i32(o.angle); self.i32(o.gate); self.flag(o.mirrored)
        if v < 3000: return
        self.flag(o.placed); self.flag(0)
        if v > 17999: self.junk(8)
        if v > 23999: self.junk(4)

    def w_CComponentInstance(self, o):
        self.itm(o); self.obj(o.part); self.text(o.name); self.obj(o.symbols)
        v = self.fmt(o)
        if v < 10003:
            for b in (2, 1, 4, 8): self.flag(o.types & b)
        elif v >= 10005: self.u32(o.types & 0xffffffff) if v < 19000 else self.raw(struct.pack("<Q", o.types))
        if v >= 12000: self.i32(o.suppress)
        if v > 12999: self.obj(None)
        if v > 16999: self.obj(None)
        if v > 21999: self.obj(None)

    def w_CPadInstance(self, o):
        v = self.itm(o)
        self.obj(o.node); self.obj(o.pad)
        if v < 10003:
            self.obj(o.old_name); self.obj(o.old_number)
            if v < 2103: return
            self.obj(None)
            if v < 9000: return
        else: self.obj(o.places); self.obj(None)
        self.junk(8 + 4 * (v > 15000) + 4 * (v > 22999) + 12 * (v > 23999))

    def w_CNet(self, o):
        self.itm(o); self.text(o.name); self.obj(o.wires); self.obj(o.nodes); self.obj(None); self.flag(0); self.junk(4)
        v = self.fmt(o)
        if v > 5999: self.flag(0); self.junk(4)
        if 8999 < v < 15003: self.flag(0)
        elif v > 8999: self.junk(4)

    def w_CNode(self, o): self.itm(o); self.obj(o.what); self.obj(o.label); self.i32(o.x); self.i32(o.y)
    def w_CConnection(self, o): self.itm(o); self.obj(o.a); self.obj(o.b); self.obj(o.track)

    def w_CDefaults(self, o):
        v = self.itm(o)
        self.skip("o4" if v > 12000 else "o3"); self.obj(o.style); self.skip("o s5 o b4")
        if v > 0x7d4: self.text("")
        if v > 0x7d6: self.text("Signal")
        self.rows(v, [(7000, BIG, "o4 s i3 b i2"), (8001, BIG, "b s o b s o3"), (0x1f43, BIG, "s"), (9000, BIG, "o"), (0x2716, BIG, "s"), (0x2717, BIG, "o2 s i3 o2 s 1 i3"),
            (12001, BIG, "o2 s"), (0x2ee4, BIG, "s 12"), (0x2ee6, BIG, "o4 s"), (14000, BIG, "o6 s3 i3 1 i2 13"), (0x36b2, BIG, "s"), (0x36b3, BIG, "1 s i2"),
            (16001, BIG, "i s"), (18000, BIG, "1 i2 1 s i2 13")])

    def design(self, d, v):
        self.u32(0); self.i32(v)
        self.version, self.wide = v, not v > 7999
        if v >= 0x1f44: self.i32(self.product)
        self.skip("i4 b i" if v < 0x834 else "i4")
        self.obj(None); self.obj(None); self.obj(d["coppers"])
        self.skip("o4" if v > 0x2713 else "o3" if v > 2999 else "o2")
        self.obj(d["symbols"]); self.obj(d["nets"]); self.skip("o2"); self.obj(d["texts"]); self.skip("o5"); self.obj(d["parts"]); self.skip("o")
        self.obj(d["defaults"]); self.skip("o3"); self.obj(d["buses"]); self.skip("o"); self.skip("i3 o2" if v < 0x835 else "i o2")
        self.junk(4)
        if v > 3999: self.junk(8)
        self.junk(4)
        if v > 15000: self.junk(4)
        if v > 0x3e81: self.junk(1)
        self.junk(4)
        if v > 0x7d5: self.skip("b i2")
        if v > 0x835: self.skip("o")
        if v > 2999: self.skip("s b o"); self.flag(d["upright"])
        if v >= 0x2713: self.skip("o")
        self.rows(v, [(12000, BIG, "o"), (16000, BIG, "o2"), (17000, BIG, "o"), (22000, BIG, "o"), (0x6d62, BIG, "s"), (29001, BIG, "o"), (30000, BIG, "o"), (0x7531, BIG, "o"), (0x36b1, BIG, "o")])
        if v < 0x36b1: self.grid("CScreenGrid"); self.inside("COldWorkingGrid")
        self.inside("CDesignColours"); self.grid("CDesignView")
        if v > 0x833: self.inside("CUnits")
        if v > 0x834: self.inside("CRoutingParameters")
        if v > 2999: self.inside("CPlacementParameters")
        if v > 7999: self.skip("o2")
        if v > 8000: self.inside("CDesignParameters")
        if v >= 9000: self.junk(8); self.inside("CUnits")
        if v > 9999: self.inside("CManufactureData")
        if v >= 13000: self.inside("CCheckParameters"); self.inside("CCheckParameters"); self.skip("o2")
        if v > 22999: self.grid("CComponentRules")
        if v > 23999: self.grid("CComponentColours")
        return bytes(self.out)


# ---- a random drawing

NAMES = ["GND", "Vcc", "VCC", "N0001", "n12!2!", "CLK", "__RST__", "A/B", "~{x}", "DATA 1", "é1", "N12x", "D<3>"]
TEXTS = ["note", "two\r\nlines", "a\nb\nc", "__bar__ on", "", "long text that goes on", "µ ±5%", "x__y\r\nz__", "Ω 日本", "{a}__}b__"]
ATTRS = ["Value", "Tolerance", "Footprint", "Description", "value", "Maker"]
VERSIONS = [2000, 2003, 2104, 2106, 2500, 3000, 4500, 6000, 7001, 8000, 8100, 9000, 9500, 10003, 10005, 11002, 12000, 12003, 12006, 12007, 13000, 14000, 14001,
    15000, 15003, 16001, 16002, 17000, 18000, 19000, 20000, 21000, 22000, 23000, 24000, 25000, 27000, 27001, 28001, 29002, 30000, 30001]


class Draw:
    def __init__(self, r, v, own, product):
        self.r, self.v, self.own = r, v, own
        self.product = product if v >= 0x1f44 else 1
        fonts = [None, None, None, O("CTypeFont")]
        self.styles = [O("CTextStyle", size=r.choice([12700, 25400, 20000, 15001]), pen=r.choice([0, 1000, 2541]), font=r.choice(fonts), pitch=r.choice([120, 150, 100, 133]),
            stretch=r.choice([100, 100, 80, 133]), varied=r.random() < .5) for _ in range(3)] + [None]
        self.lines = [O("CLineStyle", size=s) for s in (0, 1000, 2540)] + [None]
        self.tracks = [O("CTrackStyle", size=s) for s in (0, 1500)] + [None]
        self.dot = [O("CPadStyle", size=s) for s in (0, 5000)] + [None, None]
        self.names = [O("CAttributeName", name=n) for n in ATTRS]

    def n(self, a, b, grid=12700): return self.r.randint(a, b) * grid if self.r.random() < .9 else self.r.randint(a * grid, b * grid)
    def turn(self): return self.r.choice([0, 0, 0, 90000, 180000, 270000, 135000, 135001, 305000, 45000, 200000, 33333])
    def spot(self, s=8): return dict(x=self.n(-s, s), y=self.n(-s, s))
    def where(self, s): return dict(self.spot(s), style=self.r.choice(self.styles), angle=self.turn(), across=self.r.choice([0, 0, 1, 2]), mirrored=self.r.random() < .1)

    def shape(self, owner, spread, kind="CDesignShape"):
        r = self.r
        o = O(kind, owner, old_schema=self.own_old, closed=r.random() < .5)
        n = r.choice([2, 2, 3, 4, 5, 1])
        o.points = [O("CShapeSegment", shape=o, left=r.random() < .5, angle=r.choice([0, 0, 0, 90000, 180000, 45000, 300000, 1]), **self.spot(spread)) for _ in range(n)]
        if r.random() < .2:
            o.closed = True
            o.points = [O("CShapeSegment", shape=o, left=True, angle=180000, **self.spot(spread)) for _ in range(2)]
        return o

    def copper(self, owner, spread):
        o = O("CFreeCopper", owner, style=self.r.choice(self.lines), filled=self.r.random() < .3)
        o.shape = self.shape(o, spread)
        return o

    def values(self, owner, spread, kinds):
        r = self.r
        return O("CValuePosition", owner, types=r.choice(kinds), shown=r.random() < .85, name=r.choice(ATTRS), **self.where(spread))

    def attributes(self, owner):
        r = self.r
        if r.random() < .4: return None
        return words("CAttributeArray", owner, [O("CAttribute", owner, named=a, value=r.choice(["10k", "", "1__%", "RES 0603", "two\r\nrows"]), shown=r.random() < .6) for a in r.sample(self.names, r.randint(0, 4))])

    def symbol(self, name, pins, old=None):
        r = self.r
        o = O("CSymbol", old_schema=self.own_old, name=name, version=self.own, **self.spot(4))
        o.shapes = words("CFreeCopperArray", o, [self.copper(o, 6) for _ in range(r.randint(0, 4))])
        o.texts = words("CFreeTextArray", o, [O("CFreeText", o, text=r.choice(TEXTS), **self.where(6)) for _ in range(r.randint(0, 2))])
        o.places = words("CValuePositionArray", o, [self.values(o, 6, [1, 2, 0x10, 0x8000, 0x10000, 0x1f, 0xf]) for _ in range(r.randint(0, 4))])
        o.origin = O("CSymbolNameOrigin", **self.spot(4), style=r.choice(self.styles))
        pads = []
        for k in range(pins):
            p = O("CFreePad", o, number=k + 1, angle=self.turn(), style=None, x=o.x + (k % 4 - 2) * 25400, y=o.y + (k // 4 - 1) * 25400)
            p.places = words("CValuePositionArray", p, [self.values(p, 6, [0x20, 0x40])])
            p.old_name = O("CPinName", p, shown=r.random() < .7, **self.where(6))
            p.old_number = O("CPinNumber", p, shown=r.random() < .7, **self.where(6))
            pads.append(p)
        o.pads = words("CFreePadArray", o, pads)
        return o

    def part(self, name, gates, symbols, pack):
        r = self.r
        scm = O("CScmComponent", old_schema=self.own_old, name=name, package="PK", version=self.own, start=r.choice(["R", "U", "", "IC?"]), about=r.choice(["", "A part", "__x"]))
        same = r.random() < .3
        scm.gates = words("CGateArray", scm, [O("CGate", scm, name=s.name if r.random() < .9 else "none", pins=[r.choice(["A", "B", "__Q", "", "P%d" % k]) for k in range(len(s.pads.items) - r.choice([0, 0, 1]) if s.pads.items else 0)]) for s in symbols])
        if same and len(symbols) > 1:
            for g in scm.gates.items[1:]: g.pins = scm.gates.items[0].pins
        board = None
        if pack:
            board = O("CPcbComponent", old_schema=self.own_old, package=r.choice(["SO8", "SO8", ""]), footprint=r.choice(["R0603", "", "SO-8"]), version=self.own)
            maps, k = [], 1
            for s in symbols:
                n = len(s.pads.items)
                m = O("CGateMap", board, numbers=[r.choice([-1, k + i, k + i]) for i in range(n)])
                pins = []
                for i in range(n):
                    number = str(i + 1 if same else k + i)
                    pad = r.choice([number, number, number, "-1", "", "1,2", "3-5", "4+6"])
                    pins.append(O("CGatePin", m, pad=pad, number=r.choice([number, number, number, "A1", "1-3", "S=1,2", "7,x-2", ""]) if not same else number, types=r.choice([0, 0, 0, 1])))
                m.pins = words("CGatePinArray", m, pins)
                maps.append(m)
                k += n
            board.maps = words("CGateMapArray", board, maps)
            board.attrs = self.attributes(board)
        return O("CComponent", board=board, scm=scm)

    def place(self, inst, sym, x, y):
        import math
        dx, dy = x - sym.x, y - sym.y
        if inst.mirrored: dx = -dx
        a = inst.angle
        c, s = {0: (1, 0), 90000: (0, 1), 180000: (-1, 0), 270000: (0, -1)}.get(a, (math.cos(math.radians(a / 1000)), math.sin(math.radians(a / 1000))))
        return inst.x + int(c * dx - s * dy), inst.y + int(s * dx + c * dy)

    def design(self, tag):
        r = self.r
        self.own_old = r.random() < .15
        symbols, parts, comps, pads = [], [], [], []
        for k in range(r.randint(1, 4)):
            count = r.choice([1, 1, 2, 3])
            pins = r.choice([1, 2, 2, 4, 6])
            group = [self.symbol(r.choice(["SYM%d_%d" % (k, g), "BOX"]), pins if r.random() < .8 else r.randint(0, 5)) for g in range(count)]
            if count > 1 and r.random() < .4: group = [group[0]] * count
            symbols += [s for i, s in enumerate(group) if all(s is not t for t in group[:i])]
            pack = r.random() < .75
            parts.append((self.part(r.choice(["RES", "PART %d" % k, "A:B\\<%d>" % k]), count, group, pack), group))
        single = self.symbol("PWR", 1)
        symbols.append(single)
        for name in ("GND", "Supply"):
            parts.append((self.part(name, 1, [single], False), [single]))
        for k in range(r.randint(1, 7)):
            part, group = r.choice(parts)
            comp = O("CComponentInstance", part=part, name=r.choice(["R%d", "U%d", "IC %d"]) % (k + 1), types=r.choice([1, 3, 0x11, 0xffffffff, 0x1801f, 0x10011]), suppress=r.choice([0, 0, 1, 0x20, 0x21]))
            comp.attrs = self.attributes(comp)
            insts = []
            for g, sym in enumerate(group):
                if r.random() < .15: continue
                i = O("CSymbolInstance", comp, symbol=sym, gate=g, angle=r.choice([0, 0, 90000, 180000, 270000]) if r.random() < .97 else 45000, mirrored=r.random() < .3, placed=r.random() < .9,
                    x=self.n(0, 80, 25400), y=self.n(0, 60, 25400))
                i.places = words("CValuePositionArray", i, [self.values(i, 80, [1, 2, 4, 8, 0x10, 0x8000, 0x10000, 0x13, 0x3, 0xffff, 0x11]) for _ in range(r.randint(0, 4))])
                i.old_name = r.choice([None, O("CSymbolName", i, **self.where(80))])
                mine = []
                for p in sym.pads.items:
                    q = O("CPadInstance", i, pad=p)
                    q.places = words("CValuePositionArray", q, [self.values(q, 80, [0x20, 0x40, 0x80000]) for _ in range(r.randint(0, 2))])
                    q.old_name = O("CPinNameInstance", q, what=p.old_name, shown=r.random() < .6)
                    q.old_number = O("CPinNumberInstance", q, what=p.old_number, shown=r.random() < .6)
                    q.at = self.place(i, sym, p.x, p.y)
                    mine.append(q)
                    pads.append(q)
                i.pads = words("CPadInstanceArray", i, mine)
                insts.append(i)
            comp.symbols = words("CSymbolInstanceArray", comp, insts)
            comps.append(comp)
        nets = self.nets(pads)
        buses = []
        for k in range(r.choice([0, 0, 1, 2])):
            b = O("CBus", style=r.choice(self.lines), filled=False, name=r.choice(["", "DATA", "A-B", "DATA", "é²_日½Ω", "Шина 1"]), nets=r.sample(nets, min(len(nets), r.randint(0, 3))))
            b.shape = self.shape(b, 60, "CDesignShape")
            for p in b.shape.points: p.angle = 0
            b.ends = words("CBusTerminalArray", b, [O("CBusTerminal", b, x=x, y=y, x2=x + r.choice([-25400, 25400]), y2=y + r.choice([-25400, 25400, 0])) for x, y in [(self.n(0, 80), self.n(0, 60)) for _ in range(r.randint(0, 2))]])
            buses.append(b)
        return dict(coppers=words("CFreeCopperArray", None, [self.copper(None, 100) for _ in range(r.randint(0, 5))]), symbols=words("CSymbolArray", None, symbols),
            nets=words("CNetArray", None, nets), texts=words("CFreeTextArray", None, [O("CFreeText", text=r.choice(TEXTS), **self.where(100)) for _ in range(r.randint(0, 6))]),
            parts=words("CComponentInstanceArray", None, comps), defaults=r.choice([None, O("CDefaults", style=r.choice(self.styles))]), buses=words("CBusArray", None, buses), upright=r.random() < .5)

    def nets(self, pads):
        r = self.r
        pads = pads[:]
        r.shuffle(pads)
        nets = []
        for k in range(r.randint(0, 6)):
            net = O("CNet", name=r.choice(NAMES + ["N%d" % (k + 10)] * 4))
            nodes = []
            for _ in range(r.randint(0, 4)):
                if not pads: break
                q = pads.pop()
                q.node = O("CNode", net, what=q, x=q.at[0], y=q.at[1])
                nodes.append(q.node)
            for _ in range(r.randint(0, 3)):
                n = O("CNode", net, **self.spot(80))
                if nodes and r.random() < .5: n.x = r.choice(nodes).x
                j = O("CJunction", net, x=n.x, y=n.y, style=r.choice(self.dot), node=n)
                n.what = j
                nodes.append(n)
            for n in nodes:
                if r.random() < .25: n.label = O("CNetName", n, shown=r.random() < .8, **self.where(80))
            wires = []
            for a, b in zip(nodes, nodes[1:]):
                if r.random() < .15: continue
                c = O("CConnection", net, a=a, b=b)
                if r.random() < .93:
                    t = c.track = O("CTrack", c, old_schema=self.own_old, closed=False)
                    pts = [(a.x, a.y), (b.x, a.y), (b.x, b.y)] if r.random() < .8 else [(a.x, a.y), (b.x, b.y)]
                    t.points = [O("CTrackSegment", shape=t, x=x, y=y, left=True, style=r.choice(self.tracks)) for x, y in pts]
                wires.append(c)
            net.wires, net.nodes = words("CConnectionArray", net, wires), words("CNodeArray", net, nodes)
            nets.append(net)
        return nets


# ---- the compound file

def compound(streams):
    """A compound file with the streams of `streams` in its root."""
    def pad(b, n): return b + bytes(-len(b) % n)
    fat, sectors, small, mini = [], [], bytearray(), []

    def chain(data):
        data = pad(data, 512)
        first = len(sectors)
        n = len(data) // 512
        for i in range(n):
            sectors.append(data[512 * i:512 * i + 512])
            fat.append(first + i + 1 if i + 1 < n else 0xFFFFFFFE)
        return first if n else 0xFFFFFFFE

    rows = []
    for name, data in sorted(streams.items(), key=lambda x: (len(x[0]), x[0].upper())):
        if len(data) >= 4096: rows.append((name, chain(data), len(data)))
        else:
            first = len(mini)
            n = -(-len(data) // 64)
            mini.extend([first + i + 1 for i in range(n - 1)] + ([0xFFFFFFFE] if n else []))
            small.extend(pad(data, 64))
            rows.append((name, first if n else 0xFFFFFFFE, len(data)))

    def entry(name, kind, left, right, child, first, size):
        w = (name + "\0").encode("utf-16le")
        return w.ljust(64, b"\0") + struct.pack("<HBBIII", len(w), kind, 1, left, right, child) + bytes(36) + struct.pack("<IQ", first, size)

    none = 0xFFFFFFFF
    root_first = chain(bytes(small))
    folder = entry("Root Entry", 5, none, none, 1 if rows else none, root_first, len(small))
    for i, (name, first, size) in enumerate(rows):
        folder += entry(name, 2, none, i + 2 if i + 1 < len(rows) else none, none, first, size)
    folder_first = chain(folder)
    mini_first = chain(b"".join(struct.pack("<I", x) for x in mini)) if mini else 0xFFFFFFFE
    mini_count = -(-len(mini) // 128)
    if mini_count: sectors[mini_first + mini_count - 1] = sectors[mini_first + mini_count - 1][:(len(mini) * 4 - 1) % 512 + 1].ljust(512, b"\xff")
    n = 1
    while n * 128 < len(sectors) + n: n += 1
    at = len(sectors)
    fat += [0xFFFFFFFD] * n
    table = b"".join(struct.pack("<I", x) for x in fat).ljust(512 * n, b"\xff")
    head = struct.pack("<QQQHHHHHHIIIIIIIIII", 0xE11AB1A1E011CFD0, 0, 0, 0x3e, 3, 0xfffe, 9, 6, 0, 0, 0, n, folder_first, 0, 4096, mini_first, mini_count, 0xFFFFFFFE, 0)
    head += b"".join(struct.pack("<I", at + i if i < n else none) for i in range(109))
    return head + b"".join(sectors) + table


def summary(r):
    rows = [(pid, struct.pack("<II", 30, len(t) + 1) + t + b"\0") for pid, t in ((2, b"The title"), (3, b"\xe9 subject"), (4, b""), (6, b"comment")) if r.random() < .8]
    if r.random() < .8: rows.append((13, struct.pack("<IQ", 64, (11644473600 + r.randint(0, 1700000000)) * 10000000)))
    at, body, index = 8 + 8 * len(rows), b"", b""
    for pid, b in rows:
        b += bytes(-len(b) % 4)
        index += struct.pack("<II", pid, at + len(body))
        body += b
    fmtid = bytes([0xE0, 0x85, 0x9F, 0xF2, 0xF9, 0x4F, 0x68, 0x10, 0xAB, 0x91, 8, 0, 0x2B, 0x27, 0xB3, 0xD9])
    return struct.pack("<HHI16sI", 0xfffe, 0, 0x20105, bytes(16), 1) + fmtid + struct.pack("<I", 48) + struct.pack("<II", at + len(body), len(rows)) + index + body


def sheet(r, tag):
    v = r.choice(VERSIONS)
    own = v if r.random() < .8 else r.choice([x for x in VERSIONS if (x > 7999) == (v > 7999)])
    product = r.choice([1, 1, 0x943e3, 0xcf153, 0xe002e, 0x311f3])
    d = Draw(r, v, own, product)
    streams = {"\x05FileType": b"Schematic Design\nmore", "Contents": Archive(r, d.product).design(d.design(tag), v)}
    if r.random() < .5: streams["\x05SummaryInformation"] = summary(r)
    return compound(streams)


def project(r, names):
    a = Archive(r, 0)
    v = r.randint(0, 6)
    a.u32(0); a.i32(v)
    known = [False]

    def items(all):
        a.count(len(all))
        for name in all:
            if known[0]: a.u16(0x8001)
            else: a.u16(0xffff); a.u16(1); a.u16(12); a.raw(b"CProjectItem"); known[0] = True
            a.junk(4); a.text(name); a.text("")
            if v > 2: a.junk(5)
            if v == 4: a.junk(4)
            if v > 3: a.text("")
            if v > 4: a.text("x")
    items(["board.pcb"] if r.random() < .5 else [])
    items(names)
    if v > 0: items([])
    if v >= 6:
        for _ in range(11): a.text("p")
        a.i32(1); a.text("k"); a.text("v")
    return bytes(a.out)


def main():
    folder, count, seed = Path(sys.argv[1]), int(sys.argv[2]) if len(sys.argv) > 2 else 40, int(sys.argv[3]) if len(sys.argv) > 3 else 1
    folder.mkdir(parents=True, exist_ok=True)
    for k in range(count):
        r = random.Random(f"{seed}/{k}")
        if k % 5 == 4:
            home = folder / f"p{k}"
            home.mkdir(exist_ok=True)
            names = [f"Sheet{i}.sch" for i in range(r.randint(1, 3))]
            for n in names: (home / n).write_bytes(sheet(r, k))
            (home / f"{k}.prj").write_bytes(project(r, [n.upper().replace(".SCH", ".sch") if r.random() < .3 else ".\\" + n if r.random() < .2 else n for n in names]))
        else: (folder / f"{k}.sch").write_bytes(sheet(r, k))


if __name__ == "__main__":
    sys.setrecursionlimit(100000)
    main()
