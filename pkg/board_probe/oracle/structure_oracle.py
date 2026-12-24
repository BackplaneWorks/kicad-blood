#!/usr/bin/env python3
"""Compare pcbnew.structure with the live api-server of the fork.

structure_oracle.py PROBE FORK KICAD_CLI [CASES] [SEED]
Needs protoc and pynng. Works on copies in a temporary directory."""
import copy, json, os, random, shutil, subprocess, sys
from pathlib import Path

probe, fork, cli = sys.argv[1], Path(sys.argv[2]), sys.argv[3]
cases = int(sys.argv[4]) if len(sys.argv) > 4 else 600
rnd = random.Random(int(sys.argv[5]) if len(sys.argv) > 5 else 1)
sys.path.insert(0, str(fork / 'scripts'))
from backplane_ipc_test_support import IpcSession

FIXTURES = [fork / 'demos/backplane-structure' / (n + '.kicad_pcb') for n in ('reinforced-flex', 'rigid-flex-bridge', 'two-bend-u-fold')]
FIXTURES.append(fork / 'qa/data/pcbnew/backplane_rigid_flex/rigid_flex_fixture.kicad_pcb')
VALUES = [None, 0, -1, 1, 1.5, 0.3, 100000, 400, 'x', '', True, False, [], {}, [0, 0], [1.5, 2], -7, 35000]


def spots(v, path=()):
    if isinstance(v, dict):
        for k, x in v.items():
            yield path + (k,)
            yield from spots(x, path + (k,))
    elif isinstance(v, list):
        for i, x in enumerate(v):
            yield path + (i,)
            yield from spots(x, path + (i,))


def bend(doc):
    doc = copy.deepcopy(doc)
    for _ in range(rnd.choice([1, 1, 1, 2, 3])):
        path = rnd.choice(list(spots(doc)))
        # Weight towards the short fields: half the leaves are coordinates.
        if isinstance(path[-1], int) and rnd.random() < .7: path = rnd.choice(list(spots(doc)))
        at = doc
        for k in path[:-1]: at = at[k]
        k, r = path[-1], rnd.random()
        if r < .2: del at[k]
        elif r < .35 and isinstance(at, list): at.insert(k, copy.deepcopy(at[k]))
        elif r < .45 and isinstance(at, dict): at['x_' + str(k)] = copy.deepcopy(rnd.choice(VALUES))
        elif isinstance(at[k], (int, float)) and not isinstance(at[k], bool) and r < .8:
            at[k] = rnd.choice([at[k] + rnd.choice([-1, 1, 1000000, -3000000, 20000]), -at[k], at[k] * 2, 0])
        else: at[k] = copy.deepcopy(rnd.choice(VALUES))
    return doc


def ring(r):
    r = [tuple(p) for p in r]
    r = [p for i, p in enumerate(r) if p != r[i - 1]]
    # Points on a straight run carry no shape.
    r = [p for i, p in enumerate(r) if (p[0] - r[i - 1][0]) * (r[(i + 1) % len(r)][1] - p[1]) != (p[1] - r[i - 1][1]) * (r[(i + 1) % len(r)][0] - p[0])]
    if sum(a[0] * b[1] - a[1] * b[0] for a, b in zip(r, r[1:] + r[:1])) < 0: r.reverse()
    i = r.index(min(r))
    return r[i:] + r[:i]


def shape(doc):
    doc = copy.deepcopy(doc)
    for r in doc['regions']:
        s = r['shape']
        s['outline'], s['holes'] = ring(s['outline']), sorted(ring(h) for h in s['holes'])
    doc['regions'].sort(key=lambda r: r['shape']['outline'])
    # Seeds are averages over the corners a clipper happened to keep.
    doc['region_seeds'] = sorted(s['region_id'] for s in doc['region_seeds'])
    return doc


