"""Operations on open documents, judged by kicad-cli: live.py LIB BOARD.kicad_pcb [seed]
The project is copied; nothing in it is written. Needs KICAD_CLI."""
import difflib, random, re, shutil, sys
from collections import Counter
from pathlib import Path
from kb import *

lib, src = Lib(sys.argv[1]), Path(sys.argv[2]).resolve()
rnd = random.Random(int(sys.argv[3]) if len(sys.argv) > 3 else 1)
share = Path(CLI).resolve().parent.parent / 'share/kicad'
VARS = {'KICAD10_FOOTPRINT_DIR': str(share / 'footprints'), 'KICAD10_TEMPLATE_DIR': str(share / 'template'),
        'KICAD11_FOOTPRINT_DIR': str(share / 'footprints'), 'BACKPLANE_KICAD_LIBRARY': str(share / 'backplane-library')}
TABLES = [str(p) for p in [Path.home() / '.config/kicad/10.99/fp-lib-table'] if p.exists()]
name = src.stem


def cli(*args):
    r = subprocess.run([CLI, *map(str, args)], capture_output=True, text=True)
    assert r.returncode in (0, 5), r.stderr
    return r


def copy_project(to):
    for f in src.parent.rglob('*.kicad_sch'):
        if 'backup' in str(f): continue
        t = to / f.relative_to(src.parent)
        t.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy(f, t)
    for f in src.parent.iterdir():
        if f.suffix in ('.kicad_pro', '.kicad_dru', '.kicad_pcb', '.kicad_sym') or f.name.endswith('lib-table'): shutil.copy(f, to / f.name)
        elif f.suffix == '.pretty': (to / f.name).symlink_to(f)


def drc(board, *more):
    out = board.with_suffix('.drc.json')
    cli('pcb', 'drc', '--format', 'json', '--severity-all', *more, '-o', out, board)
    return json.loads(out.read_text())


def cbor(b, i=0):
    m, n = b[i] >> 5, b[i] & 31
    i += 1
    if m == 7: return {20: False, 21: True, 22: None}[n], i
    if n >= 24:
        k = 1 << (n - 24)
        n, i = int.from_bytes(b[i:i + k], 'big'), i + k
    if m == 0: return n, i
    if m == 1: return -1 - n, i
    if m == 3: return b[i:i + n].decode(), i + n
    out = []
    for _ in range(n * (2 if m == 5 else 1)):
        v, i = cbor(b, i)
        out.append(v)
    return (dict(zip(out[::2], out[1::2])) if m == 5 else out), i


def unpack(b):
    assert b[:4] == b'KBSC'
    ver, kind, delta, rev, base, ni, np, nq, nl, nr, ns = struct.unpack_from('<IIIQQIIIIII', b, 4)
    assert ver == 1
    at = 56
    items = [struct.unpack_from('<QQ6qIIii8I', b, at + 112 * k) for k in range(ni)]
    at += 112 * ni
    prims = [struct.unpack_from('<IiII7qII', b, at + 80 * k) for k in range(np)]
    at += 80 * np
    pts = struct.unpack_from(f'<{2 * nq}q', b, at)
    at += 16 * nq
    layers = [struct.unpack_from('<iIII', b, at + 16 * k) for k in range(nl)]
    at += 16 * nl
    removed = [struct.unpack_from('<QQ', b, at + 16 * k) for k in range(nr)]
    s = b[at + 16 * nr:]
    assert len(s) == ns
    uid = lambda h, l: str(uuid.UUID(int=h << 64 | l)) if h or l else ''
    word = lambda o, n: s[o:o + n].decode()
    I = [dict(uuid=uid(t[0], t[1]), kind=t[8], parent=None if t[9] == 2**32 - 1 else t[9], layer=t[10], angle=t[11], at=list(t[6:8]),
              box=list(t[2:6]), name=word(t[14], t[15]), net=word(t[16], t[17]), flags=t[18]) for t in items]
    P = []
    for q in prims:
        p = dict(kind=q[0], layer=q[1], item=q[2], flags=q[3], width=q[10], xy=list(q[4:10]))
        if q[0] == 5: p['text'] = word(q[11], q[12])
        elif q[0] in (4, 6, 7): p['points'] = list(pts[2 * q[11]:2 * (q[11] + q[12])])
        P.append(p)
    return dict(kind=kind, revision=rev, base=base, delta=bool(delta), layers=[dict(id=l[0], kind=l[1], name=word(l[2], l[3])) for l in layers],
                items=I, prims=P, removed=[uid(*r) for r in removed])


