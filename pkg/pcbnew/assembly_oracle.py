"""Compare Blood with the fork's CheckAssemblyBounds and ApplyAssemblyMates.

Build drc_probe.assembly.main and pass its path and the KiCad source root.
Requires C++20 and nlohmann/json.hpp. No model files or STEP solids are read.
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
#include "assembly_model.h"
int main() {
    using J = nlohmann::json;
    std::string line;
    while (std::getline(std::cin, line)) {
        auto q = J::parse(line);
        auto m = ASSEMBLY_MANIFEST::FromJson(q.at("manifest"));
        J hits = J::array(), poses = J::array();
        for (auto& c : CheckAssemblyBounds(m, q.at("clearance_mm").get<double>()))
            hits.push_back({c.first, c.second, c.clearance_mm});
        bool ok = ApplyAssemblyMates(m);
        if (ok) for (auto& i : m.instances)
            poses.push_back({i.transform.translation, i.transform.rotation});
        std::cout << J({hits,ok,poses}).dump() << '\n';
    }
}
'''


def build(root, temp):
    src = root / "pcbnew" / "assembly"
    # Only the JSON type is used here, without the GUI conversion helpers.
    (temp / "json_common.h").write_text("#include <nlohmann/json.hpp>\n")
    driver = temp / "compare.cpp"
    driver.write_text(DRIVER)
    exe = temp / "reference"
    subprocess.run([os.environ.get("CXX", "c++"), "-std=c++20", "-I", temp,
                    "-I", src, src / "assembly_model.cpp", driver, "-o", exe], check=True)
    return exe


def case(rng, index):
    def triple(n):
        return [rng.randint(-n, n) for _ in range(3)]

    rows, mates = [], []
    for i in range(rng.randint(3, 8)):
        rot = triple(180)
        if index % 5 == 0:
            rot[1] = rng.choice([-90, 90, 89.95, -89.95])
        row = dict(id=str(i), source=f"{i}.step", kind="part",
                   transform=dict(translation=triple(12), rotation=rot))
        if i < 2 or rng.random() < .75:
            row["bounds"] = dict(minimum=[-2, -4, -1], maximum=[9, 7, 2])
        rows.append(row)
        if i:
            mates.append(dict(id=f"m{i}", type=rng.choice(["point", "axis"]),
                              first_instance=str(rng.randrange(i)), second_instance=str(i),
                              first=triple(10), second=triple(10), first_axis=triple(10),
                              second_axis=triple(10), opposing=bool(rng.randrange(2))))
    mode = index % 20
    if mode == 1:
        mates[0].update(type="axis", first_axis=[0, 0, 0])
    elif mode == 2:
        mates[1]["second_instance"] = "1"
    elif mode == 3:
        mates[0]["first_instance"] = "1"
    elif mode == 4:
        mates[1]["id"] = mates[0]["id"]
    elif mode == 5:
        rows.append(rows[0].copy())
    elif mode == 6:
        mates[0]["id"] = ""
    elif mode == 7:
        rows.append(dict(id="", source="extra.step", transform=rows[0]["transform"]))
    anchor = {8: "2", 9: "missing", 10: "0"}.get(mode, "")
    if mode == 11:
        mates[1]["clearance_mm"] = -1
    elif mode == 12:
        mates[1]["first_instance"] = "absent"
    elif mode == 13:
        mates[1]["type"] = "unknown"
    elif mode == 14:
        rows[1]["kind"] = "unknown"
    rng.shuffle(mates)
    return dict(manifest=dict(anchor=anchor, instances=rows, mates=mates), clearance_mm=rng.choice([0, 1, 4]))


def vector(x):
    return dict(zip("xyz", x))


def core(m):
    rows = [dict(id=i["id"], kind=i.get("kind", "board"), pose=dict(pos=vector(i["transform"]["translation"]),
                                      rot=vector(i["transform"]["rotation"])))
            for i in m["instances"]]
    mates = [dict(id=t["id"], kind=t["type"], fixed_instance=t["first_instance"],
                  moving_instance=t["second_instance"], fixed_anchor=vector(t["first"]),
                  moving_anchor=vector(t["second"]), first_axis=vector(t["first_axis"]),
                  second_axis=vector(t["second_axis"]), opposing=t["opposing"],
                  clearance_mm=t.get("clearance_mm", 0))
             for t in m["mates"]]
    return dict(anchor=m["anchor"], instances=rows, mates=mates)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("probe", type=Path)
    parser.add_argument("root", type=Path)
    parser.add_argument("--seed", type=int, default=174)
    parser.add_argument("--count", type=int, default=500)
    args = parser.parse_args()
    if args.count < 1 or not __debug__:
        parser.error("use a positive count and enable Python assertions")
    rng = random.Random(args.seed)
    cases = [case(rng, i) for i in range(args.count)]
    with tempfile.TemporaryDirectory() as tmp:
        temp = Path(tmp)
        ref = build(args.root, temp)

        def lines(rows):
            return "".join(json.dumps(row) + "\n" for row in rows)

        def run(op, rows):
            path = temp / op
            path.write_text(lines(rows))
            output = subprocess.check_output([args.probe.resolve(), "assembly." + op, path], text=True)
            return list(map(json.loads, output.splitlines()))

        expected = subprocess.check_output([ref], input=lines(cases), text=True)
        bounds = run("check_bounds", cases)
        resolved = run("resolve_mates", (core(c["manifest"]) for c in cases))
        total = poses = rejected = 0
        for i, (line, hits, result) in enumerate(zip(expected.splitlines(), bounds, resolved, strict=True)):
            want, ok, transforms = json.loads(line)
            assert len(want) == len(hits), (i, want, hits)
            for (a, b, gap), h in zip(want, hits):
                assert (a, b) == (h["first_instance"], h["second_instance"]), (i, a, b, h)
                assert abs(gap-h["clearance_mm"]) < 1e-8, (i, gap, h)
            total += len(hits)
            assert ok == (not result["error"]), (i, ok, result["error"])
            if not ok:
                assert result["solved_count"] == 0, i
                for before, after in zip(core(cases[i]["manifest"])["instances"],
                                         result["manifest"]["instances"], strict=True):
                    assert before["pose"] == after["pose"], (i, before, after)
                rejected += 1
                continue
            for (pos, rot), row in zip(transforms, result["manifest"]["instances"], strict=True):
                for k, p, r in zip("xyz", pos, rot):
                    assert abs(p-row["pose"]["pos"][k]) < 1e-8, (i, pos, row)
                    assert abs(math.remainder(r-row["pose"]["rot"][k], 360)) < 1e-8, (i, rot, row)
                poses += 1
        print(f"seed={args.seed} cases={len(cases)} hits={total} poses={poses} rejected={rejected}")


if __name__ == "__main__":
    main()
