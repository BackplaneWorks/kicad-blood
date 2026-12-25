# KiCad Blood

A KiCad-compatible board and schematic engine written in Blood, with a desktop editor. It reads and
writes KiCad files and is the KiCad engine inside Backplane.

- `pkg/`: the engine. `kicad_cli` is a `kicad-cli` compatible command line, `kicad_ipc_server` serves
  KiCad's IPC API, `kicad_ffi` is the C library the desktop editor uses (`ffi/kicad_blood.h`).
- `gpui-app/`: the desktop editor (Rust, GPUI).
- `docs/`: architecture and IPC notes. `PARITY_MATRIX.md` lists what matches KiCad and what doesn't.

## Build

Needs the Blood compiler (0.0.20) and Python 3.9 or later. Linux, macOS and Windows:

```sh
python3 scripts/build-native.py            # command line, IPC server and library into build/
cd gpui-app && cargo build --release       # the desktop editor
```

## Test

```sh
blood test kicad_cli                       # or any other package in pkg/
```

Some tests and scripts compare against KiCad and real boards. Point `KICAD_CLI` at a KiCad
`kicad-cli`, and `BOARD_ROOT`, `KICAD_TEST_PROJECTS` and `KICAD_BOARDS` at a folder of projects.
Tests whose board isn't there are skipped.

## Licence

GPL-3.0-or-later, see `LICENSE` and `LICENSE.README`. Not part of KiCad and not endorsed by the
KiCad project.
