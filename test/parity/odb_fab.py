"""Verify dimension art, fine text and references on boards with old layer names."""
import os
from pathlib import Path
import sys
import tempfile

from interchange_diff import ORACLE, export, leftovers, odb
from odb_archive import feature_ids


# Circles stay arcs and footprint edges join board edges. The last three fixtures
# have clipped or incomplete contours, where KiCad suppresses the route.
ROUT_ARCS = {
    "api_kitchen_sink": 2, "issue24312": 6, "odb_circles": 1,
    "tinytapeout-demo": 12, "fw16_MCIO8i": 36, "issue8909": 18, "issue24885": 0,
    "edgecuts-circles-only": 0, "constraints": 0,
}


def check(cli, board, legacy=False):
    with tempfile.TemporaryDirectory(dir=os.getenv("BP_TMP")) as directory:
        ref, tree = Path(directory, "ref"), Path(directory, "native")
        export(ORACLE, "odb", board, ref)
        export(cli, "odb", board, tree)
        want, got = odb(ref), odb(tree)
        if legacy:
            print(board.stem, feature_ids(tree), "resolved feature references")
            keys = ["eda layers"]
        elif board.stem == "jetson-agx-thor-baseboard":
            # Oversized NPTH lands appear on all ten layers. Vias through
            # protruding custom copper need the drill's via-in-pad flag.
            keys = sorted(k for k in want.keys() | got.keys()
                          if ".cu: " in k or k.startswith("drill_") or
                          k.partition(": ")[0] in {"f.mask", "b.mask", "f.paste", "b.paste",
                                                  "f.silkscreen", "b.silkscreen", "user.drawings", "overlay",
                                                  "user.eco1", "user.eco2",
                                                  "f.fab", "b.fab", "f.courtyard", "b.courtyard"})
            # Check every placement including both REF** logos independently
            # of the optional STEP mesher used for height attributes.
            places = sorted(row[0] for row in want["top parts"])
            assert any(row[4] == "REF**_1" for row in places)
            assert places == sorted(row[0] for row in got["top parts"])
            assert want["user.drawings: line"]
            assert want["overlay: arc"] and want["overlay: line"]
            assert want["user.eco1: surface"] and want["user.eco2: surface"]
            keys.extend(["eda packages", "eda nets", "matrix", "matrix/stackup.xml", "files"])
            sheets = sorted(k for k in want if "/dielectric_" in k and k.endswith("/attrlist"))
            assert "steps/pcb/layers/dielectric_3_2/attrlist" in sheets
            keys.extend(sheets)
            assert len([k for k in keys if k.endswith(".cu: pad") and not k.startswith("drill_")]) == 10
            assert want["drill_plated_f.cu-b.cu: pad"]
        elif board.stem.startswith("multichannel_mixer"):
            # X-major plated slots and a fully rounded connector land.
            slots = "drill_plated_f.cu-b.cu: line"
            assert len(want[slots]) == 35 and want["eda packages"]
            keys = [slots, "eda packages"]
        elif board.stem == "CM5_MINIMA_3":
            # KiBuzzard uses tiny labels. Also check external-layer-only
            # drill points and punctuation in the dielectric names.
            keys = ["f.silkscreen: line", "b.silkscreen: line", "netlist points",
                    "drill_plated_f.cu-b.cu: pad"]
            keys.extend(k for k in want if "/dielectric_" in k and k.endswith("/attrlist"))
            assert len(keys) > 4 and all(want[k] for k in keys)
        elif board.stem in ("issue18878", "api_kitchen_sink"):
            # A shared copper/mask track has a different width on each layer.
            keys = [f"{layer}: {kind}" for layer in ("f.mask", "b.mask", "f.paste", "b.paste")
                    for kind in ("line", "arc")]
            assert want["f.mask: line"]
            if board.stem == "api_kitchen_sink":
                assert want["f.mask: arc"]
                # The exposed via and the front-only plugged via both open
                # the back mask. The plug also has a drill FID on its net.
                keys.extend(["matrix", "matrix/stackup.xml", "eda layers", "eda nets",
                             "f.mask: pad", "b.mask: pad", "drill_plated_f.cu-b.cu: pad"])
                keys.extend(k for k in want.keys() | got.keys()
                            if k.startswith(("plugging_", "covering_", "tenting_")))
                assert len(want["plugging_front: pad"]) == 1
                for data in (want, got):
                    drills = data["drill_plated_f.cu-b.cu: pad"]
                    types = [dict(attrs)[".ipc_via_type_top"] for _, attrs in drills
                             if ".ipc_via_type_top" in dict(attrs)]
                    assert sorted(types) == ["1", "4", "7"], types
                assert len(want["b.mask: pad"]) == 6
                feature_ids(tree)
                for layer in ("f.mask", "f.cu"):
                    key = f"{layer}: pad"
                    def fill(records):
                        return [row for row in records if row[0][1:3] == (172, -56.5)]
                    assert len(fill(want[key])) == 1 and fill(want[key]) == fill(got[key])
        elif board.stem in ("custom_pad_mask_split", "padstacks", "time_calculations", "via_stacks"):
            # A through layer first, then blind and buried spans in physical
            # order. Back-side blind drills must carry the direction flag.
            keys = ["matrix", "matrix/stackup.xml"]
            keys.extend(sorted(k for k in want.keys() | got.keys()
                               if k.startswith(("tenting_", "steps/pcb/layers/drill_plated_"))
                               or k.startswith("drill_plated_")))
            if board.stem in ("custom_pad_mask_split", "padstacks"):
                for start in ("in3.cu", "in4.cu"):
                    assert (".drill_layer_direction=bottom2top",) in want[
                        f"steps/pcb/layers/drill_plated_{start}-b.cu/attrlist"]
                assert len(want["tenting_front: pad"]) == 10
                assert len(want["tenting_back: pad"]) == 11
        elif board.stem in ("slot_machining", "pad_backdrill", "reverse_backdrill", "npth_pressfit",
                            "npth_pressfit_slot", "backdrill"):
            keys = ["matrix", "matrix/stackup.xml", "misc/metadata.xml"]
            keys.extend(sorted(k for k in want.keys() | got.keys()
                               if k.startswith(("drill", "steps/pcb/layers/drill", "rout: "))))
            passes = {"slot_machining": 1, "pad_backdrill": 1, "reverse_backdrill": 2, "backdrill": 3}
            for i in range(1, passes.get(board.stem, 0) + 1):
                assert want[f"drill{i}: pad"] and want[f"drill{i} tools"]
            if board.stem == "slot_machining":
                slots = want["drill_plated_front-back: line"]
                assert any("post_machining_bottom_depth" in dict(attrs) for _, attrs in slots)
                assert any(".plated_type" in dict(attrs) for _, attrs in slots)
        elif board.stem == "soldermask_shape":
            # The same footprint polygon has a distinct rounded mask boundary.
            keys = sorted(k for k in want.keys() | got.keys() if k.startswith(("f.mask: ", "f.cu: ")))
            assert len(want["f.cu: line"]) == 4 and len(want["f.mask: line"]) == 38
            assert want["f.cu: surface"] and want["f.mask: surface"]
        elif board.stem == "fw16_MCIO8i":
            # Ten shared copper/mask circles and a non-electrical mask zone.
            keys = sorted(k for k in want.keys() | got.keys() if k.startswith(("b.mask: ", "f.mask: ", "b.cu: ", "f.cu: ")))
            assert want["f.mask: surface"] and len(want["b.mask: pad"]) == 24
        elif board.stem == "complex_hierarchy":
            keys = ["bottom_copper: surface", "top_copper: surface"]
            assert any(".tear_drop" in dict(row[1]) for key in keys for row in want[key])
            keys.append("eda packages")
            assert want["eda packages"]
        elif board.stem.startswith("issue24875"):
            # The trapezoid is on the back of a front-side footprint. Compare
            # board-space copper and expanded mask plus package-local geometry.
            keys = sorted(k for k in want.keys() | got.keys() if k.startswith(("b.cu: ", "b.mask: ")))
            keys.append("eda packages")
            assert want["b.cu: surface"] and want["b.mask: surface"]
            feature_ids(tree)
        elif board.stem in ROUT_ARCS and board.stem != "constraints":
            keys = []
        else:
            keys = sorted(k for k in want.keys() | got.keys() if k.startswith("f.fab: "))
            assert want["f.fab: line"]
            if board.stem == "StickHub":
                keys.extend(sorted(k for k in want.keys() | got.keys() if k.startswith(("f.mask: ", "b.mask: "))))
                keys.extend(["matrix", "eda packages"])
                assert want["eda packages"]
                assert want["f.mask: surface"] and want["f.mask: line"]
            if board.stem == "constraints":
                keys.append("misc/metadata.xml")
        if board.stem in ROUT_ARCS:
            assert len(want["rout: arc"]) == ROUT_ARCS[board.stem]
            assert want["profile: surface"]
            keys.extend(["rout: header", "rout: line", "rout: arc", "profile: surface"])
        for key in keys:
            missing, extra, a, b = leftovers(want[key], got[key])
            assert not (missing or extra), (board.name, key, missing, extra, a, b)
            print(board.stem, key, len(want[key]), "matched")


