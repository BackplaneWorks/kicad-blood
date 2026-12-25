"""sim_erc_oracle.py OURS KICAD N SEED: simulation model findings of ERC on real projects with damaged Sim fields and libraries.

ROOTS names a file that lists the root schematics, one to a line. The environment is as for real_erc_oracle.py.
RATE is the share of Sim fields that are changed (0.3); with 0 nothing is damaged, N counts through the projects, and
DROP=1 leaves the model files out. The rule is off in a project that doesn't set it, so it is switched on in all."""
import json, os, random, re, shutil, subprocess, sys, tempfile
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

OURS, KICAD, N, SEED = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4])
MODELS = {'.lib', '.mod', '.spice', '.sub', '.cir', '.ibs', '.sp', '.inc'}
RATE = float(os.environ.get('RATE', '0.3'))
KEEP = MODELS | {'.kicad_sch', '.kicad_pro', '.kicad_sym'}
roots = list({Path(r).read_bytes(): Path(r) for r in Path(os.environ['ROOTS']).read_text().split('\n') if r and Path(r).is_file()}.values())
FIELD = re.compile(r'\(property "(Value|Sim\.[A-Za-z]+)" "((?:[^"\\]|\\.)*)"')
VALUES = {
    'Sim.Device': ['R', 'C', 'L', 'V', 'I', 'D', 'NPN', 'PNP', 'NMOS', 'PMOS', 'NJFET', 'SUBCKT', 'SPICE', 'XSPICE', 'IBIS', 'TLINE', 'SW', 'K', 'E', 'Q', 'WHAT', ''],
    'Sim.Type': ['', '=', 'DC', 'SIN', 'PULSE', 'VDMOS', 'GUMMELPOON', 'MOS1', 'BSIM4', 'Z0', 'POT', 'nope', 'V', 'I'],
    'Sim.Params': ['', 'r=1k', 'l=1u w=2u', 'dc=5 ac=1', 'nope=3', 'a=', '=4', 'r="1 k', 'type="X" model="y" lib=""', 'vt0=1 kp={2*x}', 'l', 'dc=${VAR}'],
    'Sim.Pins': ['', '1=1 2=2', '1=+ 2=-', '1=D 2=G 3=S', '9=1', '1=nope', '1', '=2', '1=1 1=2', '1=~ 2=~'],
    'Sim.Name': ['', 'nope', 'NMOS', 'unknown'],
    'Sim.Library': ['', 'gone.lib', '/gone/x.lib', 'gone.ibs', '${GONE}/x.lib', '../gone.lib', 'kicad-embed://x.lib', '.', '..', 'sub/', './gone//x.lib', '/gone/../x.lib', '/tmp', '${KIPRJMOD}/x.lib', 'a\\\\b.lib'],
    'Value': ['1k', '4k7', '1,5u', '10 Ohm', 'DC 5', 'sin(0 1 1k)', '${VAR}', '', '~', 'abc', '3.3uF'],
}

def damage(rng, text):
    def swap(m):
        name = m[1]
        if rng.random() > (RATE / 4 if name == 'Value' else RATE) or name not in VALUES: return m[0]
        # No quotes of KiCad's own in the way.
        return f'(property "{name}" {json.dumps(rng.choice(VALUES[name]))}'
    text = FIELD.sub(swap, text)
    if rng.random() < 0.2: text = re.sub(r'\(property "Sim\.Device"', '(property "Sim.Was"', text, count=rng.randrange(1, 4))
    return text

def switch_on(pro):
    try: d = json.loads(pro.read_text())
    except (OSError, ValueError): d = {}
    for k in ('erc', 'rule_severities'):
        if not isinstance(d.get(k), dict): d[k] = {}
        if k == 'erc': top, d = d, d[k]
    d['rule_severities']['simulation_model_issue'] = 'error'
    pro.write_text(json.dumps(top))

def findings(path, where):
    got = Counter()
    for s in json.loads(path.read_text(errors='replace').replace(where, 'T'))['sheets']:
        for v in s['violations']:
            if v['type'] == 'simulation_model_issue': got[json.dumps([s['path'], v['severity'], v['description'], [i['uuid'] for i in v['items']]])] += 1
    return got

def one(k):
    rng = random.Random(SEED * 100003 + k); root = rng.choice(roots) if RATE else roots[(SEED + k) % len(roots)]
    with tempfile.TemporaryDirectory() as t:
        t = Path(t); n = 0
        for f in root.parent.rglob('*'):
            if len(f.relative_to(root.parent).parts) > 3 or f.suffix not in KEEP or not f.is_file(): continue
            n += 1
            if n > 300: break
            if f.suffix in MODELS and (rng.random() < 0.15 if RATE else os.environ.get('DROP')): continue
            to = t / 'p' / f.relative_to(root.parent); to.parent.mkdir(parents=True, exist_ok=True); shutil.copyfile(f, to)
            if not RATE: continue
            if f.suffix == '.kicad_sch': to.write_text(damage(rng, to.read_text(errors='replace')))
            elif f.suffix in MODELS and rng.random() < 0.2:
                b = to.read_bytes(); at = rng.randrange(len(b) + 1); to.write_bytes(b[:at] + rng.choice([b'', b'(', b'.model x\n', b'\n.include gone.lib\n', b'"']) + b[at + rng.randrange(40):])
        switch_on((t / 'p' / root.name).with_suffix('.kicad_pro'))
        got = []
        for name, exe in (('k', KICAD), ('o', OURS)):
            out = t / (name + '.json')
            try: subprocess.run([exe, 'sch', 'erc', '--severity-all', '--format', 'json', '-o', str(out), str(t / 'p' / root.name)], capture_output=True, timeout=60)
            except subprocess.TimeoutExpired: pass
            got.append(findings(out, str(t)) if out.is_file() else None)
        return k, root, got[0], got[1]

same = none = bad = cases = 0
with ThreadPoolExecutor(int(os.environ.get('JOBS', '4'))) as pool:
    for k, root, a, b in pool.map(one, range(N)):
        if a is None and b is None: none += 1; continue
        if a is None or b is None: bad += 1; print('ONE', k, root, 'KiCad' if a is None else 'ours', 'gave nothing', flush=True); continue
        cases += 1; same += sum((a & b).values())
        if a != b:
            bad += 1; print('DIFF', k, root)
            for w, d in (('kicad', a - b), ('ours', b - a)):
                for x in list(d)[:3]: print('  ', w, x[:900])
            sys.stdout.flush()
print(cases, 'cases,', same, 'findings the same,', bad, 'cases differ,', none, 'answered by neither')
