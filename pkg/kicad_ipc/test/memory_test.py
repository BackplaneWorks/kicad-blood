"""One long session on a big project: the server's memory levels off.

  memory_test.py SERVER BOARD.kicad_pcb   the project is copied, never written"""
import glob, json, os, re, resource, shutil, subprocess, sys, tempfile
from kipc import Client, ld, one, varint

COMMON, V2 = "kiapi.common.commands.", "kiapi.backplane.v2."


def main(server, board):
    size = os.path.getsize(board) >> 20
    with tempfile.TemporaryDirectory(prefix="mem-", dir=os.environ.get("BP_TMP") or None) as root:
        for f in glob.glob(os.path.dirname(board) + "/*.kicad_*"):
            if os.path.isfile(f):
                shutil.copy(f, root)
        # A runaway fails here and not on the machine.
        cap = lambda: resource.setrlimit(resource.RLIMIT_AS, (8 << 30, 8 << 30))
        proc = subprocess.Popen([server, "--socket", root + "/s", "--parent-pid", str(os.getpid())], stdout=subprocess.DEVNULL, preexec_fn=cap)

        def memory(key="VmRSS"):
            return int(re.search(key + r":\s+(\d+)", open(f"/proc/{proc.pid}/status").read())[1]) >> 10
        try:
            c = Client(root + "/s", "agent:memory")

            def ask(name, body):
                st, why, _, r = c.send(name, body)
                assert st == "AS_OK", (name, st, why)
                return r

            def v2(name, **args):
                return json.loads(one(ask(V2 + name, ld(1, json.dumps(args))), 1))

            def round_(kind, path, item, check):
                spec = varint(8) + varint(kind) + ld(4, os.path.basename(path))
                ask(COMMON + "OpenDocument", varint(8) + varint(kind) + ld(2, path))
                it = v2("ListItems", kinds=[item], sexpr=True)
                for x in it["items"][:3]:
                    v2("AtomicCommit", base_seq=v2("ListDocuments")["documents"][0]["seq"], edits=[dict(id=x["id"], delete=True)])
                    v2("UndoActor")
                ask(COMMON + "SaveDocumentToString", ld(1, spec))
                v2(check)
                ask(COMMON + "CloseDocument", ld(1, spec))
            sheets = sorted(glob.glob(root + "/*.kicad_sch"))
            seen = []
            for _ in range(5):
                round_(3, root + "/" + os.path.basename(board), "segment", "PcbRunDrc")
                for s in sheets:
                    round_(1, s, "symbol", "SchRunErc")
                seen.append(memory())
            peak = memory("VmHWM")
            assert seen[-1] <= seen[1] * 1.15 + 20, ("memory keeps growing", seen)
            assert peak < 200 + 25 * size, ("peak", peak, "MB for a board of", size)
            print(f"{os.path.basename(board)} and {len(sheets)} sheets opened, edited, checked and closed 5 times: {seen} MB, peak {peak} MB")
        finally:
            proc.kill()
            proc.wait()


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