def trees(s):
    """Top-level items by uuid, each with all it draws, in an order of its own."""
    root, out = [], {}
    for i, t in enumerate(s['items']): root.append(i if t['parent'] is None else root[t['parent']])
    rows = [[] for _ in s['items']]
    for i, t in enumerate(s['items']): rows[root[i]].append(json.dumps({**t, 'parent': None}, sort_keys=True))
    for p in s['prims']: rows[root[p['item']]].append(json.dumps({**p, 'item': 0}, sort_keys=True))
    for i, r in enumerate(rows):
        if r: out.setdefault(s['items'][i]['uuid'], []).append(sorted(r))
    return out


def scenes(doc):
    whole = unpack(doc.scene(1))
    text = json.loads(doc.scene(2))
    assert text == whole, 'JSON and binary differ'
    val, end = cbor(raw := doc.scene(3))
    assert end == len(raw) and val == whole, 'CBOR and binary differ'
    mirror, rev = trees(whole), whole['revision']
    text = doc.text()
    seg = re.findall(r'\n\t\((segment|via)\n.*?\(uuid "([^"]+)"\)', text, re.S)
    parts = [i['uuid'] for i in whole['items'] if i['kind'] == 1]
    small = 0
    def step():
        nonlocal rev, small
        raw = doc.scene(1, rev)
        d = unpack(raw)
        small = max(small, len(raw))
        assert d['delta'] and d['base'] == rev
        for u in d['removed']: mirror.pop(u, None)
        for u, r in trees(d).items(): mirror[u] = r
        rev = d['revision']
        assert mirror == trees(unpack(doc.scene(1))), 'delta does not give the whole scene'
    for u in [s[1] for s in rnd.sample(seg, 2)]:
        tx = doc.begin()
        doc.delete(tx, u)
        doc.commit(tx)
        step()
    tx = doc.begin()
    assert lib.c.kb_tx_move(doc.h, tx, *ids(rnd.choice(parts)), C.c_int64(1_270_000), C.c_int64(0)) == 1
    doc.commit(tx)
    step()
    for _ in range(3):
        assert doc.undo() == 1
        step()
    assert doc.text() == text
    print(f'  scene: {len(whole["items"])} items the same in 3 formats, 6 deltas exact, at most {small} bytes')


def strokes(doc):
    class T(C.Structure): _fields_ = [(k, C.c_uint32) for k in ('prim', 'first', 'count', 'pad')]
    class R(C.Structure): _fields_ = [('first', C.c_uint32), ('count', C.c_uint32)]
    class P(C.Structure): _fields_ = [('x', C.c_int64), ('y', C.c_int64)]
    class Y(C.Structure): _fields_ = [(k, C.c_int64) for k in ('width', 'height', 'thick', 'angle', 'spacing')] + [('flags', C.c_uint32), ('pad', C.c_uint32)]
    n = [U64() for _ in range(3)]
    f = lib.c.kb_scene_strokes
    assert f(doc.h, None, SZ(0), None, SZ(0), None, SZ(0), *map(C.byref, n)) == SMALL
    t, r, p = (T * n[0].value)(), (R * n[1].value)(), (P * n[2].value)()
    assert f(doc.h, t, SZ(len(t)), r, SZ(len(r)), p, SZ(len(p)), *map(C.byref, n)) == 1
    prims = unpack(doc.scene(1))['prims']
    assert [x.prim for x in t] == [i for i, q in enumerate(prims) if q['kind'] == 5]
    assert all(x.count for x in t if prims[x.prim]['text'].strip()), 'a text without strokes'
    def draw(s):
        a, b, u, v = (R * 4096)(), (P * 65536)(), U64(), U64()
        s = s.encode()
        rc = lib.c.kb_text_strokes(s, SZ(len(s)), C.c_int64(0), C.c_int64(0), C.byref(Y(10**6, 10**6, 150000, 0, 0, 8, 0)), a, SZ(4096), b, SZ(65536), C.byref(u), C.byref(v))
        assert rc == 1
        return [(b[i].x, b[i].y) for i in range(v.value)]
    for c in '—·±Ωµ°→←αβπ漢字é№': assert draw(c) and draw(c) != draw('?'), c
    assert draw('~{EN}') != draw('EN') != draw('_{EN}')
    print(f'  strokes: {len(t)} texts, {len(p)} points')


