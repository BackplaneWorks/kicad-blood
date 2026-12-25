#!/usr/bin/env python3
"""Fuzz pcbnew.rules_merge against the fork's backplane_merge.cpp.

merge_oracle.py PROBE FORK [CASES] [SEED]"""
import copy, glob, json, os, random, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
probe, fork = sys.argv[1], sys.argv[2]
cases = int(sys.argv[3]) if len(sys.argv) > 3 else 5000
rnd = random.Random(int(sys.argv[4]) if len(sys.argv) > 4 else 1)

NAMES = ['HV', '"HV"', '"DDR skew"', 'USB', '"q\\"x"', 'a', 'b', '"é"', '""', 'fab_1']
GLUE = ['', '\n', '\n\n', '  \n', '\r\n', '\t', '# note\n', '# a (b) "c\n', '\n# head\n\n', '# tail']
BODY = ['(constraint clearance (min 1mm))', '(constraint skew (max 5mil))', '# in ) side\n (layer inner)', '(condition "A.x == \'(\'")', '']


def rule():
    return '(rule%s%s\n  %s)' % (rnd.choice([' ', '  ', '\n']), rnd.choice(NAMES), rnd.choice(BODY))


def forms():
    out = [rnd.choice(['(version 1)', '(version 2)\n', ''])]
    for _ in range(rnd.randrange(6)):
        out += [rnd.choice(GLUE), rule() if rnd.random() < .9 else rnd.choice(['(other x)', '( rule HV)', '(rules a)', ')', 'junk'])]
    return out + [rnd.choice(GLUE)]


def bend(parts):
    parts = list(parts)
    for _ in range(rnd.randrange(4)):
        i = rnd.randrange(len(parts) + 1)
        parts[i:i + rnd.randrange(2)] = rnd.choice([[], [rule()], [rnd.choice(GLUE)], [rule(), rnd.choice(GLUE)]])
    return parts


def value(d=0):
    r = rnd.random()
    if d < 3 and r < .35:
        return {rnd.choice('abcde'): value(d + 1) for _ in range(rnd.randrange(4))}
    if d < 3 and r < .6:
        return [dict(name=rnd.choice(['A', 'B', 'C']), **({'v': value(d + 1)} if rnd.random() < .7 else {})) for _ in range(rnd.randrange(4))]
    return rnd.choice([1, 1.0, 0.25, -3, True, None, 'x', 'é"', [], [1, 2], {}, 0.1])


def twist(v):
    v = copy.deepcopy(v)
    if rnd.random() < .15:
        return value(1)
    if isinstance(v, dict):
        for k in list(v):
            if rnd.random() < .4: v[k] = twist(v[k])
            elif rnd.random() < .1: del v[k]
        if rnd.random() < .3: v[rnd.choice('abcde')] = value(2)
    elif isinstance(v, list) and v:
        i = rnd.randrange(len(v))
        if rnd.random() < .3: del v[i]
        else: v[i] = dict(v[i], v=value(2)) if isinstance(v[i], dict) else v[i]
    return v


lines = []
for n in range(cases):
    k = n % 4
    if k == 0:
        req = ('rules.split', dict(text=''.join(forms())))
    elif k == 1:
        b = forms()
        req = ('rules.merge', dict(base=''.join(b), ours=''.join(bend(b)), theirs=''.join(bend(b))))
    elif k == 2:
        req = ('rules.edit', dict(text=''.join(forms()), upsert=[rnd.choice(['', '# (c)\n']) + rule() for _ in range(rnd.randrange(4))],
                                  remove=rnd.sample(['HV', 'USB', 'a', 'DDR skew'], rnd.randrange(3)),
                                  insert=rnd.choice(['RIP_LAST', 'RIP_FIRST', 'RIP_BEFORE']), insert_before=rnd.choice(['HV', 'USB', 'a', 'none'])))
    else:
        b = {k: value() for k in 'abc'}
        req = ('project.merge', {k: json.dumps(v) for k, v in dict(base=b, ours=twist(b), theirs=twist(b)).items()})
    lines.append(req)
# Real project files: two people change different things.
for path in glob.glob(os.path.expanduser('~/Documents/kicad-boards/**/*.kicad_pro'), recursive=True)[:20]:
    text = open(path).read()
    try: b = json.loads(text)
    except ValueError: continue
    lines.append(('project.merge', dict(base=text, ours=json.dumps(twist(b)), theirs=json.dumps(twist(b)))))

feed = ''.join('%s\t%s\n' % (op, json.dumps(r)) for op, r in lines).encode()
with tempfile.TemporaryDirectory() as tmp:
    exe = tmp + '/merge'
    subprocess.run(['g++', '-std=c++20', '-O1', '-w', '-I', HERE + '/stub', '-I', fork + '/include', HERE + '/merge.cpp',
                    fork + '/common/backplane_merge.cpp', '-o', exe], check=True)
    want = subprocess.run([exe], input=feed, stdout=subprocess.PIPE, check=True).stdout.decode().split('\n')
got = subprocess.run([probe], input=feed, stdout=subprocess.PIPE, check=True).stdout.decode().split('\n')


def norm(op, line):
    v = json.loads(line)
    if op == 'project.merge': v['text'] = list(walk(json.loads(v['text'])))
    return v


def walk(v):  # keeps key order, which plain equality ignores
    if isinstance(v, dict):
        for k, x in v.items():
            yield k
            yield from walk(x)
        yield '}'
    elif isinstance(v, list):
        for x in v: yield from walk(x)
        yield ']'
    else: yield (type(v) is bool, v)


bad = {}
for (op, req), w, g in zip(lines, want, got):
    if norm(op, w) != norm(op, g):
        bad.setdefault(op, []).append((req, w, g))
if len(got) != len(want): bad['count'] = [(len(lines), len(want), len(got))]
for op, xs in bad.items():
    print(op, len(xs), 'differ; first:')
    for x in min(xs, key=lambda x: len(str(x[0]))): print('  ', x)
print('%d cases, %d differ' % (len(lines), sum(map(len, bad.values()))))
sys.exit(bool(bad))
