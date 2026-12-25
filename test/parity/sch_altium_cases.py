#!/usr/bin/env python3
"""Random Altium schematics as text, for `sch_import_diff.py`.

    sch_altium_cases.py FOLDER [COUNT] [SEED]     makes FOLDER/<n>/top.SchDoc with the sheets below it
    sch_altium_cases.py FOLDER --from FILE...     writes the records of binary sheets as text

Every record KiCad's importer draws comes up, with the odd values that files have: fractions, turns, mirrored parts,
units, body styles, fills, ports on wires and buses, harnesses, sheets of several pages, missing and cyclic sheets."""
import random, re, sys
from pathlib import Path

HEAD = "|HEADER=Protel for Windows - Schematic Capture Ascii File Version 5.0|WEIGHT=%d"
WORDS = ["GND", "VCC", "D\\+\\", "A[0..3]", "net 1", "CLK", "R\\S\\T\\", "=Title", "='P '+SheetNumber+'/'+SheetTotal", "=Value", "=Comment", "", "a,b", "x{y}", "${Z}", "µF ±5%"]


class Sheet:
    def __init__(self, r):
        self.r, self.rows = r, []

    def add(self, kind, **k):
        self.rows.append(f"|RECORD={kind}" + "".join(f"|{n.replace('_DOT_', '.')}={v}" for n, v in k.items() if v is not None))
        return len(self.rows) - 1

    def n(self, a=0, b=100):
        return self.r.randint(a, b) * 10

    def spot(self, name="Location"):
        k = {f"{name}_DOT_X": self.n(), f"{name}_DOT_Y": self.n(0, 80)}
        if self.r.random() < .15:
            k[f"{name}_DOT_X_Frac"] = self.r.choice([50000, 33333, 99999])
        return k

    def color(self):
        return self.r.choice([0, 128, 8388608, 16711680, 255, 12632256, 11599871, 65280])

    def flag(self, p=.5):
        return "T" if self.r.random() < p else None

    def points(self, a, b):
        k = {"LocationCount": self.r.randint(a, b)}
        for i in range(1, k["LocationCount"] + 1):
            k[f"X{i}"], k[f"Y{i}"] = self.n(), self.n(0, 80)
        return k

    def shape(self, owner):
        r = self.r
        part = dict(owner or {})
        k = dict(Color=self.color(), AreaColor=self.color(), IsSolid=self.flag(), Transparent=self.flag(.2), LineWidth=r.choice([None, 0, 1, 2, 3]))
        kind = r.choice([4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 28, 209])
        if kind == 4:
            self.add(4, **part, **self.spot(), Text=r.choice(WORDS), Orientation=r.choice([None, 1, 2, 3]), Justification=r.randint(0, 8), FontID=r.randint(1, 3), Color=self.color())
        elif kind == 5:
            self.add(5, **part, **self.points(4, 4) if r.random() < .6 else self.points(5, 8), **k)
        elif kind == 6:
            self.add(6, **part, **self.points(2, 6), LineStyle=r.choice([None, 1, 2, 3]), **k)
        elif kind == 7:
            self.add(7, **part, **self.points(3, 7), **k)
        elif kind in (8, 9, 10, 11, 12):
            k2 = dict(Radius=r.randint(1, 20) * 5, StartAngle=r.choice(["0.000", "90.000", "33.500", None]), EndAngle=r.choice(["180.000", "360.000", "271.250", "90.000"]))
            if kind in (8, 11):
                k2["SecondaryRadius"] = r.choice([k2["Radius"], r.randint(1, 20) * 5])
            if kind == 10:
                k2 = {"Corner_DOT_X": self.n(), "Corner_DOT_Y": self.n(0, 80), "CornerXRadius": r.choice([None, 10, 20]), "CornerYRadius": r.choice([10, 20])}
            self.add(kind, **part, **self.spot(), **k2, **k)
        elif kind in (13, 14):
            self.add(kind, **part, **self.spot(), **self.spot("Corner"), LineStyle=r.choice([None, 1, 2]), **k)
        else:
            self.add(kind, **part, **self.spot(), **self.spot("Corner"), Text="one~1two" if r.random() < .5 else r.choice(WORDS), Alignment=r.randint(1, 3), ShowBorder=self.flag(), WordWrap=self.flag(), FontID=r.randint(1, 3), TextColor=self.color(), Color=self.color(), AreaColor=self.color(), IsSolid=self.flag())

    def part(self, i):
        r = self.r
        units, styles = r.choice([1, 1, 1, 2, 3]), r.choice([1, 1, 1, 2])
        name = r.choice(["RES", "CAP", "IC/1", "Q:2"])
        at = self.add(1, LibReference=name, ComponentDescription=r.choice(["a part", "another", None]), PartCount=units + 1, DisplayModeCount=styles, OwnerPartId=-1, **self.spot(),
                      Orientation=r.choice([None, 1, 2, 3]), IsMirrored=self.flag(.3), CurrentPartId=r.randint(1, units), DisplayMode=r.choice([None, styles - 1]), SourceLibraryName=r.choice(["my.SchLib", "x y.IntLib", None]))
        for n in range(r.randint(1, 5)):
            own = dict(OwnerIndex=at, OwnerPartId=r.randint(1, units), OwnerPartDisplayMode=r.choice([None, None, styles - 1]))
            self.add(2, **own, **self.spot(), Name=r.choice(["A", "B\\", "", "IN+"]), Designator=r.choice([str(n + 1), "A1", ""]), PinLength=r.choice([10, 20, 30, None]),
                     PinConglomerate=r.randint(0, 63), Electrical=r.randint(0, 7), Symbol_InnerEdge=r.choice([None, 3]), Symbol_OuterEdge=r.choice([None, 1, 4, 17]), Symbol_Inner=r.choice([None, 5, 10]))
        for _ in range(r.randint(0, 4)):
            self.shape(dict(OwnerIndex=at, OwnerPartId=r.choice([-1, 1, units]), OwnerPartDisplayMode=r.choice([None, styles - 1])))
        self.add(34, OwnerIndex=at, OwnerPartId=-1, **self.spot(), Name="Designator", Text=r.choice([f"R{i}", f"U{i}", "C?"]), Orientation=r.choice([None, 1, 2, 3]), Justification=r.randint(0, 8), IsHidden=self.flag(.2), FontID=1, Color=self.color())
        for n in range(r.randint(0, 4)):
            self.add(41, OwnerIndex=at, OwnerPartId=-1, **self.spot(), Name=r.choice(["Comment", "Value", "Tolerance", "", "Description"]), Text=r.choice(WORDS), IsHidden=self.flag(.4), ShowName=self.flag(.2), Orientation=r.choice([None, 1]), Justification=r.randint(0, 8))
        for n in range(r.randint(0, 2)):
            j = self.add(44, OwnerIndex=at)
            self.add(45, OwnerIndex=j, ModelName=r.choice(["0402", "SOT-23"]), DatafileEntity0="lib", ModelType="PCBLIB", IsCurrent=self.flag(.7))

    def text(self):
        return ("\r\n".join([HEAD % len(self.rows)] + self.rows) + "\r\n").encode("cp1252")


