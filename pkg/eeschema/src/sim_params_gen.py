#!/usr/bin/env python3
"""Writes sim_params.blood from KiCad's simulation model sources.

usage: sim_params_gen.py EESCHEMA_SIM_DIR > sim_params.blood
"""
import re, sys, glob, os

DIR = sys.argv[1]
KIND = {'TYPE_BOOL': 'b', 'TYPE_INT': 'i', 'TYPE_FLOAT': 'f', 'TYPE_COMPLEX': 'c', 'TYPE_STRING': 's',
        'TYPE_BOOL_VECTOR': 'B', 'TYPE_INT_VECTOR': 'I', 'TYPE_FLOAT_VECTOR': 'F', 'TYPE_COMPLEX_VECTOR': 'C'}
CAT = ['PRINCIPAL', 'GEOMETRY', 'AC', 'DC', 'CAPACITANCE', 'TEMPERATURE', 'NOISE', 'DISTRIBUTED_QUANTITIES',
       'LIMITING_VALUES', 'S_PARAM', 'ADVANCED', 'FLAGS', 'WAVEFORM', 'INITIAL_CONDITIONS', 'SUPERFLUOUS']
TOKEN = re.compile(r'"((?:[^"\\]|\\.)*)"|([A-Za-z_][\w:]*)|(-?\d+)|([{}+,])')


def text(s):
    s = s.replace('\\"', '"')
    assert '\\' not in s and '\n' not in s and '|' not in s and '"#' not in s, s
    return s


def values(s):
    """The arguments of a call: strings, names, numbers and {lists}."""
    out, stack, cur = [], [], None
    for m in TOKEN.finditer(s):
        if m[1] is not None: v = text(m[1])
        elif m[2]: v = m[2].split('::')[-1]
        elif m[3]: v = m[3]
        elif m[4] == '{': stack.append([]); continue
        elif m[4] == '}': v = stack.pop()
        else: continue
        (stack[-1] if stack else out).append(v)
    assert not stack, s
    return out


def row(p):
    flags = ('s' if p['spice'] else '') + ('n' if p['inst'] else '')
    assert ',' not in ''.join(p['enum'])
    return '|'.join([p['name'], str(p['id']), KIND[p['type']], str(CAT.index(p['cat'])), flags, p['default'], p['unit'],
                     p['model'], p['item'], ','.join(p['enum']), p['desc']])


tables = {}
infos = {}
for f in sorted(glob.glob(os.path.join(DIR, 'sim_model_ngspice_data_*.cpp'))):
    src = open(f, encoding='utf-8').read()
    for m in re.finditer(r'modelInfos\[MODEL_TYPE::(\w+)\] = (.*?);\n', src):
        v = values(m[2])[0]
        infos[m[1]] = v[3]
        tables[m[1]] = ([], [])
    for m in re.finditer(r'modelInfos\[MODEL_TYPE::(\w+)\]\s*\.(modelParams|instanceParams)\s*\.emplace_back\((.*?)\);\s*\n', src, re.S):
        a = values(m[3])
        a += [''] * (9 - len(a))
        p = dict(name=a[0], id=a[1], type=a[3], unit=a[4], cat=a[5], default=a[6], desc=a[8],
                 spice=len(a) > 9 and a[9] == 'true', inst=len(a) > 10 and a[10] == 'true',
                 model=a[11] if len(a) > 11 else '', item=a[12] if len(a) > 12 else '', enum=a[13] if len(a) > 13 else [])
        assert a[2].startswith('DIR_'), a
        tables[m[1]][m[2] == 'modelParams'].append(p)
    want = src.count('.emplace_back(')
    got = len(re.findall(r'modelInfos\[MODEL_TYPE::\w+\]\s*\.(?:modelParams|instanceParams)\s*\.emplace_back\((?:.*?)\);\s*\n', src, re.S))
    assert want == got, (f, want, got)

FRESH = dict(name='', id=0, type='TYPE_FLOAT', unit='', cat='PRINCIPAL', default='', desc='', spice=False, inst=False,
             model='', item='', enum=[])
