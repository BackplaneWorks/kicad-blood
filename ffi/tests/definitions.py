"""Place a symbol whose definition is new to the sheet, through the C ABI, and
have KiCad read it. Usage: definitions.py LIB KICAD_CLI PROJECT_DIR SHEET [EXTRA_PAGE_DOC ...]"""
import ctypes as c, json, re, shutil, subprocess, sys, tempfile, uuid
from pathlib import Path

lib, cli, project, sheet = c.CDLL(str(Path(sys.argv[1]).resolve())), sys.argv[2], Path(sys.argv[3]), sys.argv[4]
U, Z = c.c_uint64, c.c_size_t
OK, SMALL, CLAIMED, DEPENDENCY = 1, -5, -14, -15

def s(text):
    raw = text.encode()
    return raw, Z(len(raw))

def halves(n): return U(n >> 64), U(n & (1 << 64) - 1)

def definition(name):
    hi, lo = U(), U()
    assert lib.kb_definition_id(*s(name), c.byref(hi), c.byref(lo)) == OK
    return hi.value << 64 | lo.value

def tx(doc, actor, *edits):
    t, rev = U(), U()
    assert lib.kb_tx_begin(doc, *s(actor), *s("place"), c.byref(t)) == OK
    for n, text in edits:
        if text is None: assert lib.kb_tx_delete(doc, t, *halves(n)) == OK
        else: assert lib.kb_tx_put(doc, t, *halves(n), *s(text)) == OK
    return lib.kb_tx_commit(doc, t, c.byref(rev))

def text(doc):
    n = U()
    assert lib.kb_doc_serialize(doc, None, Z(0), c.byref(n)) == SMALL
    buf = c.create_string_buffer(n.value)
    assert lib.kb_doc_serialize(doc, buf, Z(n.value), c.byref(n)) == OK
    return buf.raw.decode()

def netlist(root):
    out = root.with_suffix(".net")
    subprocess.run([cli, "sch", "export", "netlist", "-o", out, root], check=True, capture_output=True)
    return out.read_text()

with tempfile.TemporaryDirectory() as tmp:
    tmp = Path(tmp)
    for f in [*project.glob("*.kicad_sch"), *project.glob("*.kicad_pro")]: shutil.copy(f, tmp)
    root, path = tmp / f"{project.name}.kicad_sch", tmp / sheet
    before = netlist(root)
    source = path.read_text()
    # Copy a drawn part and its definition under a new name.
    placed = next(m for m in re.findall(r"^\t\(symbol\n.*?^\t\)", source, re.M | re.S)
                  if '(lib_name' not in m and '(reference "#' not in m).strip()
    old = re.search(r'\(lib_id "([^"]+)"\)', placed)[1]
    drawn = re.search(r'^\t\t(\(symbol "%s"\n.*?^\t\t\))' % re.escape(old), source, re.M | re.S)[1]
    name = "kb_test:Fresh"
    body = drawn.replace(f'"{old}"', f'"{name}"', 1).replace('(symbol "%s_' % old.split(":")[-1], '(symbol "Fresh_')
    part = re.sub(r'\(uuid "[^"]+"\)', lambda _: f'(uuid "{uuid.uuid4()}")', placed.replace(f'"{old}"', f'"{name}"', 1))
    part = re.sub(r'\(reference "[^"]+"\)', '(reference "KBT9")', part)
    pid = uuid.UUID(re.findall(r'^\t\t\(uuid "([^"]+)"\)', part, re.M)[0]).int
    did = definition(name)

    doc = U()
    assert lib.kb_doc_open(*s(str(path)), c.byref(doc)) == OK
    start = text(doc)
    assert start == source
    n = U()
    assert lib.kb_item_sexpr(doc, U(0), *halves(definition(old)), None, Z(0), c.byref(n)) == SMALL
    assert n.value == len(drawn.encode())
    # An area claim over the part must stop it, also when its definition comes along.
    class Region(c.Structure): _fields_ = [(k, c.c_int64) for k in ("x0", "y0", "x1", "y1")] + [("layers", U)]
    x, y = (round(float(v) * 1e6) for v in re.search(r"\(at (\S+) (\S+)", part).groups())
    token = U()
    area = Region(x - 100, y - 100, x + 100, y + 100, 0)
    assert lib.kb_claim(doc, *s("agent:c"), c.c_uint32(0), None, Z(0), c.byref(area), Z(1), U(60000), c.byref(token)) == OK
    assert tx(doc, "agent:a", (did, body), (pid, part)) == CLAIMED
    assert lib.kb_claim_release(doc, *s("agent:c"), token) == OK
    # One actor defines, another places: neither can pull the definition away.
    assert tx(doc, "agent:a", (did, body)) == OK
    assert tx(doc, "agent:b", (pid, part)) == OK
    assert lib.kb_undo(doc, *s("agent:a")) == DEPENDENCY
    assert lib.kb_set_coedit_undo(doc, 1) == OK
    # Even an overlapping definition edit must stay intact if unwinding
    # would leave the independent placement without its definition.
    assert tx(doc, "agent:c", (did, body[:-1] + "  )")) == OK
    intact = text(doc)
    assert lib.kb_undo(doc, *s("agent:a")) == DEPENDENCY and text(doc) == intact
    assert lib.kb_undo(doc, *s("agent:c")) == OK
    assert tx(doc, "", (did, None)) == DEPENDENCY
    assert lib.kb_doc_save(doc, *s(str(path))) == OK
    after = netlist(root)
    parts = lambda t: len(re.findall(r"\(comp\s", t))
    assert parts(after) == parts(before) + 1 and '"KBT9"' in after and '"Fresh"' in after
    assert lib.kb_undo(doc, *s("agent:b")) == OK and lib.kb_undo(doc, *s("agent:a")) == OK
    assert text(doc) == start
    assert lib.kb_doc_close(doc) == OK
    print(f"{sheet}: new definition placed, KiCad lists {parts(after)} parts, undone to the original text")


