#!/usr/bin/env python3
"""Compare rigid_flex.fold with the fork's header, compiled. fold_oracle.py PROBE FORK [CASES] [SEED]"""
import json, random, subprocess, sys, tempfile
from pathlib import Path
probe, fork = sys.argv[1], Path(sys.argv[2])
cases = int(sys.argv[3]) if len(sys.argv) > 3 else 20000
rnd = random.Random(int(sys.argv[4]) if len(sys.argv) > 4 else 1)
here = Path(__file__).resolve().parent
ref, ours, limits = [], [], []
for _ in range(cases):
    t, z = rnd.choice([0.1, 0.2, 0.36, 1.6]), rnd.choice([0, 0.1, 0.8])
    bends, order = [], rnd.sample(range(100), 4)
    for i in range(rnd.choice([0, 1, 1, 2, 2, 3, 4])):
        c = lambda: rnd.choice([rnd.randrange(-60000000, 60000000), rnd.randrange(-6, 7) * 10000000])
        bends.append(dict(id='b%d' % i, region_id='', start=[c(), c()], end=[c(), c()],
                          angle_degrees=rnd.choice([90, -90, 180, 45, -30, 0, 360, 370, rnd.uniform(-360, 360)]),
                          inner_radius_mm=rnd.choice([1, 2, .5, 10, 0, rnd.uniform(.1, 9)]),
                          neutral_axis_offset_mm=rnd.choice([-1, -1, 0, .05, t]), moving_side_left=rnd.random() < .5, sequence=order[i]))
    whole = rnd.choice([1, .5, 0, .001, 1e-9, rnd.random()])
    parts = [dict(id=b['id'], fraction=rnd.choice([0, 1, .25])) for b in bends if rnd.random() < .3]
    own = {p['id']: p['fraction'] for p in parts}
    p = [rnd.uniform(-80, 80), rnd.uniform(-80, 80), rnd.uniform(-.5, 2)]
    ours.append('rigid_flex.fold\t' + json.dumps(dict(json=dict(schema_version=1, bends=bends), fold=dict(folded=True, fraction=whole, parts=parts),
                thickness_mm=t, datum_mm=z, points=[dict(zip('xyz', p))])))
    row = [len(bends), t, z, *p]
    for b in sorted(bends, key=lambda b: b['sequence']):
        row += [*b['start'], *b['end'], b['angle_degrees'], b['inner_radius_mm'], b['neutral_axis_offset_mm'], int(b['moving_side_left']), own.get(b['id'], whole)]
    ref.append(' '.join(repr(x) for x in row))
with tempfile.TemporaryDirectory() as d:
    exe = d + '/fold'
    subprocess.run(['g++', '-std=c++20', '-O1', '-ffp-contract=off', '-I', here / 'stub/fold', '-I', fork / 'include', here / 'fold.cpp', '-o', exe], check=True)
    want = subprocess.run([exe], input='\n'.join(ref), capture_output=True, text=True, check=True).stdout.splitlines()
got = subprocess.run([probe], input='\n'.join(ours) + '\n', capture_output=True, text=True, check=True).stdout.splitlines()
assert len(got) == len(want) == cases, (len(got), len(want))
worst, bad, moved = 0, 0, 0
for i, (w, g) in enumerate(zip(want, got)):
    w, g = [float(x) for x in w.split()], json.loads(g)
    a = [g['points'][0][k] for k in 'xyz'] if not g['error'] else [9e9] * 3
    e = max(abs(x - y) for x, y in zip(w, a))
    moved += w != [float(x) for x in ref[i].split()[3:6]]
    worst = max(worst, e)
    if not e < 1e-6:
        bad += 1
        if bad < 4: print(ref[i], '\n  fork', w, '\n  ours', a, g['error'])
print('%d points, %d moved by a bend, %d differ by more than 1 nm, largest difference %.3g mm' % (cases, moved, bad, worst))
sys.exit(bool(bad))
