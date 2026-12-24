#!/usr/bin/env python3
"""Play random construction edits on the fork's live api-server and on pcbnew.rigid_flex.
rigid_flex_oracle.py PROBE FORK KICAD_CLI [CASES] [SEED]. Works on copies in a temporary directory."""
import json, os, random, shutil, subprocess, sys
from pathlib import Path
probe, fork, cli = sys.argv[1], Path(sys.argv[2]), sys.argv[3]
cases = int(sys.argv[4]) if len(sys.argv) > 4 else 1000
rnd = random.Random(int(sys.argv[5]) if len(sys.argv) > 5 else 1)
sys.path.insert(0, str(fork / 'scripts'))
from backplane_ipc_test_support import IpcSession
from google.protobuf.json_format import MessageToDict

demo = fork / 'demos/backplane-structure'
FIXTURES = [demo / (n + '.kicad_pcb') for n in ('reinforced-flex', 'rigid-flex-bridge', 'two-bend-u-fold')]
FIXTURES.append(fork / 'demos/ecc83/ecc83-pp.kicad_pcb')
ROUND = 20   # edits before the construction is put back


def tidy(v):
    """Unset and default look alike in proto3."""
    if isinstance(v, dict): return {k: t for k, x in v.items() for t in [tidy(x)] if t not in (None, '', 0, False, [], {})}
    if isinstance(v, list): return [tidy(x) for x in v]
    return round(v, 9) if isinstance(v, float) else v


def diff(a, b, at=''):
    if type(a) is type(b) and isinstance(a, dict):
        return [x for k in sorted(set(a) | set(b)) for x in diff(a.get(k, '(absent)'), b.get(k, '(absent)'), at + '/' + k)]
    if type(a) is type(b) and isinstance(a, list) and len(a) == len(b):
        return [x for i in range(len(a)) for x in diff(a[i], b[i], '%s/%d' % (at, i))]
    return [] if a == b or (isinstance(a, (int, float)) and isinstance(b, (int, float)) and abs(a - b) < 1e-9) else ['%s: fork %s, ours %s' % (at, str(a)[:300], str(b)[:300])]


def rect(x, y, w, h): return [dict(x_mm=x, y_mm=y), dict(x_mm=x + w, y_mm=y), dict(x_mm=x + w, y_mm=y + h), dict(x_mm=x, y_mm=y + h)]


