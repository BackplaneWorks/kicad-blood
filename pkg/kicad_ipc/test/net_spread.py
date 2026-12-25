"""Compare settle_nets with KiCad GetItems by UUID on open, using existing boards.

blood build board_probe.net_spread.main -o /path/to/probe
python3 net_spread.py /path/to/probe BOARD... [--server /path/to/kicad-blood-ipc]
"""
import argparse
from collections import Counter, defaultdict
import json
from pathlib import Path
import subprocess

from kipc import fields, ld, one
from zone_test import ORACLE, session

NET_FIELD = {"Track": 7, "Via": 5, "Arc": 8}


def loaded(argv, board):
    result = {}
    with session(argv, str(board)) as (client, doc, _):
        req = ld(1, ld(1, doc)) + ld(2, bytes([11, 12, 13]))
        status, why, _, body = client.send("kiapi.common.commands.GetItems", req)
        assert status == "AS_OK", (status, why)
        for n, _, value in fields(body):
            if n != 3:
                continue
            kind = one(value, 1).decode().split(".")[-1]
            item = one(value, 2)
            uid = one(one(item, 1), 1).decode()
            assert uid and uid not in result, uid
            result[uid] = kind, one(one(item, NET_FIELD[kind]), 2).decode()
    return result


def inspect(lines):
    rows, near = {}, defaultdict(set)
    for line in lines:
        i, kind, uid, old, new, *contacts = line.rstrip("\n").split("\t")
        rows[i] = kind.split(".")[-1], uid, json.loads(old), json.loads(new)
        for j in contacts:
            near[i].add(j)
            near[j].add(i)
    unseen = set(rows)
    for start in rows:
        if start not in unseen:
            continue
        unseen.remove(start)
        group = [start]
        for i in group:
            for j in sorted(near[i]):
                if j in unseen:
                    unseen.remove(j)
                    group.append(j)
        pads = {rows[i][2] for i in group if rows[i][0] == "Pad"}
        conflict = len(pads - {""}) > 1
        # A pad-free pair must have two authored nets. With conflicting pads,
        # even a same-net pair must keep its net despite both pad contacts.
        pair = None
        if conflict or not pads:
            for i in group:
                if rows[i][0] != "Track" or not rows[i][2]:
                    continue
                for j in sorted(near[i]):
                    if j not in rows or rows[j][0] != "Track" or not rows[j][2]:
                        continue
                    if rows[i][2] != rows[j][2] or (conflict and pair is None):
                        pair = rows[i], rows[j]
        yield [rows[i] for i in group], pair, pads


def compare(probe, board, server):
    lines = subprocess.check_output([probe, board, board.with_suffix(".kicad_pro"),
                                     board.with_suffix(".kicad_dru")], text=True)
    settled, changed, examples = {}, Counter(), {}
    for group, pair, pads in inspect(lines.splitlines()):
        if pair:
            category = "conflicting pads" if pads else "pad-free"
            if category not in examples or len(group) < examples[category][0]:
                examples[category] = len(group), pair, sorted(pads)
        for kind, uid, old, net in group:
            if kind in NET_FIELD:
                assert uid and uid not in settled, uid
                settled[uid] = kind, net
                if old != net:
                    changed[kind] += 1
    ref = loaded(ORACLE, board)
    print(board.name, len(ref), "routes, changed", dict(changed))
    for label, (size, pair, pads) in examples.items():
        print(label, size, "items", pads, [(uid, old, net, ref.get(uid)) for _, uid, old, net in pair])
    checks = {"settle_nets": settled}
    if server:
        checks["IPC"] = loaded([server], board)
    for label, got in checks.items():
        diff = sorted(k for k in got.keys() | ref.keys() if got.get(k) != ref.get(k))
        print(label, len(diff), "different", [(k, got.get(k), ref.get(k)) for k in diff[:4]])
        if diff:
            return False
    return True


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("probe")
    parser.add_argument("boards", nargs="+", type=Path)
    parser.add_argument("--server")
    args = parser.parse_args()
    raise SystemExit(int(not all([compare(args.probe, b, args.server) for b in args.boards])))