def ratsnest(doc, tmp):
    """Cut tracks; the airwires are as many as KiCad's missing connections."""
    text = doc.text()
    seg = [m[1] for m in re.finditer(r'\n\t\(segment\n.*?\(uuid "([^"]+)"\)', text, re.S)]
    doc.apply([dict(uuid=u, sexpr=None) for u in rnd.sample(seg, min(40, len(seg)))])
    b = tmp / f'{name}.kicad_pcb'
    b.write_text(doc.text())
    mine, theirs = doc.op('QueryRatsnest'), drc(b)['unconnected_items']
    assert mine['unrouted_count'] == len(mine['airwires']) == len(theirs) > 0, (mine['unrouted_count'], len(theirs))
    live = doc.op('PcbRunDrc')
    assert sum(v['code'] == 'unconnected_items' for v in live['violations']) == len(theirs), 'unsaved edits not checked'
    assert doc.undo() == 1 and doc.text() == text
    print(f'  ratsnest: {len(theirs)} airwires after cutting 40 tracks, as KiCad')


def preview(doc, **req):
    """route.board_hits, whose `path` is the lane and not a file; None when refused."""
    a, b, n = b'route.board_hits', json.dumps(req).encode(), U64()
    f = lib.c.kb_doc_engine_dispatch
    if f(doc.h, a, SZ(len(a)), b, SZ(len(b)), None, SZ(0), C.byref(n)) not in (1, SMALL): return None
    return json.loads(lib.sized(f, doc.h, a, SZ(len(a)), b, SZ(len(b))))


def kept_check(doc, tmp):
    """A check kept from the last revision says what a fresh one does."""
    import time
    side = lambda end: (tmp / (name + end)).read_text() if (tmp / (name + end)).exists() else ''
    ask = dict(project=side('.kicad_pro'), rules=side('.kicad_dru'))
    text = doc.text()
    def both(**more):
        t = time.monotonic()
        mine = doc.op('PcbRunDrc', **ask, **more)
        t = time.monotonic() - t
        f = tmp / f'fresh.kicad_pcb'
        f.write_text(doc.text())
        new = Doc(lib, f)
        theirs = new.op('PcbRunDrc', **ask, **more)
        new.close()
        rows = lambda r: sorted(json.dumps({k: x for k, x in v.items() if k != 'revision'}, sort_keys=True) for v in r['violations'])
        assert mine['ok'] and rows(mine) == rows(theirs), (len(mine['violations']), len(theirs['violations']))
        return t, len(mine['violations'])
    first, _ = both()
    calls = [json.dumps(doc.op('PcbRunDrc', **ask)['violations'], sort_keys=True) for _ in range(2)]
    assert calls[0] == calls[1]
    again, _ = both()
    segs = re.findall(r'\n\t(\((?:segment|via)\n.*?\(uuid "([^"]+)"\).*?\n\t\))', text, re.S)
    counts, steps = [], 0
    for sexpr, uid in rnd.sample(segs, 3):
        doc.apply([dict(uuid=uid, sexpr=shifted(sexpr, 0.35, 0.2))])
        steps += 1
        counts.append(both()[1])
    doc.apply([dict(uuid=rnd.choice(segs)[1], sexpr=None)])
    counts.append(both()[1])
    x, y = map(float, re.search(r'\((?:start|at) (\S+) (\S+)\)', segs[0][0]).groups())
    both(dirty_bbox_nm=dict(min_x=int(x * 1e6) - 3_000_000, min_y=int(y * 1e6) - 3_000_000, max_x=int(x * 1e6) + 3_000_000, max_y=int(y * 1e6) + 3_000_000))
    for _ in range(steps + 1): assert doc.undo() == 1
    both()
    assert doc.text() == text
    print(f'  kept check: {counts} findings after each edit as a fresh check; first {first * 1e3:.0f} ms, again {again * 1e3:.1f} ms')