def zone(ids, regions, stacks, box, create):
    x0, y0, x1, y1 = box
    z = dict(id=rnd.choice(ids) if rnd.random() < (.1 if create else .92) else rnd.choice([''] + ['n%d' % rnd.randrange(99)] * 9))
    maybe = lambda k, p, f: z.__setitem__(k, f()) if rnd.random() < p else None
    maybe('name', .4, lambda: rnd.choice(['Ribbon', '', 'Köper "x"']))
    maybe('kind', .9 if create else .15, lambda: rnd.choice(['rigid', 'flex', 'flex', 'stiffener', 'coverlay'] * 3 + ['x']))
    w, h = x1 - x0, y1 - y0
    maybe('outline', .95 if create else .2, lambda: rnd.choice([
        *[rect(x0 + rnd.randrange(8) * w / 8, y0 + rnd.randrange(8) * h / 8, w / 8, h / 8) for _ in range(8)],
        rect(x0 + rnd.randrange(8) * w / 8, y0 + rnd.randrange(8) * h / 8, w / rnd.choice([1, 2, 8]), h / rnd.choice([1, 3, 8])),
        rect(x0, y0, w, h), rect(x0, y0, w, h)[:rnd.choice([2, 3])], rect(0, 0, 0, 1), [dict(x_mm=2148, y_mm=0)] * 3]))
    maybe('copper_layers', .4 if create else .1, lambda: rnd.choice([[0, 2]] * 6 + [[2, 0], [0], [0, 4, 6, 2], [0, 0], [1], []]))
    maybe('thickness_mm', .6 if create else .15, lambda: rnd.choice([.2, .1, 1.6] * 4 + [.036, .0360001, 0, -1, 3000, .1234567]))
    maybe('material', .3, lambda: rnd.choice(['PI', 'FR4', '']))
    maybe('top', .3, lambda: rnd.random() < .5)
    maybe('region_id', .6 if create else .1, lambda: rnd.choice(regions * 6 + ['none']))
    maybe('stack_id', .2 if create else .1, lambda: rnd.choice(stacks * 4 + ['none']))
    def sheets():
        out = []
        for i in range(rnd.choice([1, 3, 3, 5])):
            s = dict(material=rnd.choice(['Cu', 'PI']), thickness_mm=rnd.choice([.018, .035, .05, 0]))
            if i % 2 == 0 or rnd.random() < .1: s['copper_layer'] = [0, 2, 4][i // 2]
            else: s.update(epsilon_r=rnd.choice([0, 3.4, .5, -1]), loss_tangent=rnd.choice([0, .02, 2]))
            out.append(s)
        return out
    maybe('layers', .15, sheets)
    return z


def bend(ids, regions, box, create):
    x0, y0, x1, y1 = box
    b = dict(id=rnd.choice(ids or ['b']) if rnd.random() < (.1 if create else .9) else rnd.choice([''] + ['b%d' % rnd.randrange(99)] * 9))
    p = .97 if create else .25
    at = x0 + rnd.randrange(1, 16) * (x1 - x0) / 16
    if rnd.random() < p: b['start'] = dict(x_mm=at, y_mm=y0)
    if rnd.random() < p: b['end'] = dict(x_mm=at, y_mm=rnd.choice([y1] * 9 + [y0]))
    if rnd.random() < p: b['angle_deg'] = rnd.choice([90, -60, 30, 45.5] * 3 + [180, 0, 361])
    if rnd.random() < (.9 if create else .3): b['radius_mm'] = rnd.choice([.5, 1, 2] * 4 + [0, -1])
    if rnd.random() < .3: b['neutral_axis_mm'] = rnd.choice([-1, 0, .05, .5, 5])
    if rnd.random() < .5: b['moving_side_left'] = rnd.random() < .5
    if rnd.random() < .2: b['sequence'] = rnd.choice([0, 1, 5, 2147483647, -1])
    if rnd.random() < (.9 if create else .1): b['region_id'] = rnd.choice(regions * 6 + ['none'])
    return b


seen, bad, n = {}, [], 0


def ours(requests):
    feed = ''.join('rigid_flex.edit\t' + json.dumps(r) + '\n' for r in requests)
    return [json.loads(x) for x in subprocess.run([probe], input=feed, stdout=subprocess.PIPE, text=True, check=True).stdout.splitlines()]


with IpcSession(cli) as s:
    pr, ty = s.module('common.commands.project_commands'), s.module('common.types.base_types')
    st, rf = s.module('backplane.structure'), s.module('backplane.rigid_flex')
    for f in FIXTURES:
        d = s.root / f.stem
        d.mkdir()
        for x in f.parent.glob(f.stem + '.*'): shutil.copy(x, d)
        doc = s.request(pr.OpenDocument(type=ty.DOCTYPE_PCB, path=str(d / f.name)), pr.OpenDocumentResponse).document
        read = lambda: json.loads(s.request(st.GetBoardStructure(board=doc), st.BoardStructureResponse).json)
        def look():
            m = s.request(rf.GetRigidFlexState(board=doc), rf.RigidFlexResponse)
            return MessageToDict(m, preserving_proto_field_name=True)
        base = read()
        pts = [p for r in base.get('regions', []) for p in r['shape']['outline']] or [[100000000, 60000000], [200000000, 160000000]]
        box = [f(p[i] for p in pts) / 1e6 for f, i in ((min, 0), (min, 1), (max, 0), (max, 1))]
        for k in range(cases // len(FIXTURES)):
            if k % ROUND == 0:
                s.request(st.SetBoardStructure(board=doc, json=json.dumps(base)), st.BoardStructureResponse)
                s.request_raw(rf.SetFoldPreview(board=doc, folded=False, fraction=1))
                have, view = read(), look()
                fold = dict(folded=False, fraction=1.0, parts=[])
            zones, bends = view.get('zones', []), view.get('bends', [])
            ids = [z['id'] for z in zones] or ['z']
            regions = [z['id'] for z in zones if z['kind'] in ('rigid', 'flex')]
            stacks = [x['id'] for x in have.get('stacks', [])]
            do = rnd.choice(['enable'] * 9 + ['disable'] if have.get('disabled_structure') else ['create_zone'] * 4 + ['update_zone'] * 6 + ['delete_zone', 'delete_bend', 'enable', 'enable', 'disable'] + ['create_bend'] * 4 + ['update_bend'] * 4 + ['preview'] * 4)
            req = dict(json=have, fold=fold, do=do)
            if do.endswith('_zone') and do != 'delete_zone':
                z = req['zone'] = zone(ids, regions, stacks, box, do == 'create_zone')
                cmd = getattr(rf, 'CreateStackupZone' if do == 'create_zone' else 'UpdateStackupZone')(board=doc, zone=rf.StackupZone(**z))
            elif do.endswith('_bend') and do != 'delete_bend':
                b = req['bend'] = bend([b['id'] for b in bends], regions, box, do == 'create_bend')
                cmd = getattr(rf, 'CreateBendLine' if do == 'create_bend' else 'UpdateBendLine')(board=doc, bend=rf.BendLine(**b))
            elif do == 'delete_zone':
                req['id'] = rnd.choice(ids + ['none'])
                cmd = rf.DeleteStackupZone(board=doc, id=req['id'])
            elif do == 'delete_bend':
                req['id'] = rnd.choice([b['id'] for b in bends] + ['none'])
                cmd = rf.DeleteBendLine(board=doc, id=req['id'])
            elif do == 'preview':
                v = {}
                if rnd.random() < .5: v['folded'] = rnd.random() < .7
                if rnd.random() < .5: v['fraction'] = rnd.choice([0, .5, 1, .25, 1.5, -1])
                if rnd.random() < .5: v['bend_id'] = rnd.choice([b['id'] for b in bends] + ['none'])
                if rnd.random() < .3: v['angle_deg'] = rnd.choice([10, -10, 45, 0, 500])
                req['preview'] = v
                cmd = rf.SetFoldPreview(board=doc, **v)
            else: cmd = rf.SetRigidFlexEnabled(board=doc, enabled=do == 'enable')
            r = s.request_raw(cmd)
            if r.status.status == s.envelope.AS_OK:
                m = rf.RigidFlexResponse()
                r.message.Unpack(m)
                view, have, err = MessageToDict(m, preserving_proto_field_name=True), read(), ''
            else: err = r.status.error_message
            # Our own fold state goes on from our own reply, so drift would show.
            got = ours([req])[0]
            key = (do, err.split(':')[0] or 'accepted')
            seen[key] = seen.get(key, 0) + 1
            n += 1
            if err or got['error']: d1 = [] if err == got['error'] else ['fork "%s", ours "%s"' % (err, got['error'])]
            else:
                d1 = diff(tidy(view), tidy(got['state']))
                if do != 'preview': d1 += diff(have, got['json'], 'json')
                fold = got['fold']
            if d1: bad.append((f.stem, do, d1, req))
        s.request_raw(pr.CloseDocument(document=doc))
for k, v in sorted(seen.items()): print('%5d  %-12s %s' % (v, *k))
for f, do, d1, req in bad[:int(os.environ.get('SHOW', 8))]:
    print('\n%s %s' % (f, do), *d1[:4], sep='\n  ')
    if os.environ.get('DUMP'): print('  in  ', json.dumps(req))
print('%d edits, %d differ' % (n, len(bad)))
sys.exit(bool(bad))