def sheet(r, others):
    s = Sheet(r)
    s.add(31, FontIdCount=3, Size1=10, FontName1="Times New Roman", Size2=16, Bold2="T", Italic2="T", FontName2="Arial", Size3=8, FontName3="Arial", UseMBCS="T",
          SheetStyle=r.choice([None, 1, 5, 17]), WorkspaceOrientation=r.choice([None, 1]), UseCustomSheet=s.flag(.2), CustomX=1200, CustomY=900)
    for n, v in (("Title", ["Top", "*", "=Name"]), ("SheetNumber", ["1", "*", "7"]), ("Revision", ["B", "*"]), ("Name", ["n", "*"]), ("CompanyName", ["c&d"]), ("Date", ["2020-01-02"])):
        if r.random() < .5:
            s.add(41, OwnerPartId=-1, Name=n, Text=r.choice(v))
    todo = []
    for i in range(r.randint(1, 8)):
        todo.append(lambda i=i: s.part(i))
    for _ in range(r.randint(0, 10)):
        todo.append(lambda: s.shape(None if r.random() < .5 else dict(OwnerPartId=-1)))
    for _ in range(r.randint(2, 14)):
        todo.append(lambda: s.add(r.choice([27, 27, 27, 26]), OwnerPartId=-1, LineWidth=r.choice([1, 2, 3]), Color=s.color(), **straight(s)))
    for _ in range(r.randint(0, 5)):
        todo.append(lambda: s.add(25, OwnerPartId=-1, **s.spot(), Text=r.choice(WORDS), Orientation=r.choice([None, 1, 2, 3]), Justification=r.randint(0, 8)))
        todo.append(lambda: s.add(17, OwnerPartId=-1, **s.spot(), Text=r.choice(["GND", "VCC", "+5V", "V\\IN\\"]), Style=r.choice([None, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10]), Orientation=r.choice([None, 1, 2, 3]), ShowNetName=s.flag(.8)))
        todo.append(lambda: s.add(29, OwnerPartId=-1, **s.spot()))
        todo.append(lambda: s.add(22, OwnerPartId=-1, **s.spot(), IsActive="T", SuppressAll=r.choice(["T", "F"])))
        todo.append(lambda: s.add(37, OwnerPartId=-1, **s.spot(), **s.spot("Corner"), Color=0))
    for _ in range(r.randint(0, 6)):
        todo.append(lambda: port(s))
    r.shuffle(todo)
    for t in todo:
        t()
    for f in others:
        at = s.add(15, OwnerPartId=-1, **s.spot(), XSize=s.n(5, 20), YSize=s.n(5, 20), Color=s.color(), AreaColor=s.color(), IsSolid=s.flag())
        for n in range(r.randint(0, 3)):
            s.add(16, OwnerIndex=at, Side=r.choice([None, 1, 2, 3]), IOType=r.choice([None, 1, 2, 3]), DistanceFromTop=r.randint(0, 8), Name=r.choice(["GND", "p", "D[0..3]"]), HarnessType=r.choice([None, None, "H"]))
        s.add(32, OwnerIndex=at, **s.spot(), Text=r.choice(["Block", "Other", ""]) + r.choice(["", "1"]))
        s.add(33, OwnerIndex=at, **s.spot(), Text=f)
    if r.random() < .5:
        for _ in range(r.randint(1, 2)):
            x, y = s.n(), s.n(0, 80)
            s.add(215, OwnerPartId=-1, Location_DOT_X=x, Location_DOT_Y=y, XSize=50, YSize=80, PrimaryConnectionPosition=40)
            for n in range(r.randint(0, 3)):
                s.add(216, Side=r.choice([None, 1]), DistanceFromTop=n + 1, Name=f"S{n}")
            s.add(217, Text="H")
            if r.random() < .7:
                s.add(218, OwnerPartId=-1, LocationCount=2, X1=x + r.choice([0, 50]), Y1=y - 40, X2=x + 200, Y2=y - 40, LineWidth=1)
    return s.text()


