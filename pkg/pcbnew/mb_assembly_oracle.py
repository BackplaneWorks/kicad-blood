"""Compare drc_probe.mb_assembly.main with the fork's connector solver on its mezzanine demo.

Pass the probe executable and the KiCad source root. Requires C++20 and nlohmann/json.hpp.
Only in-memory instances and mates change. Interferences here use boxes, not STEP solids.
"""
import argparse
import json
import math
import os
from pathlib import Path
import random
import subprocess
import tempfile


DRIVER = r'''
#include <iostream>
#include <nlohmann/json.hpp>
#include <multiboard/mb_assembly_solver.h>
using namespace MULTIBOARD;
using J = nlohmann::json;

int main(int, char** argv) {
    auto s = MB_SCHEMATIC::Load(argv[1]);
    auto orig = MB_ASSEMBLY::Load(argv[2]);
    if (orig.instances.size() != 3 || orig.mates.size() != 1) return 2;
    std::string line;
    while (std::getline(std::cin, line)) {
        auto q = J::parse(line);
        auto a = orig;
        q.at("rot").get_to(a.instances[0].transform.rotation_deg);
        q.at("pos").get_to(a.instances[0].transform.translation_mm);
        auto& m = a.mates[0];
        m.offset_x_mm = q.at("offset")[0];
        m.offset_y_mm = q.at("offset")[1];
        m.rotate_deg = q.at("yaw");
        m.flip = q.at("flip");
        m.standoff_mm = q.at("standoff");
        int mode = q.at("mode");
        if (mode == 1) a.mates.clear();
        if (mode == 2) m.from_connector = "missing";
        if (mode == 3) m.to_instance = "missing";
        if (mode == 4) a.instances[1].fixed = true;
        if (mode == 5 || mode == 6) {
            a.instances[2] = a.instances[0];
            a.instances[2].id = "third";
            a.instances[2].fixed = false;
            auto next = m;
            next.id = "next";
            next.from_instance = a.instances[1].id;
            next.to_instance = "third";
            a.mates.insert(a.mates.begin(), next);
            if (mode == 6) a.mates[1].from_instance = "third";
        }
        std::vector<std::string> errors;
        ResolveConnectorMates(a, errors);
        J hits = J::array(), pins = J::array();
        for (auto& c : CheckAssemblyInterferences(a, q.at("gap")))
            hits.push_back({{"overlap_min", c.overlap_min}, {"overlap_max", c.overlap_max},
                            {"pair", {{"first_instance", c.first_instance}, {"first_component", c.first_component},
                            {"second_instance", c.second_instance}, {"second_component", c.second_component},
                            {"clearance_mm", c.clearance_mm}}}});
        for (auto& p : VerifyMatedPinAlignment(s, a, q.at("tolerance")))
            pins.push_back({{"mate_id", p.mate_id}, {"from_pin", p.from_pin}, {"to_pin", p.to_pin},
                            {"lateral_error_mm", p.lateral_error_mm}, {"z_gap_mm", p.z_gap_mm},
                            {"aligned", p.aligned}});
        std::cout << J({errors, J::parse(ToAssemblyManifestJson(a)), hits, pins}).dump() << '\n';
    }
}
'''


def build(root, temp):
    src = root / "common/multiboard"
    (temp / "json_common.h").write_text("#include <nlohmann/json.hpp>\n")
    driver = temp / "compare.cpp"
    driver.write_text(DRIVER)
    exe = temp / "reference"
    subprocess.run([os.environ.get("CXX", "c++"), "-std=c++20", "-I", temp,
                    "-I", root / "include", driver, src / "mb_types.cpp",
                    src / "mb_discovery.cpp", src / "mb_assembly_solver.cpp", "-o", exe], check=True)
    return exe


def case(rng, i):
    def vector(n, size=3):
        return [rng.uniform(-n, n) for _ in range(size)]

    if not i:
        return dict(rot=[0]*3, pos=[0]*3, offset=[0]*2, yaw=0, flip=False,
                    standoff=10, gap=0, tolerance=.25, mode=0)
    rot = vector(180)
    if i % 3 == 0:
        rot[1] = rng.choice([-90, 90, 89.95, -89.95])
    return dict(rot=rot, pos=vector(25), offset=vector(2, 2), yaw=rng.uniform(-180, 180),
                flip=bool(rng.randrange(2)), standoff=rng.uniform(-2, 12),
                gap=rng.choice([0, .25, 4]), tolerance=rng.uniform(.1, 4), mode=i % 7)


def compare(a, b, path):
    if isinstance(a, dict):
        assert a.keys() == b.keys(), (path, a.keys(), b.keys())
        for key in a:
            compare(a[key], b[key], f"{path}.{key}")
    elif isinstance(a, list):
        assert len(a) == len(b), (path, len(a), len(b))
        for i, (x, y) in enumerate(zip(a, b)):
            compare(x, y, f"{path}[{i}]")
    elif type(a) in (float, int):
        assert type(b) in (float, int) and math.isclose(a, b, abs_tol=1e-8, rel_tol=0), (path, a, b)
    else:
        assert type(a) is type(b) and a == b, (path, a, b)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("probe", type=Path)
    parser.add_argument("root", type=Path)
    parser.add_argument("--count", type=int, default=210)
    parser.add_argument("--seed", type=int, default=174)
    args = parser.parse_args()
    if args.count < 1 or not __debug__:
        parser.error("use a positive count and enable Python assertions")
    demo = args.root.resolve() / "demos/multiboard-mezzanine"
    files = [demo / "system.kicad_mbsch", demo / "system.kicad_mbasm"]
    rng = random.Random(args.seed)
    lines = "".join(json.dumps(case(rng, i)) + "\n" for i in range(args.count))
    with tempfile.TemporaryDirectory() as tmp:
        temp = Path(tmp)
        ref = build(args.root, temp)
        path = temp / "queries"
        path.write_text(lines)
        want = subprocess.check_output([ref, *files], input=lines, text=True).splitlines()
        output = subprocess.check_output([args.probe.resolve(), *files, path], text=True)
        # The assembly manifest is pretty-printed and can span multiple lines.
        decoder = json.JSONDecoder()
        got = []
        offset = 0
        while offset < len(output):
            if output[offset].isspace():
                offset += 1
                continue
            value, offset = decoder.raw_decode(output, offset)
            got.append(value)
        assert len(want) == len(got) == args.count
        errors = hits = pins = 0
        for i, (a, b) in enumerate(zip(want, got)):
            expected = json.loads(a)
            compare(expected, b, f"case {i}")
            errors += len(expected[0])
            hits += len(expected[2])
            pins += len(expected[3])
        print(f"seed={args.seed} cases={args.count} errors={errors} hits={hits} pins={pins}")


if __name__ == "__main__":
    main()