def shifted(sexpr, dx, dy):
    return re.sub(r'\((start|end|at) (\S+) (\S+)\)', lambda m: f'({m[1]} {float(m[2]) + dx:.6f} {float(m[3]) + dy:.6f})', sexpr)


def moved_preview(doc, tmp):
    """After a moved track or via, previews answer as on the board read anew."""
    text = doc.text()
    segs = re.findall(r'\n\t(\((?:segment|via)\n.*?\(uuid "([^"]+)"\).*?\n\t\))', text, re.S)
    pick = rnd.sample([x for x in segs if x[0].startswith('(segment')], 3) + rnd.sample([x for x in segs if x[0].startswith('(via')], 2)
    def hits(d, x, y):
        leg = lambda a, b: dict(a=dict(x=a[0], y=a[1]), b=dict(x=b[0], y=b[1]), trace=dict(net=0, width=200000, layers=1))
        q = [leg((x - 2_000_000, y), (x + 2_000_000, y)), leg((x + 2_000_000, y), (x + 2_000_000, y + 1_500_000))]
        return sorted(h['uuid'] for h in preview(d, net='', copper=150000, edge=200000, hole=200000, path=q))
    seen = 0
    for i, (sexpr, uid) in enumerate(pick):
        x, y = (round(float(v) * 1e6) for v in re.search(r'\((?:start|at) (\S+) (\S+)\)', sexpr).groups())
        spots = [(x, y), (x + 5_000_000, y - 4_000_000), (x + 5_350_000, y - 4_000_000)]
        for p in spots: hits(doc, *p)
        doc.apply([dict(uuid=uid, sexpr=shifted(sexpr, 5, -4))])
        f = tmp / 'fresh.kicad_pcb'
        f.write_text(doc.text())
        new = Doc(lib, f)
        for p in spots:
            a, b = hits(doc, *p), hits(new, *p)
            assert a == b, (uid, p, set(a) ^ set(b))
            seen += uid in a
        new.close()
    for _ in pick: assert doc.undo() == 1
    assert doc.text() == text
    print(f'  moved preview: {len(pick)} moves, 15 answers as on a board read anew, {seen} name the moved item')


def shove(tmp):
    """Two lanes push one crossing track, protected nets stay."""
    f = tmp / 'shove.kicad_pcb'
    seg = lambda x1, y1, x2, y2, net, n: f'(segment (start {x1} {y1}) (end {x2} {y2}) (width 0.25) (layer "F.Cu") (net "{net}") (uuid "{n}0000000-0000-4000-8000-000000000000"))'
    f.write_text('(kicad_pcb (version 20261031) (generator "t") (layers (0 "F.Cu" signal) (2 "B.Cu" signal))\n'
                 + '\n'.join([seg(5, 2, 5, 8, 'B', 1), seg(1, 5, 3, 5, 'A', 2), seg(1, 6, 3, 6, 'C', 3)]) + ')\n')
    doc = Doc(lib, f)
    lane = lambda y: [dict(a=dict(x=3_000_000, y=y), b=dict(x=7_000_000, y=y), trace=dict(net=0, width=250000, layers=1))]
    ask = dict(shove=True, net='A', mate_net='C', mate_gap=750000, copper=200000, edge=200000, hole=200000, margin=4_000_000, path=lane(5_000_000), mate_path=lane(6_000_000))
    r = preview(doc, **ask)
    assert len(r['path']) == 2 and r['replaced'] == ['10000000-0000-4000-8000-000000000000'] and r['displaced'], r
    nets_ = {p['trace']['net'] for p in r['path']}
    assert len(nets_) == 2 and not nets_ & {p['trace']['net'] for p in r['displaced']}
    for bad in (dict(mate_gap=750001), dict(mate_net='A'), dict(mate_net='unknown')):
        assert preview(doc, **dict(ask, **bad)) is None, bad
    doc.close()
    print('  shove: two lanes, the crossing track moved, three bad requests refused')


