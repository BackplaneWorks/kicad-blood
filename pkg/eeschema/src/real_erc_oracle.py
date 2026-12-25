"""real_erc_oracle.py OURS KICAD JOBS SHARD/OF: full ERC of copies of real projects by both programs, finding by finding.

ROOTS names a file that lists the root schematics, one to a line. Both programs must see the same libraries: export
KICAD_STOCK_DATA_HOME, KICAD10_{SYMBOL,FOOTPRINT,3DMODEL,TEMPLATE}_DIR and BACKPLANE_KICAD_LIBRARY as KICAD's wrapper does.
"""
import hashlib, json, os, re, shutil, subprocess, sys, tempfile
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
OURS, KICAD, JOBS, SH = sys.argv[1], sys.argv[2], int(sys.argv[3]), sys.argv[4]
k, of = map(int, SH.split('/'))
SUF = {'.kicad_sch', '.kicad_pro', '.kicad_sym', '.kicad_wks', '.kicad_dru', '.lib', '.mod', '.spice', '.sub', '.cir', '.ibs', '.sp', '.inc', '.SchLib'}
def files(d):
    out = []
    for base, dirs, names in os.walk(d):
        dirs[:] = [x for x in dirs if not x.startswith('.') and x not in ('node_modules', 'target', 'build')]
        if base[len(str(d)):].count('/') >= 3: dirs[:] = []
        for n in names:
            if os.path.splitext(n)[1] in SUF or n in ('sym-lib-table', 'fp-lib-table'): out.append(Path(base) / n)
        if len(out) > 400: break
    return out
def rows(p):
    c = Counter()
    known = set(re.findall(r'[0-9a-f]{8}-[0-9a-f-]{27}', ' '.join(f.read_text(errors='replace') for f in (p.parent / 'p').rglob('*.kicad_sch'))))
    here = str(p.parent)
    for s in json.loads(p.read_text().replace(here, 'T'))['sheets']:
        for v in s['violations']:
            c[json.dumps([s['path'], v['type'], v['severity'], v['description'], v.get('excluded'), v.get('comment'), sorted(json.dumps([i['description'], i['pos'], i['uuid'] if i['uuid'] in known else '-'], sort_keys=True) for i in v['items'])], ensure_ascii=False)] += 1
    return c
def one(r):
    r = Path(r)
    with tempfile.TemporaryDirectory() as t:
        t = Path(t); got = []
        try:
            for f in files(r.parent):
                to = t / 'p' / f.relative_to(r.parent); to.parent.mkdir(parents=True, exist_ok=True); shutil.copyfile(f, to)
        except OSError as e: return r, 'copy', str(e)
        for n, exe in (('k', KICAD), ('o', OURS)):
            out = t / (n + '.json')
            try:
                p = subprocess.run([exe, 'sch', 'erc', '--severity-all', '--format', 'json', '-o', str(out), str(t / 'p' / r.name)], capture_output=True, text=True, errors='replace', timeout=120)
                got.append(rows(out) if out.is_file() else (p.stdout + p.stderr)[-160:])
            except subprocess.TimeoutExpired: got.append('timeout')
            except Exception as e: got.append('bad ' + repr(e))
        return r, got[0], got[1]
seen, roots = set(), []
for r in Path(os.environ['ROOTS']).read_text().split('\n'):
    p = Path(r)
    if not r or not p.is_file() or p.stat().st_size > 6_000_000: continue
    h = hashlib.sha1(p.read_bytes() + p.with_suffix('.kicad_pro').read_bytes()).digest()
    if h in seen: continue
    seen.add(h); roots.append(r)
mine = roots[k::of]
same = bad = none = 0; kinds = Counter()
with ThreadPoolExecutor(JOBS) as ex:
    for r, a, b in ex.map(one, mine):
        if isinstance(a, str) or isinstance(b, str):
            if isinstance(a, str) and isinstance(b, str): none += 1; continue
            print('ONE', r, 'KiCad' if isinstance(a, str) else 'ours', 'fails:', (a if isinstance(a, str) else b).replace('\n', ' '), flush=True); kinds['one answers'] += 1; continue
        same += sum((a & b).values())
        if a != b:
            bad += 1; print('DIFF', r, sum((a - b).values()), sum((b - a).values()))
            for w, d in (('kicad', a - b), ('ours', b - a)):
                for x, n in d.items(): kinds[json.loads(x)[1], w] += n
                for x in list(d)[:3]: print('   ', w, x[:700])
            sys.stdout.flush()
print(len(roots), 'distinct', len(mine), 'here;', same, 'findings the same;', bad, 'projects differ;', none, 'read by neither', dict(kinds))
