// Test-only reader. The shipping exporter has no OCCT dependency.
#include <BRepBndLib.hxx>
#include <BRepCheck_Analyzer.hxx>
#include <BRepGProp.hxx>
#include <BRepTools.hxx>
#include <BRep_Builder.hxx>
#include <Bnd_Box.hxx>
#include <GProp_GProps.hxx>
#include <STEPControl_Reader.hxx>
#include <Interface_Static.hxx>
#include <TopExp_Explorer.hxx>
#include <array>
#include <cmath>
#include <fstream>
#include <iostream>
#include <iomanip>
#include <sstream>
#include <string>
#include <stdexcept>

struct Measurements {
    std::array<double, 6> box;
    double volume;
};

Measurements measure(const char *path) {
    STEPControl_Reader reader;
    if (reader.ReadFile(path) != IFSelect_RetDone || reader.TransferRoots() < 1)
        throw std::runtime_error("cannot import STEP");
    const auto shape = reader.OneShape();
    TopExp_Explorer solids(shape, TopAbs_SOLID);
    if (!solids.More()) throw std::runtime_error("no solid");
    solids.Next();
    if (solids.More()) throw std::runtime_error("expected a single board body");
    if (!BRepCheck_Analyzer(shape).IsValid()) throw std::runtime_error("invalid B-rep");
    GProp_GProps props;
    BRepGProp::VolumeProperties(shape, props);
    if (!std::isfinite(props.Mass()) || props.Mass() <= 0)
        throw std::runtime_error("nonpositive volume");
    Bnd_Box box;
    BRepBndLib::AddOptimal(shape, box, false, false);
    Measurements m{{}, props.Mass()};
    auto &v = m.box;
    box.Get(v[0], v[1], v[2], v[3], v[4], v[5]);
    std::cout << path << " volume_mm3=" << props.Mass() << " bbox_mm=";
    for (auto x : v) std::cout << ' ' << x;
    std::cout << '\n';
    return m;
}

// STEP, or OpenCASCADE's own text, which XAO files wrap.
TopoDS_Shape solidsOf(const std::string &path) {
    const auto kind = path.substr(path.rfind('.') + 1);
    if (kind == "brep" || kind == "xao") {
        std::stringstream all;
        all << std::ifstream(path).rdbuf();
        auto text = all.str();
        if (const auto at = text.find("<![CDATA["); at != std::string::npos)
            text = text.substr(at + 9, text.find("]]>", at) - at - 9);
        std::istringstream in(text);
        TopoDS_Shape shape;
        BRepTools::Read(shape, in, BRep_Builder());
        if (shape.IsNull()) throw std::runtime_error("cannot read B-rep");
        return shape;
    }
    STEPControl_Reader reader;
    // Use the same transfer precision as STEP_PCB_MODEL::readSTEP.
    if (reader.ReadFile(path.c_str()) != IFSelect_RetDone ||
        !Interface_Static::SetIVal("read.precision.mode", 1) ||
        !Interface_Static::SetRVal("read.precision.val", 1.e-4) ||
        reader.TransferRoots() < 1)
        throw std::runtime_error("cannot import STEP");
    return reader.OneShape();
}

int main(int argc, char **argv) try {
    if (argc != 3) return 2;
    if (std::string(argv[1]) == "--solids") {
        const auto shape = solidsOf(argv[2]);
        std::cout << std::setprecision(15);
        for (TopExp_Explorer it(shape, TopAbs_SOLID); it.More(); it.Next()) {
            Bnd_Box box;
            BRepBndLib::AddOptimal(it.Current(), box, false, false);
            GProp_GProps props;
            BRepGProp::VolumeProperties(it.Current(), props, 1.e-8);
            std::array<double, 6> v;
            box.Get(v[0], v[1], v[2], v[3], v[4], v[5]);
            std::cout << "SOLID " << props.Mass();
            for (auto x : v) std::cout << ' ' << x;
            std::cout << '\n';
            if (!BRepCheck_Analyzer(it.Current()).IsValid()) std::cerr << "invalid solid\n";
        }
        // Areas without a height, as silkscreen and solder mask are.
        for (TopExp_Explorer it(shape, TopAbs_FACE, TopAbs_SOLID); it.More(); it.Next()) {
            Bnd_Box box;
            BRepBndLib::AddOptimal(it.Current(), box, false, false);
            GProp_GProps props;
            BRepGProp::SurfaceProperties(it.Current(), props, 1.e-8);
            std::array<double, 6> v;
            box.Get(v[0], v[1], v[2], v[3], v[4], v[5]);
            std::cout << "SHEET " << props.Mass();
            for (auto x : v) std::cout << ' ' << x;
            std::cout << '\n';
            if (!BRepCheck_Analyzer(it.Current()).IsValid()) std::cerr << "invalid sheet\n";
        }
        return 0;
    }
    auto actual = measure(argv[1]);
    auto reference = measure(argv[2]);
    std::cout << "volume_delta_mm3=" << actual.volume - reference.volume << '\n';
    for (unsigned i = 0; i < 6; ++i)
        if (std::abs(actual.box[i] - reference.box[i]) > 0.01)
            throw std::runtime_error("bounds differ by more than 10 um");
    return 0;
} catch (const std::exception &e) {
    std::cerr << e.what() << '\n';
    return 1;
}