def board_sections(board):
    """Exercise the same document transactions Board Setup uses, without saving."""
    doc = U()
    assert lib.kb_doc_open(*s(str(board)), c.byref(doc)) == OK
    try:
        before = text(doc)
        changes = []
        after = before
        for name in ("general", "layers", "setup"):
            hi, lo = U(), U()
            assert lib.kb_section_id(*s(name), c.byref(hi), c.byref(lo)) == OK
            key = hi.value << 64 | lo.value
            assert key and key != definition(name)
            n = U()
            args = (doc, U(0), hi, lo)
            assert lib.kb_item_sexpr(*args, None, Z(0), c.byref(n)) == SMALL
            buf = c.create_string_buffer(n.value)
            assert lib.kb_item_sexpr(*args, buf, Z(n.value), c.byref(n)) == OK
            original = buf.raw.decode()
            assert original.startswith("(" + name) and before.count(original) == 1
            # Change only whitespace so each replacement remains valid for any stackup.
            replacement = original[:-1] + "  )"
            changes.append((key, replacement))
            after = after.replace(original, replacement)
        assert tx(doc, "setup", *changes) == OK
        assert text(doc) == after != before
        assert lib.kb_undo(doc, *s("setup")) == OK and text(doc) == before
        assert lib.kb_redo(doc, *s("setup")) == OK and text(doc) == after
        for raw, expected in ((b"", -13), (b"footprint", -13), (b"\xff", -2)):
            hi, lo = U(1), U(2)
            assert lib.kb_section_id(raw, Z(len(raw)), c.byref(hi), c.byref(lo)) == expected
            assert hi.value == lo.value == 0
        print("Board header sections read, committed, undone and redone")
    finally:
        assert lib.kb_doc_close(doc) == OK


board_sections(project / f"{project.name}.kicad_pcb")


