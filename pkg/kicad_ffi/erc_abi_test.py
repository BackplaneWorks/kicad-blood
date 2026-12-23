"""ERC through the C ABI: python3 erc_abi_test.py LIBRARY CONFIG DATA SCHEMATIC...

Compares each run with kicad-cli (KICAD_CLI), then streams edits that only exist in memory
from several threads at once. No design file is written.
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


def main():
    lib = c.CDLL(sys.argv[1])
    config, data = sys.argv[2:4]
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

    for path in sys.argv[4:]:
        ask = {'path': path, 'libraries': {'config': config, 'data': data}}
        run = call(b'SchRunErc', ask)
        with tempfile.NamedTemporaryFile(suffix='.json') as out:
            start = time.perf_counter()
            subprocess.run([os.environ['KICAD_CLI'], 'sch', 'erc', '--format', 'json', '--severity-all',
                            '-o', out.name, path], capture_output=True, check=True)
            cli = time.perf_counter() - start
            want = json.load(open(out.name))
        theirs = Counter((s['path'], v['type'], v['severity'], v['description'], tuple(i['uuid'] for i in v['items']))
                         for s in want['sheets'] for v in s['violations'])
        mine = Counter((v['sheet_path'], v['code'], v['severity'], v['message'], tuple(i['uuid'] for i in v['items']))
                       for v in run['violations'])
        assert mine == theirs, (path, list((mine - theirs).items())[:3], list((theirs - mine).items())[:3])
        keys = {v['key']: v['rev'] for v in run['violations']}
        assert len(keys) == len(run['violations']), 'keys repeat'

        # Each thread drops another wire from its own unsaved copy.
        text = open(path, encoding='utf-8').read()
        wires = [m.span() for m in re.finditer(r'\n\t\(wire\n.*?\n\t\)', text, re.S)][:24]
        copies = [text[:a] + text[b:] for a, b in wires] or [text]

        def edit(copy):
            start = time.perf_counter()
            reply = call(b'StreamIncrementalErc', dict(ask, texts={path: copy}, known=keys))
            return time.perf_counter() - start, reply

        times = []
        alone = []
        for copy in copies:
            t, reply = edit(copy)
            times.append(t)
            alone.append(reply)
            full = call(b'SchRunErc', dict(ask, texts={path: copy}))
            kept = dict(keys)
            for k in reply['removed']:
                del kept[k]
            kept.update((v['key'], v['rev']) for v in reply['changed'])
            assert kept == {v['key']: v['rev'] for v in full['violations']}, 'stream and full run differ'
        with ThreadPoolExecutor(8) as pool:
            assert [r for _, r in pool.map(edit, copies)] == alone, 'threads disturb each other'
        same = call(b'StreamIncrementalErc', dict(ask, known=keys))
        assert not same['changed'] and not same['removed']
        moved = sum(len(r['changed']) + len(r['removed']) for r in alone) / len(alone)
        times.sort()
        print(f"{os.path.basename(path)}: {len(run['violations'])} findings equal kicad-cli ({cli * 1000:.0f} ms); "
              f"{len(copies)} edits, median {statistics.median(times) * 1000:.1f} ms, max {times[-1] * 1000:.1f} ms, "
              f"{moved:.1f} changes each")


main()
