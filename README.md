# KiCad Blood

**Experimental.** KiCad Blood is not a replacement for KiCad yet. Keep regular KiCad installed, use it
for production boards, and check anything you send to a fab against its output.

KiCad Blood is a port of KiCad's board and schematic engine from C++ to the Blood programming
language, with a desktop editor written in Rust on GPUI. It opens and saves KiCad 10 files, runs ERC and DRC,
exports fabrication files and answers KiCad's IPC API. [Backplane](https://github.com/BackplaneWorks/Backplane)
uses it as an experimental KiCad engine.

![The board editor with KiCad's kit-dev-coldfire-xilinx_5213 demo open](docs/images/pcb-editor.png)

Experimental builds for Linux (x86_64), macOS (Apple silicon) and Windows (x86_64) are on the
[releases page](https://github.com/BackplaneWorks/kicad-blood/releases). They contain the command line, the
IPC server, the C library and KiCad's symbol, footprint and 3D model libraries. The desktop editor has to be
built from source.

![The schematic editor with KiCad's cm5_minima demo open](docs/images/schematic-editor.png)

## What works

[PARITY_MATRIX.md](PARITY_MATRIX.md) lists each command and editor, how it was compared with KiCad, and
where the two still differ. Read the row for the feature you need before you rely on it.

- The reference is `kicad-cli` 10.99.0-bp.17.4, from
  [Backplane's KiCad fork](https://github.com/BackplaneWorks/Backplane_KiCad).
- DRC, the router and the desktop editor are marked partial.
- ODB++ export is refused by default.
- When the command line can't do a job itself, it exits with an error. Set `BLOOD_KICAD_BRIDGE` to the path
  of a KiCad `kicad-cli` to pass those jobs on to it.

## Build

You need Python 3.9 or later and the Blood 0.0.20 compiler, on your `PATH` or in `~/.blood/bin`. The editor
also needs a current stable Rust toolchain and libclang, which bindgen uses.

```sh
python3 scripts/build-native.py
```

This writes `blood-kicad-cli`, `kicad-blood-ipc` and the `kicad_blood` library to `build/` and smoke-tests
them. Add `--only cli`, `--only ipc` or `--only ffi` to build one of them.

## Run

The command line takes the same commands as `kicad-cli`:

```sh
build/blood-kicad-cli pcb drc board.kicad_pcb
build/blood-kicad-cli pcb export gerbers -o gerbers/ board.kicad_pcb
```

To build and start the editor, from the top of the checkout:

```sh
export BACKPLANE_KICAD_BLOOD="$PWD"      # where the editor finds build/blood-kicad-cli
cargo run --release --manifest-path gpui-app/Cargo.toml -- board.kicad_pcb
```

## Test

```sh
blood test kicad_cli                     # or another package in pkg/
```

The scripts in `scripts/` and `test/parity/` compare results with KiCad. Set `KICAD_CLI` to the `kicad-cli` to
compare with, and `BOARD_ROOT`, `KICAD_TEST_PROJECTS` and `KICAD_BOARDS` to your folder of KiCad projects.
Those projects are not in this repository.

## Layout

| Path | Contents |
| --- | --- |
| `pkg/` | The engine, in Blood. `kicad_sexpr` reads and writes files, `kicad_doc` holds the open document, `eeschema` and `pcbnew` do connectivity, ERC, DRC, zones and routing. |
| `pkg/kicad_cli`, `pkg/kicad_ipc_server`, `pkg/kicad_ffi` | The command line, the IPC server and the C library. |
| `ffi/kicad_blood.h` | The C header, generated from `pkg/kicad_ffi`. |
| `gpui-app/` | The desktop editor, in Rust. |
| `docs/` | [Architecture](docs/ARCHITECTURE.md) and the [IPC contract](docs/IPC_10X.md). The IPC document describes the target, not all of which is built. |

A save replaces only the items you edited and leaves the rest of the file's text as it was.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE), and [LICENSE.README](LICENSE.README) for the code and data that come
from KiCad and other projects. KiCad Blood is not part of KiCad and is not endorsed by the KiCad project.