def plan(doc):
    """A plan is verified against the board as it is now, never on its word."""
    text = doc.text()
    cuts = re.findall(r'\n\t\(segment\n(?:\t\t.*\n)*?\t\t\(net "([^"]+)"\)\n\t\t\(uuid "([^"]+)"\)', text)
    assert cuts
    open_nets, tries = set(), rnd.sample(cuts, min(12, len(cuts)))
    for net, uid in tries:
        doc.apply([dict(uuid=uid, sexpr=None)])
        if any(a['net'] == net for a in doc.op('QueryRatsnest', nets=[net])['airwires']): open_nets.add((net, uid))
        doc.undo()
        if open_nets: break
    (net, uid), = open_nets
    now = dict(groups=[dict(id='g-1', name='one', nets=[net]), dict(id='g-2', name='two', nets=['no such net'])])
    def group(**limits):
        p = json.loads(json.dumps(now)); p['groups'][0].update(limits)
        r = doc.op('plan.verify', current=p)
        assert 'reports' in r, r
        return r, {g['group_id']: g for g in r['reports']}
    r, g = group()
    drc = [v for v in doc.op('PcbRunDrc')['violations'] if v['severity'] == 'error' and not v.get('excluded')]
    assert g['g-1']['unrouted'] == 0 and g['g-1']['drc'] <= len(drc) and g['g-1']['ok'] == (g['g-1']['drc'] == 0)
    assert g['g-1']['max_length_mm'] > 0 and not g['g-2']['ok'], g
    owner = {t['uuid']: t['net'] for t in unpack(doc.scene(1))['items'] if t['net']}
    hurt = sorted({owner[u] for v in drc if v['code'] != 'unconnected_items' for u in v['uuids'] if u in owner})
    if hurt:
        g2 = doc.op('plan.verify', current=dict(groups=[dict(id='g', nets=hurt[:1])]))
        assert g2['reports'][0]['drc'] > 0 and not g2['verified'], (hurt, g2['reports'])
    assert not group(max_length=g['g-1']['max_length_mm'] / 2)[1]['g-1']['ok'], 'too long, yet verified'
    doc.apply([dict(uuid=uid, sexpr=None)])
    r, g = group()
    assert g['g-1']['unrouted'] >= 1 and not g['g-1']['ok'] and not r['verified'], 'cut net verified'
    doc.undo()
    assert doc.text() == text
    d = doc.op('plan.get_derived', plan=now)
    layers = re.findall(r'^\t\t\(\d+ "([^"]+\.Cu)"', text, re.M)
    assert sorted(d['stackup_layers']) == sorted(layers) and d['stackup_layers'][0] == 'F.Cu' and d['stackup_layers'][-1] == 'B.Cu', (d['stackup_layers'], layers)
    assert [i['item_a'] for i in d['issues'] if i['kind'] == 'missing_net'] == ['g-2'], d['issues']
    assert not lib.engine('plan.route_step', dict(current=now))['ok'] and not lib.engine('plan.verify', dict(current=now))['ok']
    assert 'plan' in lib.engine('plan.propose', dict(current={}, proposal=now))
    print('  plan: verified on real copper, a cut net and an unknown net are not' + (f'; nor {hurt[0]}, which breaks a rule' if hurt else ''))


