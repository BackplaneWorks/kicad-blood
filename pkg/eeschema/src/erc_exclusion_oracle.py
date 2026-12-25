"""Excluded ERC findings against KiCad: takes random boards of erc_mixed_oracle.py, writes some of their findings into
the project file as exclusions (whole, damaged, moved to another item or sheet, or in the old text form), and compares
both reports. Pins of units that are not placed are not tried: our model does not keep them.

usage: erc_exclusion_oracle.py KICAD_CLI PROBE BOARDS SEED   (the settings of erc_mixed_oracle.py hold here too)
"""
import collections, hashlib, json, os, random, re, subprocess, sys
from concurrent.futures import ThreadPoolExecutor
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import erc_mixed_oracle as mixed
from erc_mixed_oracle import K, P, N, S, ROOT, HOME, SHOW

KEYS = {}
for line in open(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'erc_settings.blood')):
    m = re.match(r'\s+\.(\w+) => "([a-z_-]+)"$', line)
    if m: KEYS.setdefault(m[1], m[2])
NAMES = dict(re.findall(r'\.(\w+) => "([A-Z_]+)"', open(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'erc_exclude.blood')).read()))
OLD = {'ERCET_' + v: KEYS[k] for k, v in NAMES.items() if k in KEYS}

def damage(r, e, all_ids, fakes, old):
    """One entry as an older version, or another state of the schematic, may have left it."""
    m = e['marker']; how = r.randrange(12); e['comment'] = r.choice(['', 'ok', 'said "yes"', 'w\u00e4hlbar'])
    paths = [k for k in m if k.endswith('_path')]
    if how == 0:
        for k in paths: del m[k]
    elif how == 1 and 'main_item_sheet_path' in m: del m['main_item_sheet_path']
    elif how == 2 and paths:
        for k in paths: m[k]['path'][-1]['value'] = 'dead0000-0000-4000-8000-00000000beef'
    elif how == 3 and 'items' in m: m['items'][0]['value'] = r.choice(all_ids)
    elif how == 4 and len(m.get('items', [])) > 1: m['items'].pop()
    elif how == 5: m['position']['x_nm'] = str(int(m['position']['x_nm']) + 1270000)
    elif how == 7 and fakes and 'items' in m and 'child' not in m:  # another item of the same kind of finding, at its own place
        o = r.choice(fakes)
        if o[0] == m['error_type']: m['items'][0]['value'], m['position'] = o[1], dict(o[2])
    if old:
        path = lambda k: ''.join('/' + i['value'] for i in m[k]['path']) if k in m else ''
        ids = [i['value'] for i in m.get('items', [])][:2]; ids += ['00000000-0000-0000-0000-000000000000'] * (2 - len(ids))
        mark = '|'.join([OLD[m['error_type']], str(int(m['position']['x_nm']) // 100), str(int(m['position']['y_nm']) // 100), *ids, path('sheet_specific_path'), path('main_item_sheet_path'), path('aux_item_sheet_path')])
        return [mark, e['comment']]
    return e

def rows(doc, ids):
    name = lambda u: u if u in ids else '?'
    for s in doc['sheets']:
        for v in s['violations']:
            if v['type'] == 'duplicate_sheet_names': continue
            items = [(name(i['uuid']), i['description'], round(i['pos']['x'], 4), round(i['pos']['y'], 4)) for i in v['items']]
            yield s['uuid_path'], v['type'], v['severity'], v['description'], tuple(items), v.get('excluded', False), v.get('comment'), v.get('unresolved_sheet_path')

def one(k):
    d = f'{ROOT}/x{S}_{k}'; os.makedirs(d, exist_ok=True); r = random.Random(S * 7919 + k)
    files = mixed.design(random.Random(S * 100003 + k)); ids = set(re.findall(r'[0-9a-f]{8}-[0-9a-f-]{27}', ''.join(files.values())))
    for n, t in files.items(): open(f'{d}/{n}', 'w').write(t)
    q = subprocess.run([P, '--format', 'entries', d + '/x.kicad_sch', *HOME], capture_output=True, text=True)
    if q.returncode: return k, 'ours: ' + q.stderr[-300:]
    entries = [e for e in json.loads(q.stdout) if all(i['value'] in ids for i in e['marker'].get('items', []))]
    # Findings KiCad saves alike, or in R-tree order: which one it takes is chance.
    count = collections.Counter(json.dumps(e['marker']) for e in entries)
    entries = [e for e in entries if count[json.dumps(e['marker'])] == 1 and e['marker']['error_type'] != 'ERCET_DUPLICATE_SHEET_NAME']
    fakes = [(e['marker']['error_type'], e['marker']['items'][0]['value'], e['marker']['position']) for e in entries if e['marker'].get('items')]
    pro = json.loads(files['x.kicad_pro']); every = sorted({f[1] for f in fakes}) + ['dead0000-0000-4000-8000-00000000beef'] * 9; old = k % 4 == 0  # version 0 projects hold lines of text
    if old: entries = [e for e in entries if 'child' not in e['marker']]
    pro['erc']['erc_exclusions'] = [damage(r, e, every, fakes, old) for e in r.sample(entries, len(entries) // 2)]
    pro['erc']['meta']['version'] = 0 if old else 1
    text = json.dumps(pro); open(d + '/x.kicad_pro', 'w').write(text)
    tag = hashlib.sha1((text + repr(sorted(files.items()))).encode()).hexdigest()[:10]; out = {}
    for fmt in 'json', 'report':
        rep = f'{d}/excl-{tag}.{fmt}'
        if not os.path.exists(rep):
            p = subprocess.run([K, 'sch', 'erc', '--severity-all', '--format', fmt, '-o', rep, d + '/x.kicad_sch'], capture_output=True, text=True)
            open(d + '/x.kicad_pro', 'w').write(text)  # KiCad may have rewritten it
            if not os.path.exists(rep): return k, (p.stdout + p.stderr)[-300:]
        q = subprocess.run([P, '--format', fmt, d + '/x.kicad_sch', *HOME], capture_output=True, text=True)
        if q.returncode: return k, 'ours: ' + q.stderr[-300:]
        out[fmt] = open(rep).read(), q.stdout
    a, b = (list(rows(json.loads(t), ids)) for t in out['json'])
    settled = lambda l: [x for x in l if x[1] != 'duplicate_sheet_names' and all(i[0] != '?' for i in x[4])]
    # Whole findings of the text report, without the date and what differs in spacing only.
    spot = lambda m: '@(%g, %g)' % (round(float(m[1]), 4), round(float(m[2]), 4))
    counts = [re.split(r'\n(?=\[|\*{5}| \*\*)', re.sub(r'@\( ?([\d.-]+) mm, ([\d.-]+) mm ?\)', spot, t.split('\n', 1)[1])) for t in out['report']]
    counts = [[x for x in t if not x.startswith('[duplicate_sheet_names]')] for t in counts]  # the pair comes in R-tree order
    return k, collections.Counter(a), collections.Counter(b), settled(a) != settled(b), (sorted(counts[0]), sorted(counts[1])) if sorted(counts[0]) != sorted(counts[1]) else None, len(counts[0]) > 0

if __name__ == '__main__':
    # duplicate_sheet_names is left out of the comparison: the pair comes in R-tree order.
    same = excluded = bad = turned = texts = wholes = 0; kinds = collections.Counter()
    with ThreadPoolExecutor(4) as ex:
        for k, a, *rest in ex.map(one, range(N)):
            if not rest: print(k, 'unread', a); bad += 1; continue
            b, t, text, whole = rest; wholes += whole; same += sum((a & b).values()); excluded += sum(n for x, n in (a & b).items() if x[5]); bad += a != b; turned += t and a == b; texts += bool(text)
            if text: print(k, 'text', [x for x in text[0] if x not in text[1]][:2], [x for x in text[1] if x not in text[0]][:2])
            if t and a == b: print(k, 'order')
            for w, l in (('kicad', a - b), ('ours', b - a)):
                for x in l:
                    kinds[x[1], w] += 1
                    if kinds[x[1], w] <= SHOW: print(k, w, *x[1:], sep=' | ')
    print(N, 'schematics', same, 'findings the same,', excluded, 'of them excluded;', bad, 'differ;', turned, 'in another order;', texts, 'of', wholes, 'text reports differ')
    for (t, w), n in sorted(kinds.items()): print('  ', t, 'only', w, n)