def cuts(doc, box):
    """One seeded region over the whole board, cut at random."""
    x0, y0, x1, y1 = box
    doc = copy.deepcopy(doc)
    for k in ('coverlays', 'bends', 'stiffeners'):
        if rnd.random() < .6: doc[k] = []
    if rnd.random() < .7:
        stack = doc['stacks'][0]['id']
        doc['regions'] = [dict(id='whole', name='Whole', stack_id=stack, shape=dict(outline=[[x0, y0], [x1, y0], [x1, y1], [x0, y1]], holes=[]))]
        doc['region_seeds'] = [dict(region_id='whole', point=[x0 + 1000, y0 + 1000])] if rnd.random() < .7 else []
        for k in ('coverlays', 'bends', 'stiffeners'):
            for r in doc[k]: r['region_id'] = 'whole'
    doc['boundaries'] = []
    grid = lambda a, b: a + (b - a) * rnd.randrange(1, 16) // 16
    for i in range(rnd.randrange(0, 4)):
        x, xx, y = grid(x0, x1), grid(x0, x1), grid(y0, y1)
        line = rnd.choice([[[x, y0], [x, y1]], [[x, y0], [x, y], [x1, y]], [[x0, y], [x1, y]], [[x, y0], [x, y], [xx, y], [xx, y1]],
                           [[x, y0], [xx, y1]], [[x, y0], [x, y]], [[x, y1], [x, y0]], [[x, y], [xx, y]]])
        doc['boundaries'].append(dict(id='c%d' % i, polyline=line))
    if doc['boundaries'] and rnd.random() < .5:
        x, y = doc['boundaries'][0]['polyline'][0]
        doc['boundaries'].append(dict(id='tee', polyline=[[x, grid(y0, y1)], [x1, grid(y0, y1)]]))
    return doc


def diff(a, b, at=''):
    """First few places where two documents part."""
    if type(a) is type(b) and isinstance(a, dict):
        return [x for k in sorted(set(a) | set(b)) for x in diff(a.get(k, '(absent)'), b.get(k, '(absent)'), at + '/' + k)]
    if type(a) is type(b) and isinstance(a, list) and len(a) == len(b):
        return [x for i in range(len(a)) for x in diff(a[i], b[i], '%s/%d' % (at, i))]
    return [] if a == b else ['%s: fork %s, ours %s' % (at, str(a)[:300], str(b)[:300])]


rows, seen = [], {}
with IpcSession(cli) as s:
    pr, ty, st = s.module('common.commands.project_commands'), s.module('common.types.base_types'), s.module('backplane.structure')
    for i, f in enumerate(FIXTURES):
        d = s.root / ('b%d' % i)
        d.mkdir()
        for x in f.parent.glob(f.stem + '.*'): shutil.copy(x, d)
        doc = s.request(pr.OpenDocument(type=ty.DOCTYPE_PCB, path=str(d / f.name)), pr.OpenDocumentResponse).document
        base = json.loads(s.request(st.GetBoardStructure(board=doc), st.BoardStructureResponse).json)
        pts = [p for r in base['regions'] for p in r['shape']['outline']]
        box = (min(p[0] for p in pts), min(p[1] for p in pts), max(p[0] for p in pts), max(p[1] for p in pts))
        text = f.read_text()
        for n in range(cases // len(FIXTURES)):
            if n % 3 == 2:
                j = cuts(base, box)
                op, cmd = 'structure.derive', st.DeriveBoardStructurePartition(board=doc, json=json.dumps(j), validate_only=True)
                req = dict(json=j, board=text)
            else:
                j = base if n == 0 else bend(base)
                op, cmd = 'structure.normalize', st.ValidateBoardStructure(board=doc, json=json.dumps(j))
                req = dict(json=j)
            r = s.request_raw(cmd)
            if r.status.status == s.envelope.AS_OK:
                out = st.BoardStructureResponse()
                r.message.Unpack(out)
                want = json.loads(out.json)
            else:
                want = r.status.error_message
            rows.append((op, req, want))
        s.request_raw(pr.CloseDocument(document=doc))

feed = ''.join('%s\t%s\n' % (op, json.dumps(r)) for op, r, _ in rows).encode()
got = [json.loads(x) for x in subprocess.run([probe], input=feed, stdout=subprocess.PIPE, check=True).stdout.decode().splitlines()]
bad = []
for (op, req, want), g in zip(rows, got):
    have = g['error'] or (g['errors'][0] if g['errors'] else g['json']) if 'errors' in g else g
    key = want.split(':')[0] if isinstance(want, str) else 'accepted'
    seen[(op, key)] = seen.get((op, key), 0) + 1
    if op == 'structure.derive' and not isinstance(want, str) and not isinstance(have, str): want, have = shape(want), shape(have)
    if want != have: bad.append((op, want, have, req['json']))
for k, v in sorted(seen.items()): print('%5d  %s  %s' % (v, *k))
for op, want, have, req in bad[:int(os.environ.get('SHOW', 8))]:
    print('\n' + op, *diff(want, have)[:4], sep='\n  ')
    if os.environ.get('DUMP'): print('  in  ', json.dumps(req))
print('%d cases, %d differ' % (len(rows), len(bad)))
sys.exit(bool(bad) or len(got) != len(rows))