def route(doc):
    text = doc.text()
    for m in re.finditer(r'\n\t\(segment\n\t\t\(start (\S+) (\S+)\)\n\t\t\(end (\S+) (\S+)\)\n\t\t\(width (\S+)\)\n\t\t\(layer "([^"]+)"\)\n\t\t\(net "([^"]+)"\)\n\t\t\(uuid "([^"]+)"\)', text):
        x = [round(float(v) * 1e6) for v in m.groups()[:5]]
        if abs(x[0] - x[2]) + abs(x[1] - x[3]) > 2_000_000: break
    leg = dict(a=dict(x=x[0], y=x[1]), b=dict(x=x[2], y=x[3]), width=x[4], layer=m[6])
    tx = doc.begin('agent')
    ask = dict(tx=tx.value, net=m[7], legs=[leg], remove=[m[8]])
    r = doc.op('route.stage', **ask)
    assert r['ok'] and len(r['uuids']) == 1, r
    other = next(n for n in re.findall(r'\(net "([^"]+)"\)', text) if n != m[7])
    bad = doc.op('route.stage', **dict(ask, net=other, remove=[]))
    assert not bad['ok'] and m[8] in bad['hits'], bad
    via = dict(a=leg['a'], b=leg['a'], width=600000, drill=300000)
    assert doc.op('route.stage', **dict(ask, legs=[via], remove=[], force=True))['ok']
    doc.commit(tx)
    now = doc.text()
    assert m[8] not in now and now.count('(segment') == text.count('(segment') and now.count('(via') == text.count('(via') + 1
    assert doc.undo('agent') == 1 and doc.text() == text
    print('  route: staged, foreign copper refused, one undo step')


def update(tmp):
    """Break a board every way an update mends, mend it, and ask KiCad."""
    b, sch = tmp / f'{name}.kicad_pcb', str(tmp / f'{name}.kicad_sch')
    ask = dict(schematic=sch, tables=TABLES, vars=VARS, delete_extra_footprints=True, override_locks=True)
    doc = Doc(lib, b)
    calm = doc.op('PcbUpdateFromSchematic', **ask)
    assert calm['ok'] and not calm['edits'], ('an equal board is changed', calm.get('error'), calm.get('changes', [])[:5])
    known = Counter(p['why'].split(' in ')[0] for p in calm['problems'])
    text = doc.text()
    fps = list(re.finditer(r'\n\t\((footprint "([^"]+)"\n.*?)\n\t\)', text, re.S))
    linked = [f for f in fps if '\n\t\t(path "' in f[0] and 'layer "F.Cu"' in f[0][:300] and not re.search(r'\bboard_only\b', f[0])]
    pick = rnd.sample(linked, 9)
    uid = lambda f: re.search(r'\n\t\t\(uuid "([^"]+)"\)', f[0])[1]
    ref = lambda f: re.search(r'\(property "Reference" "([^"]*)"', f[0])[1]
    body = lambda f: '(' + f[1] + '\n\t)'
    edits = [dict(uuid=uid(f), sexpr=None) for f in pick[:3]]
    edits += [dict(uuid=uid(f), sexpr=body(f).replace(f'"Reference" "{ref(f)}"', f'"Reference" "ZZ{i}"')) for i, f in enumerate(pick[3:5])]
    edits += [dict(uuid=uid(f), sexpr=re.sub(r'\(property "Value" "[^"]*"', '(property "Value" "wrong"', body(f))) for f in pick[5:7]]
    edits += [dict(uuid=uid(f), sexpr=re.sub(r'\n\t\t\t\(net "[^"]*"\)', '', body(f))) for f in pick[7:9]]
    stray = body(pick[8]).replace(uid(pick[8]), str(uuid.uuid4()), 1)
    stray = re.sub(r'\(uuid "[^"]+"\)', lambda _: f'(uuid "{uuid.uuid4()}")', stray)
    stray = re.sub(r'\n\t\t\(path "[^"]+"\)', '', stray).replace(f'"Reference" "{ref(pick[8])}"', '"Reference" "XX1"')
    edits.append(dict(uuid=re.search(r'\n\t\t\(uuid "([^"]+)"\)', stray)[1], sexpr=stray))
    doc.apply(edits, label='damage')
    b.write_text(doc.text())
    before = Counter(x['type'] for x in drc(b, '--schematic-parity')['schematic_parity'])
    plan = doc.op('PcbUpdateFromSchematic', **ask)
    assert plan['ok'], plan
    doc.apply(plan['edits'], label='Update PCB from Schematic')
    again = doc.op('PcbUpdateFromSchematic', **ask)
    assert not again['edits'], ('not settled', again['changes'][:5])
    b.write_text(doc.text())
    after = Counter(x['type'] for x in drc(b, '--schematic-parity')['schematic_parity'])
    kinds = Counter(c['kind'] for c in plan['changes'])
    fail = [p for p in plan['problems'] if p['why'].startswith('no footprint')]
    assert before and (not after or fail), (before, after, plan['problems'][:4])
    assert kinds['add'] + len(fail) >= 3 and kinds['remove'] >= 1, kinds
    # New parts carry the pads their library footprint has, under ids of their own.
    all_ids = re.findall(r'\(uuid "([^"]+)"\)', doc.text())
    assert len(all_ids) - len(set(all_ids)) == len(re.findall(r'\(uuid "([^"]+)"\)', text)) - len(set(re.findall(r'\(uuid "([^"]+)"\)', text)))
    assert doc.undo() == 1 and doc.undo() == 1 and doc.text() == text
    doc.close()
    print(f'  update: KiCad parity {sum(before.values())} -> {sum(after.values())} ({dict(kinds)}; {len(fail)} without library)')


