"""Pack KiCad common/newstroke_font.cpp for Rust without 65k string relocations."""
import ast
import re
import struct
import sys
from pathlib import Path

assets = Path(__file__).resolve().parents[1] / "assets"
source = Path(sys.argv[1]).read_text()
glyphs = [ast.literal_eval(s).encode("ascii")
          for s in re.findall(r'^    (".*?"),', source, re.M)]
assert len(glyphs) == 65487
assert all(len(g) >= 2 and len(g) % 2 == 0 for g in glyphs)
index = bytearray()
data = bytearray()
offsets = {}
for glyph in glyphs:
    if glyph not in offsets:
        offsets[glyph] = len(data)
        data.extend(struct.pack("<H", len(glyph)))
        data.extend(glyph)
    index.extend(struct.pack("<I", offsets[glyph]))
(assets / "newstroke.bin").write_bytes(index + data)
(assets / "newstroke-license.txt").write_text(source.split("#include", 1)[0].rstrip() + "\n")
