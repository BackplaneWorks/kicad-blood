"""DRC through the C ABI: python3 drc_abi_test.py LIBRARY BOARD...

Compares each run with kicad-cli (KICAD_CLI), then streams edits that only exist in memory,
also from several threads at once, and checks a box around each edit. No design file is written.
"""
import ctypes as c
import json
import os
import re
import statistics
import subprocess
import sys
import tempfile
import time
from collections import Counter
from concurrent.futures import ThreadPoolExecutor

# Not implemented here, or limited by KiCad to 199 of a kind.
SKIP = {'lib_footprint_issues', 'lib_footprint_mismatch', 'creepage', 'connection_width', 'copper_sliver',
        'skew_out_of_range', 'length_out_of_range'}


def main():
    lib = c.CDLL(sys.argv[1])
    u64 = c.c_uint64
    lib.kb_engine_dispatch.argtypes = [c.c_char_p, c.c_size_t, c.c_char_p, c.c_size_t,
                                       c.c_char_p, c.c_size_t, c.POINTER(u64)]
    lib.kb_engine_dispatch.restype = c.c_int32

    def call(op, request):
        raw = json.dumps(request).encode()
        size = 1 << 22
        while True:
            buf, needed = c.create_string_buffer(size), u64()
            rc = lib.kb_engine_dispatch(op, len(op), raw, len(raw), buf, size, c.byref(needed))
            if rc == -5:
                size = needed.value
                continue
            assert rc == 1, (op, rc)
            reply = json.loads(buf.raw[:needed.value])
            assert reply['ok'], reply
            return reply

    failed = False
    for path in sys.argv[2:]:
        run = call(b'PcbRunDrc', {'path': path})
        with tempfile.NamedTemporaryFile(suffix='.json') as out:
            start = time.perf_counter()
            subprocess.run([os.environ['KICAD_CLI'], 'pcb', 'drc', '--format', 'json', '--severity-all',
                            '--all-track-errors', '-o', out.name, path], capture_output=True, check=True)
            cli = time.perf_counter() - start
            want = json.load(open(out.name))
        text = open(path, encoding='utf-8').read()
        named = set(re.findall(r'"([0-9a-fA-F-]{36})"', text))
        ids = lambda x: tuple(sorted(i if i in named else '' for i in x[:2]))
        theirs = Counter((v['type'], v['severity'], ids([i['uuid'] for i in v['items']]))
                         for v in want['violations'] + want['unconnected_items'])
        mine = Counter((v['code'], v['severity'], ids(v['uuids'])) for v in run['violations'])
        differ = [d for d in list((mine - theirs).items()) + list((theirs - mine).items()) if d[0][0] not in SKIP]
        for d in differ[:5]:
            print('  differs from kicad-cli:', d)
        failed = failed or bool(differ)
        keys = {v['key']: v['rev'] for v in run['violations']}
        assert len(keys) == len(run['violations']), 'keys repeat'

        # Each edit drops another track from its own unsaved copy.
        tracks = [m for m in re.finditer(r'\n\t\(segment\n.*?\n\t\)', text, re.S)]
        tracks = tracks[::max(1, len(tracks) // 12)][:12]

        def edit(m):
            copy = text[:m.start()] + text[m.end():]
            start = time.perf_counter()
            reply = call(b'StreamIncrementalDrc', {'path': path, 'text': copy, 'known': keys})
            return time.perf_counter() - start, copy, reply

        times, alone = [], []
        for m in tracks:
            t, copy, reply = edit(m)
            times.append(t)
            alone.append(reply)
            full = call(b'PcbRunDrc', {'path': path, 'text': copy})
            now = {v['key']: v['rev'] for v in full['violations']}
            kept = {k: r for k, r in keys.items() if k not in set(reply['removed'])}
            kept.update((v['key'], v['rev']) for v in reply['changed'])
            assert kept == now, 'stream and full run differ'
            # A box around the edit finds nothing that a full run does not, and everything new.
            xy = [[round(float(n) * 1e6) for n in p] for p in re.findall(r'\((?:start|end) (\S+) (\S+)\)', m.group())]
            box = {'min_x': min(p[0] for p in xy), 'min_y': min(p[1] for p in xy),
                   'max_x': max(p[0] for p in xy), 'max_y': max(p[1] for p in xy)}
            near = call(b'PcbRunDrc', {'path': path, 'text': copy, 'dirty_bbox_nm': box})
            near = {v['key'].split(' #')[0] for v in near['violations']}
            assert near <= {k.split(' #')[0] for k in now}, 'box finds more than a full run'
            new = {k.split(' #')[0] for k in now} - {k.split(' #')[0] for k in keys}
            assert new <= near, ('box misses', list(new - near)[:3])
        with ThreadPoolExecutor(4) as pool:
            assert [r[2] for r in pool.map(edit, tracks)] == alone, 'threads disturb each other'
        same = call(b'StreamIncrementalDrc', {'path': path, 'known': keys})
        assert not same['changed'] and not same['removed']
        times.sort()
        moved = sum(len(r['changed']) + len(r['removed']) for r in alone) / max(1, len(alone))
        print(f"{os.path.basename(path)}: {len(run['violations'])} violations, {len(differ)} differ from kicad-cli "
              f"({cli * 1000:.0f} ms); {len(tracks)} edits, median {statistics.median(times) * 1000:.1f} ms, "
              f"max {times[-1] * 1000:.1f} ms, {moved:.1f} changes each")
    sys.exit(failed)


main()
