"""Compare router_probe.via_span.main to a trusted KiCad source checkout."""

import argparse
from pathlib import Path
import subprocess
import tempfile

# Use the KiCad functions without linking the editor. Only the enum adapter,
# test loops and output encoding live here. 99 represents an undefined layer.
DRIVER = r"""
char code(VIATYPE kind) { return "TBDM"[static_cast<int>(kind)]; }

int main() {
    for (int n = 2; n <= 32; n += 2)
        for (int x = 0; x <= 64; ++x)
            for (int y = 0; y <= 64; ++y) {
                std::cout << code(ClassifyViaSpan(x, y, n));
                for (auto kind : {VIATYPE::THROUGH, VIATYPE::BLIND, VIATYPE::BURIED, VIATYPE::MICROVIA})
                    std::cout << code(ExplicitViaType(kind, x, y, n));
                for (int current = 0; current < 2*n; current += 2) {
                    auto target = MicroviaTargetLayer(current, x, y, n);
                    std::cout << ' ' << (target == UNDEFINED_LAYER ? 99 : target);
                }
                std::cout << '\n';
            }
}
"""


def reference(root):
    layers = (root / "include/layer_ids.h").read_text()
    spans = (root / "pcbnew/router/hdi_via_span.cpp").read_text()
    start = layers.index("inline bool IsCopperLayer(")
    source = """
#include <algorithm>
#include <iostream>
using PCB_LAYER_ID = int;
constexpr int F_Cu=0, B_Cu=2, In1_Cu=4, UNDEFINED_LAYER=-1, PCB_LAYER_ID_COUNT=128;
enum class VIATYPE { THROUGH, BLIND, BURIED, MICROVIA };
"""
    source += layers[start:layers.index("}", start) + 1] + "\n"
    source += spans[spans.index("int ViaSpanStackIndex("):spans.index("HDI_VIA_SPAN MakeViaSpan(")]
    source += spans[spans.index("VIATYPE ExplicitViaType("):spans.index("LSET RegionCopperLayers(")]
    with tempfile.TemporaryDirectory() as temp:
        exe = Path(temp) / "via-span"
        subprocess.run(["c++", "-std=c++17", "-O2", "-x", "c++", "-", "-o", exe],
                       input=source + DRIVER, text=True, check=True)
        return subprocess.check_output([exe], text=True).splitlines()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("probe", type=Path)
    parser.add_argument("kicad_source", type=Path)
    args = parser.parse_args()
    expected = reference(args.kicad_source)
    actual = subprocess.check_output([args.probe.resolve()], text=True).splitlines()
    pairs = 16 * 65 * 65
    if len(expected) != pairs or len(actual) != pairs:
        raise SystemExit(f"Expected {pairs} rows, got KiCad {len(expected)}, Blood {len(actual)}")
    errors = targets = 0
    for row, (want, got) in enumerate(zip(expected, actual)):
        stack, pair = divmod(row, 65 * 65)
        n = 2 * (stack + 1)
        targets += n
        if want != got:
            x, y = divmod(pair, 65)
            if errors < 10:
                print(f"{n} layers, pair ({x}, {y})  KiCad {want}  Blood {got}")
            errors += 1
    print(f"{pairs} spans, {4*pairs} explicit types, {targets} microvia targets, {errors} differing rows")
    return int(errors != 0)


if __name__ == "__main__":
    raise SystemExit(main())