def straight(s):
    k = s.points(2, 5)
    for i in range(2, k["LocationCount"] + 1):
        same = s.r.choice("XY")
        k[f"{same}{i}"] = k[f"{same}{i - 1}"]
    return k


def port(s):
    lines = [l for l in s.rows if l.startswith(("|RECORD=27", "|RECORD=26"))]
    at = s.spot()
    if lines and s.r.random() < .8:
        l = s.r.choice(lines)
        at = {"Location_DOT_X": re.search(r"\|X1=(\d+)", l).group(1), "Location_DOT_Y": re.search(r"\|Y1=(\d+)", l).group(1)}
    s.add(18, OwnerPartId=-1, **at, Width=s.n(2, 9), Height=10, Style=s.r.randint(0, 7), IOType=s.r.choice([None, 1, 2, 3]), Name=s.r.choice(["GND", "p", "D[0..3]", "x\\"]), HarnessType=s.r.choice([None, None, None, "H"]))


def main():
    folder = Path(sys.argv[1])
    if "--from" in sys.argv:
        folder.mkdir(parents=True, exist_ok=True)
        for f in map(Path, sys.argv[3:]):
            rows = [m.decode("cp1252", "replace").strip("\0") for m in re.findall(rb"\|(?:RECORD|HEADER)=[^\0]*", f.read_bytes())]
            rows = [r.replace("\r", " ").replace("\n", " ") for r in rows if r.startswith("|RECORD")]
            (folder / f.name).write_bytes(("\r\n".join([HEAD % len(rows)] + rows) + "\r\n").encode("cp1252", "replace"))
        return
    count, seed = int(sys.argv[2]) if len(sys.argv) > 2 else 40, int(sys.argv[3]) if len(sys.argv) > 3 else 1
    for n in range(count):
        r = random.Random(seed * 100003 + n)
        d = folder / str(n)
        d.mkdir(parents=True, exist_ok=True)
        some = []
        if n % 2:
            some = r.choice([["a.SchDoc"], ["a.SchDoc", "b.SchDoc"], ["a.SchDoc;b.SchDoc"], ["a.SchDoc", "gone.SchDoc"], ["a.SchDoc", "a.SchDoc"], ["top.SchDoc", "b.SchDoc"]])
        (d / "top.SchDoc").write_bytes(sheet(r, some))
        for f in {x for s in some for x in s.split(";")} - {"gone.SchDoc", "top.SchDoc"}:
            (d / f).write_bytes(sheet(r, ["top.SchDoc"] if r.random() < .1 else []))


if __name__ == "__main__":
    main()