def annotate(tmp):
    root = tmp / f'{name}.kicad_sch'
    doc = Doc(lib, root)
    assert doc.op('SchAnnotate')['edits'] == [], 'annotated sheets are changed'
    plan = doc.op('SchAnnotate', reset=True)
    files = {str(root): doc}
    for f in {e['file'] for e in plan['edits']} - {str(root)}: files[f] = Doc(lib, f)
    old = nets(root)
    for f, d in files.items():
        e = [x for x in plan['edits'] if x['file'] == f]
        if e: d.apply(e)
    # Other open sheets are read unsaved.
    docs = {f: str(d.h.value) for f, d in files.items()}
    assert doc.op('SchAnnotate', reset=True, docs=docs)['edits'] == [], 'annotation is not stable'
    live = doc.op('SchExportNetlist', docs=docs)['netlist']
    for f, d in files.items(): Path(f).write_text(d.text())
    new = nets(root)
    pins = lambda t: {(m[1], m[2]) for m in re.finditer(r'\(node\s+\(ref "([^"]*)"\)\s+\(pin "([^"]*)"\)', t)}
    refs = lambda t: re.findall(r'\(comp\s+\(ref "([^"]*)"\)', t)
    assert len(refs(new)) == len(set(refs(new))) == len(refs(old)) and not any('?' in r for r in refs(new))
    assert pins(live) == pins(new)
    for d in files.values(): d.close()
    print(f'  annotate: {len(plan["changes"])} renamed over {len(files)} files, {len(refs(new))} parts in KiCad, none twice')


def nets(root):
    out = root.with_suffix('.net')
    cli('sch', 'export', 'netlist', '-o', out, root)
    return out.read_text()


def netlist(tmp):
    root = tmp / f'{name}.kicad_sch'
    doc = Doc(lib, root)
    def table(t):
        out, net = {}, None
        for m in re.finditer(r'\(net\s+\(code "?\d+"?\)\s+\(name "((?:[^"\\]|\\.)*)"\)|\(node\s+\(ref "([^"]*)"\)\s+\(pin "([^"]*)"\)', t):
            if m[1] is not None: net = m[1]
            else: out[m[2], m[3]] = net
        return out
    said, kept = doc.op('SchExportNetlist')['netlist'], nets(root)
    undated = lambda t: re.sub(r'\d{4}-\d\d-\d\dT[\d:]{8}', '', t, count=1)
    near = [l for l in difflib.unified_diff(undated(kept).splitlines(), undated(said).splitlines(), n=0, lineterm='')][2:]
    assert not [l for l in near if '(class' in l], near[:6]
    mine, theirs = table(said), table(kept)
    assert mine == theirs and mine, [(k, mine.get(k), theirs.get(k)) for k in mine.keys() | theirs.keys() if mine.get(k) != theirs.get(k)][:5]
    doc.close()
    print(f'  netlist: {len(mine)} pins on the nets KiCad names, {"the same text" if not near else str(len(near)) + " lines differ"}')
    return theirs