FIELD = {'name': 'name', 'id': 'id', 'type': 'type', 'unit': 'unit', 'category': 'cat', 'defaultValue': 'default',
         'description': 'desc', 'isSpiceInstanceParam': 'spice', 'isInstanceParam': 'inst', 'spiceModelName': 'model',
         'spiceInstanceName': 'item', 'enumValues': 'enum'}


def builder(src, name, env):
    """Runs one make...ParamInfos function: assignments to paramInfo and push_backs."""
    m = re.search(r'::' + name + r'\(([^)]*)\)[^{;]*\n\{(.*?)\n\}', src, re.S)
    assert m, name
    names = re.findall(r'std::string&\s+(\w+)', m[1])
    env = dict(zip(names, env)) if names else {}
    # The whole body may be for one unit only.
    only = re.search(r'if\( !strcmp\( (\w+)\.c_str\(\), "(\w+)" \) \)', m[2])
    if only and env[only[1]] != only[2]: return []
    out, p = [], dict(FRESH)
    for s in re.split(r';', m[2]):
        s = s.strip()
        k = re.search(r'paramInfo\.(\w+)\s*=\s*(.*)$', s, re.S)
        if k:
            v = k[2].strip()
            pick = re.match(r'(\w+) == "(\w)" \? ("[^"]*") : ("[^"]*")$', v)
            if pick: v = pick[3] if env[pick[1]] == pick[2] else pick[4]
            if FIELD[k[1]] == 'enum': v = values(v)[0]
            elif FIELD[k[1]] in ('spice', 'inst'): v = v == 'true'
            elif FIELD[k[1]] == 'id': v = int(v)
            elif FIELD[k[1]] in ('type', 'cat'): v = v.split('::')[-1]
            else:
                v = ''.join(text(x[1:-1]) if x[0] == '"' else env[x] for x in re.findall(r'"(?:[^"\\]|\\.)*"|\w+', v))
            p[FIELD[k[1]]] = v
        elif 'push_back( paramInfo )' in s:
            out.append(dict(p))
        else:
            k = re.search(r'(append\w+)\( paramInfos, (\w+) \)', s)
            if k: out += builder(src, k[1], [env[k[2]]])
            elif 'paramInfo' in s and not re.search(r'PARAM::INFO\s*(> paramInfos|paramInfo)', s) and 'INFO paramInfo' not in s and s != 'return paramInfos':
                sys.exit(f'{name}: {s}')
    return out


def read(n): return open(os.path.join(DIR, n), encoding='utf-8').read()


src = read('sim_model_source.cpp')
kinds = dict(re.findall(r'std::vector<PARAM::INFO> (\w+) = (make\w+\(.*?\));', src))
for t, k in re.findall(r'case TYPE::(\w+):\s+return (\w+);', src):
    m = re.match(r'(\w+)\((.*)\)', kinds[k])
    args = re.findall(r'"([^"]*)"', m[2])
    tables['SRC_' + t] = ([], builder(src, m[1], args))
sw = read('sim_model_switch.cpp')
tables['SW_V'] = ([], builder(sw, 'makeSwVParamInfos', []))
tables['SW_I'] = ([], builder(sw, 'makeSwIParamInfos', []))
tl = read('sim_model_tline.cpp')
tables['TLINE_Z0'] = ([], builder(tl, 'makeZ0ParamInfos', []))
tables['TLINE_RLGC'] = ([], builder(tl, 'makeRlgcParamInfos', []))
tables['R_POT'] = ([], builder(read('sim_model_r_pot.cpp'), 'makeParamInfos', []))
tables['K'] = ([], builder(read('sim_model_l_mutual.cpp'), 'makeParamInfos', []))
one = lambda n, unit, desc, t='TYPE_FLOAT': ([], [dict(FRESH, name=n, unit=unit, desc=desc, type=t)])
ideal = read('sim_model_ideal.cpp')
for n, v in re.findall(r'PARAM::INFO (\w+)\s*= makeParamInfo\((.*?)\);', ideal):
    a = values(v); tables[a[0].upper()] = one(a[0], a[2], a[1])
beh = read('sim_model_behavioral.cpp')
for n, v in re.findall(r'PARAM::INFO (\w+)\s*= makeParams\((.*?)\);', beh):
    a = values(v); tables[a[0].upper() + '_BEHAVIORAL'] = one(a[0], a[2], a[1], 'TYPE_STRING')