if __name__ == "__main__":
    demos = Path(os.getenv("KICAD_DEMOS", ".ref/Backplane_KiCad/demos"))
    check(sys.argv[1], demos.parent / "qa/data/cli/artwork_generation_regressions/ZoneFill-4.0.7.kicad_pcb", True)
    check(sys.argv[1], demos / "complex_hierarchy/complex_hierarchy.kicad_pcb")
    check(sys.argv[1], demos / "tiny_tapeout/tinytapeout-demo.kicad_pcb")
    check(sys.argv[1], demos / "constraints/constraints.kicad_pcb")
    check(sys.argv[1], demos / "stickhub/StickHub.kicad_pcb")
    for name in ("issue24875", "issue24875_capstraight", "issue24875_fullround"):
        check(sys.argv[1], demos.parent / "qa/data/pcbnew" / name / (name + ".kicad_pcb"))
    for suffix in ("", "-unrouted"):
        check(sys.argv[1], demos / "multichannel" / ("multichannel_mixer" + suffix + ".kicad_pcb"))
    check(sys.argv[1], demos / "cm5_minima/CM5_MINIMA_3.kicad_pcb")
    for name in ("issue18878", "api_kitchen_sink"):
        check(sys.argv[1], demos.parent / "qa/data/pcbnew" / (name + ".kicad_pcb"))
    check(sys.argv[1], demos.parent / "qa/data/pcbnew/issue24690/soldermask_shape.kicad_pcb")
    check(sys.argv[1], demos.parent / "qa/data/pcbnew/issue24772/fw16_MCIO8i.kicad_pcb")
    for name in ("issue24312/issue24312", "issue25089/odb_circles", "issue8909",
                 "issue24885/issue24885", "ipc2581/edgecuts-circles-only"):
        check(sys.argv[1], demos.parent / "qa/data/pcbnew" / (name + ".kicad_pcb"))
    for name in ("odbpp/custom_pad_mask_split", "padstacks", "time_calculations", "via_stacks"):
        check(sys.argv[1], demos.parent / "qa/data/pcbnew" / (name + ".kicad_pcb"))
    for name in ("slot_machining", "pad_backdrill", "reverse_backdrill", "npth_pressfit", "npth_pressfit_slot"):
        check(sys.argv[1], demos.parent / "qa/data/pcbnew/odbpp" / (name + ".kicad_pcb"))
    check(sys.argv[1], demos.parent / "qa/data/pcbnew/issue25021/backdrill.kicad_pcb")
    jetson = demos / "jetson-agx-thor-baseboard/jetson-agx-thor-baseboard.kicad_pcb"
    if jetson.is_file():
        check(sys.argv[1], jetson)