def probe(tmp, pins):
    pcb, sch = Doc(lib, tmp / f'{name}.kicad_pcb'), Doc(lib, tmp / f'{name}.kicad_sch')
    s = unpack(pcb.scene(1))
    pads = [t for t in s['items'] if t['kind'] == 2 and t['net'] and t['uuid']]
    n = 0
    for t in rnd.sample(pads, 6):
        p = pcb.op('CrossProbe', uuid=t['uuid'])['probe']
        assert p['net'] == t['net'] and p['pad'] == t['name']
        if (p['reference'], p['pad']) not in pins: continue
        assert pins[p['reference'], p['pad']] == p['net']
        hit = sch.op('CrossProbe', probe=dict(p, net=''))['items']
        assert hit and all(h['kind'] == 'pin' for h in hit), (p, hit)
        side = Doc(lib, hit[0]['file']) if hit[0]['file'] != sch.path else sch
        back = side.op('CrossProbe', uuid=hit[0]['uuid'], sheet_path=hit[0]['sheet_path'], root=sch.path)['probe']
        assert (back['reference'], back['net']) == (p['reference'], p['net']), (p, back)
        home = pcb.op('CrossProbe', probe=dict(reference=back['reference'], path=back['path'], pad=p['pad']))['items']
        assert t['uuid'] in [h['uuid'] for h in home]
        part = sch.op('CrossProbe', probe=dict(reference=p['reference'], path=p['path']))['items']
        assert part and all(h['kind'] == 'symbol' for h in part)
        net = sch.op('CrossProbe', probe=dict(net=p['net']))['items']
        assert hit[0]['uuid'] in [h['uuid'] for h in net]
        assert t['uuid'] in [h['uuid'] for h in pcb.op('CrossProbe', probe=dict(net=p['net']))['items']]
        n += 1
        if side is not sch: side.close()
    assert n
    pcb.close(), sch.close()
    print(f'  cross-probe: {n} pads to pins and back')


def libraries():
    r = lib.engine('LibFootprints', dict(path=str(share / 'footprints/Resistor_SMD.pretty')))
    assert r['total'] == len(list((share / 'footprints/Resistor_SMD.pretty').glob('*.kicad_mod')))
    one = lib.engine('LibFootprints', dict(path=str(share / 'footprints/Resistor_SMD.pretty'), query='0402 1005metric', limit=1))
    assert len(one['footprints']) == 1 and one['footprints'][0]['pads'] >= 2
    if TABLES:
        t = lib.engine('LibTable', dict(table=TABLES[0], vars=VARS))['libraries']
        assert any(x['name'] == 'Resistor_SMD' and x['exists'] for x in t)
        print(f'  libraries: {len(t)} in the table, nested tables read')
    if (f := share / 'symbols/74xx.kicad_sym').exists():
        x = {s['name']: s for s in lib.engine('LibSymbols', dict(path=str(f)))['symbols']}
        assert x['74LS00']['units'] == 5 and x['74LS00']['pins'] == 14, x['74LS00']


def main():
    print(name)
    root = os.path.expanduser('~/.cache/bp-tmp')
    os.makedirs(root, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='kb-live-', dir=root) as t:
        tmp = Path(t)
        copy_project(tmp)
        doc = Doc(lib, tmp / f'{name}.kicad_pcb')
        todo = [lambda: scenes(doc), lambda: strokes(doc), lambda: ratsnest(doc, tmp), lambda: route(doc), lambda: plan(doc), lambda: kept_check(doc, tmp), lambda: moved_preview(doc, tmp), lambda: shove(tmp), libraries]
        failed = []
        def run(what, f):
            try: return f()
            except AssertionError as e:
                import traceback
                failed.append(what)
                print('  FAILED', traceback.format_exc(limit=-2)[-1500:])
        for f in todo: run('', f)
        doc.close()
        shutil.copy(src, tmp)
        pins = run('', lambda: netlist(tmp))
        if pins: run('', lambda: probe(tmp, pins))
        run('', lambda: update(tmp))
        run('', lambda: annotate(tmp))
        sys.exit(len(failed))


main()