def page_sections(path):
    """Apply page settings and the schematic root page in one undoable edit."""
    doc = U()
    assert lib.kb_doc_open(*s(str(path)), c.byref(doc)) == OK
    try:
        before = text(doc)
        changes = []
        sections = [
            ("paper", '(paper "A5")'),
            ("title_block", '(title_block (title "Page Ω") (comment 9 "Revision check"))'),
        ]
        if path.suffix == ".kicad_sch":
            sections.append(("sheet_instances", '(sheet_instances (path "/" (page "42")))'))
        for name, replacement in sections:
            hi, lo = U(), U()
            assert lib.kb_section_id(*s(name), c.byref(hi), c.byref(lo)) == OK
            key = hi.value << 64 | lo.value
            assert key and key != definition(name)
            n = U()
            rc = lib.kb_item_sexpr(doc, U(0), hi, lo, None, Z(0), c.byref(n))
            if rc == SMALL:
                buf = c.create_string_buffer(n.value)
                assert lib.kb_item_sexpr(doc, U(0), hi, lo, buf, Z(n.value), c.byref(n)) == OK
                assert buf.raw.startswith(("(" + name).encode()) and buf.raw.decode() in before
            else:
                assert rc == -7 and "(" + name + " " not in before
            changes.append((key, replacement))
        assert len({key for key, _ in changes}) == len(sections)
        assert tx(doc, "page", *changes) == OK
        after = text(doc)
        for key, replacement in changes:
            n = U()
            args = (doc, U(0), *halves(key))
            assert lib.kb_item_sexpr(*args, None, Z(0), c.byref(n)) == SMALL
            buf = c.create_string_buffer(n.value)
            assert lib.kb_item_sexpr(*args, buf, Z(n.value), c.byref(n)) == OK
            assert buf.raw.decode() == replacement and after.count(replacement) == 1
        assert lib.kb_undo(doc, *s("page")) == OK and text(doc) == before
        assert lib.kb_redo(doc, *s("page")) == OK and text(doc) == after
        key = changes[0][0]
        assert tx(doc, "agent:b", (key, '(paper "A3")')) == OK
        latest = text(doc)
        assert lib.kb_undo(doc, *s("page")) == DEPENDENCY
        assert lib.kb_set_coedit_undo(doc, 1) == OK
        assert lib.kb_undo(doc, *s("page")) == OK and text(doc) == before
        args = (doc, *s("agent:b"), 1)
        assert lib.kb_notices(*args, None, Z(0), c.byref(n)) == SMALL
        buf = c.create_string_buffer(n.value)
        assert lib.kb_notices(*args, buf, Z(n.value), c.byref(n)) == OK
        notice, = json.loads(buf.raw)
        assert notice["kind"] == "undo_took_back" and notice["by"] == "page"
        assert notice["seq"] == 4 and notice["because"] == notice["description"] == "place"
        assert lib.kb_redo(doc, *s("agent:b")) == OK and text(doc) == latest
        assert lib.kb_set_coedit_undo(doc, 0) == OK
        assert lib.kb_undo(doc, *s("page")) == DEPENDENCY
        # A failed undo produced no event. Branch after undoing revision 8.
        assert lib.kb_undo(doc, *s("agent:b")) == OK
        assert tx(doc, "agent:b", (key, '(paper "A2")')) == OK
        args = (doc, U(0), 0)
        assert lib.kb_changes(*args, None, Z(0), c.byref(n)) == SMALL
        buf = c.create_string_buffer(n.value)
        assert lib.kb_changes(*args, buf, Z(n.value), c.byref(n)) == OK
        page = json.loads(buf.raw)
        assert page["revision"] == 10 and not page["lost"]
        rows = page["changes"]
        assert [e["replay_of"] for e in rows] == [0, 1, 2, 0, 4, 3, 6, 5, 8, 0]
        assert [e["revision"] for e in rows if e["redo"]] == [3, 7, 8]
        assert [e["revision"] for e in rows if e["redo_cleared"]] == [10]
        assert all(e["undo"] == bool(e["replay_of"]) for e in rows)
        print(f"{path.name}: {len(sections)} page sections, overlapping co-edit and replay metadata passed")
    finally:
        assert lib.kb_doc_close(doc) == OK


page_sections(project / f"{project.name}.kicad_pcb")
page_sections(project / f"{project.name}.kicad_sch")
page_sections(project / sheet)
for extra in sys.argv[5:]:
    page_sections(Path(extra))