tables['RAWSPICE'] = ([], [dict(FRESH, name=n, type='TYPE_STRING', desc=d, spice=True) for n, d in
                          [('type', 'Spice element type'), ('model', 'Model name or value'), ('lib', 'Library path to include')]])

ibis = re.sub(r'_\(( "[^"]*" )\)', r'\1', read('sim_model_ibis.cpp'))
ibis = re.sub(r'std::vector<PARAM::INFO> dc = .*?default:\s*break;\s*\}', '', ibis, count=1, flags=re.S)
common = builder(ibis, 'makeParamInfos', [])
for t, more in ('DEVICE', ''), ('DRIVER_DC', 'Dc'), ('DRIVER_RECT', 'Rect'), ('DRIVER_PRBS', 'Prbs'):
    tables['KIBIS_' + t] = ([], common + (builder(ibis, 'make%sWaveformParamInfos' % more, []) if more else []))

main = read('sim_model.cpp')
types = []
info = dict((t, (d, f, x)) for t, d, f, x in
            re.findall(r'^    case TYPE::(\w+):\s+return \{ DEVICE_T::(\w+),\s+"([^"]*)",\s+"([^"]*)"', main, re.M))
spice = {t: values(v)[0] for t, v in re.findall(r'^    case TYPE::(\w+):\s+return (\{ "[^}]*\});', main, re.M)
         if t not in info or not v.startswith('{ DEVICE')}
order = re.search(r'DEFINE_ENUM_CLASS_WITH_ITERATOR\( TYPE,(.*?)\)', read('sim_model.h'), re.S)[1]
order = re.findall(r'^\s*(\w+),?', re.sub(r'//.*', '', order), re.M)
family = {}
ng = read('sim_model_ngspice.cpp')
cases = []
for m in re.finditer(r'case TYPE::(\w+):|return MODEL_TYPE::(\w+);', ng):
    if m[1]: cases.append(m[1])
    elif m[2]:
        for c in cases: family[c] = m[2]
        cases = []
devices = dict(re.findall(r'case DEVICE_T::(\w+):\s+return \{ "([^"]*)"', main))

print('namespace eeschema.sim')
print()
print("// KiCad 10.99.0-bp.17.4's simulation model types and their parameters.")
print('// Written by sim_params_gen.py; do not edit.')
print()
print('/// One line per model type, in the order KiCad looks them up:')
print('/// type, device, subtype, SPICE item, SPICE model, function, level, default level, version, table, description.')
print('const TYPES: str = r#"')
for t in order:
    dev, sub, desc = info[t]
    s = spice.get(t, []) + [''] * 7
    table = family.get(t) or ('SRC_' + t if 'SRC_' + t in tables else t if t in tables else '')
    if t == 'NONE': table = ''
    print('|'.join([t, devices[dev], sub, s[0], s[1], s[2], s[3], '1' if s[4] == 'true' else '', s[6], table, desc]))
print('"#')
print()
print('/// The pins of the ngspice device families; `<X>` may be left out.')
print('fn family_pins(table: str) -> Vec<str> {')
print('    match table {')
for k in sorted(infos): print('        "%s" => [%s],' % (k, ', '.join('"%s"' % x for x in infos[k])))
print('        _ => [],')
print('    }')
print('}')
print()
print('/// Parameters, one per line: name, number, value type, category, flags (`s` on the item line, `n` instance),')
print("/// default, unit, name on the .model line, name on the item line, choices, description.")
print('/// Lines before `--` belong to the item, those after it to the .model line.')
print('fn param_table(table: str) -> str {')
print('    match table {')
for k in sorted(tables): print('        "%s" => %s,' % (k, 'P_' + k))
print('        _ => "",')
print('    }')
print('}')
for k in sorted(tables):
    inst, model = tables[k]
    # KiCad only offers the geometry and the flags of an ngspice item.
    inst = [p for p in inst if p['cat'] in ('PRINCIPAL', 'GEOMETRY', 'FLAGS')]
    print()
    print('const P_%s: str = r#"' % k)
    for p in inst: print(row(p))
    print('--')
    for p in model: print(row(p))
    print('"#')
