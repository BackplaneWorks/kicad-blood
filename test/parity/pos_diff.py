"""Compare ordered position files, excluding only producer and date headers."""
import os
import subprocess
import sys
import tempfile
from itertools import zip_longest
from pathlib import Path

from plot_diff import BOARDS, ORACLE


def export(cli, board, options, dest):
    env = os.environ.copy()
    env.pop('BLOOD_KICAD_BRIDGE', None)
    subprocess.run([cli, 'pcb', 'export', 'pos', *options.split(), board],
                   env=env, check=True, stdout=subprocess.DEVNULL, cwd=dest)
    file = dest / board.with_suffix('.csv' if 'csv' in options else '.pos').name
    data = file.read_text().splitlines()
    file.unlink()
    return [line for line in data if not line.startswith('### ')]


def main():
    failed = 0
    count = 0
    with tempfile.TemporaryDirectory() as tmp:
        boards = dict(BOARDS)
        # Additional demos exercise back-side placement on double-sided boards.
        for extra in sys.argv[2:]:
            boards[Path(extra).stem] = Path(extra).resolve()
        for name, path in boards.items():
            board = path.with_suffix('.kicad_pcb')
            for flags in ('', '--units mm --side front', '--side back --bottom-negate-x',
                          '--units mm --exclude-dnp --exclude-bom', '--smd-only',
                          '--exclude-fp-th --use-drill-file-origin --bottom-negate-x'):
                for fmt in ('', '--format csv'):
                    args = f'{fmt} {flags}'
                    expected = export(ORACLE, board, args, Path(tmp))
                    actual = export(Path(sys.argv[1]).resolve(), board, args, Path(tmp))
                    count += 1
                    if actual != expected:
                        failed += 1
                        diff = [(a,b) for a,b in zip_longest(expected, actual) if a != b]
                        print(name, args, len(diff), diff[0], flush=True)
        for flag, arg in [('--units', 'inch'), ('--side', 'bottom')]:
            results = []
            for cli in (ORACLE, Path(sys.argv[1]).resolve()):
                result = subprocess.run([cli, 'pcb', 'export', 'pos', flag, arg, board],
                                        cwd=tmp, capture_output=True,
                                        env={**os.environ, 'BLOOD_KICAD_BRIDGE': ''})
                results.append((result.returncode, result.stderr))
            assert results[0][0] == 1 and results[0] == results[1], results
    print(f'{count-failed}/{count} position files matched')
    return int(bool(failed))


if __name__ == '__main__':
    sys.exit(main())
