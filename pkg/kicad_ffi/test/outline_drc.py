"""Unsaved copper lettering. Run with LIB SERVER qa/data/downgrade/golden/current/graphics.kicad_pcb and Lato installed."""
import json
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[3]
sys.path[:0] = [str(ROOT / 'ffi/tests'), str(ROOT / 'pkg/kicad_ipc/test')]
from kb import Doc, Lib
from kipc import ld, one
from zone_test import session

TEXT = '11111111-2222-4444-8888-111111111111'
TRACK = '11111111-2222-4444-8888-222222222222'


def exercise(commit, read, ask, verify):
    # The Lato I covers a track half a millimetre off centre. The thin stroke I clears it.
    edits = {TRACK: f'(segment (start 400.5 399) (end 400.5 401) (width 0.1) '
                    f'(layer "F.Cu") (net "probe") (uuid "{TRACK}"))'}
    known, counts = {}, []
    for face in ('(face "Lato")', ''):
        edits[TEXT] = (f'(gr_text "I" (at 400 400) (layer "F.Cu") (uuid "{TEXT}") '
                       f'(effects (font {face} (size 10 10) (thickness 0.1))))')
        commit(edits)
        edits = {}
        before = read()
        delta = ask('StreamIncrementalDrc', known=known)
        for key in delta['removed']:
            del known[key]
        known.update((row['key'], row['rev']) for row in delta['changed'])
        rows = ask('PcbRunDrc')['violations']
        assert known == {row['key']: row['rev'] for row in rows}
        shorts = [r for r in rows if r['code'] == 'shorting_items' and set(r['uuids']) == {TEXT, TRACK}]
        assert bool(shorts) == bool(face), (face, shorts)
        counts.append(verify())
        assert read() == before
    assert counts[0] == counts[1] + 1, counts


def main(lib, server, board):
    plan = dict(format=1, revision=1, groups=[dict(id="g", name="g", nets=["probe"])])
    with session([server], board) as (client, doc_id, path):
        Path(path).with_suffix(".kicad_plan").write_text(json.dumps(plan))

        def verify():
            status, msg, _, body = client.send('kiapi.backplane.plan.VerifyPlan', ld(1, doc_id))
            assert status == 'AS_OK', msg
            return json.loads(one(body, 2))['g']['drc']

        def ask(op, **request):
            status, msg, _, body = client.send('kiapi.backplane.v2.' + op, ld(1, json.dumps(request)))
            assert status == 'AS_OK', msg
            return json.loads(one(body, 1))

        def commit(edits):
            seq = ask('ListItems', kinds=['text'])['seq']
            result = ask('AtomicCommit', base_seq=seq, edits=[dict(id=k, sexpr=v) for k, v in edits.items()])
            assert result['status'] == 'OK', result

        exercise(commit, lambda: ask('GetItem', uuids=[TEXT])['items'][0]['sexpr'], ask, verify)
    # Separate in-memory session from the same unchanged fixture.
    doc = Doc(Lib(lib), board)
    try:
        exercise(lambda edits: doc.apply([dict(uuid=k, sexpr=v) for k, v in edits.items()], 'agent:test'),
                 doc.text, doc.op, lambda: doc.op('plan.verify', current=plan)['reports'][0]['drc'])
    finally:
        doc.close()
    print('IPC and FFI outline DRC passed')


if __name__ == '__main__':
    main(*sys.argv[1:])
