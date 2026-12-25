"""KiCad's JSON library against our reading of the simulator's settings file: damaged texts, refused in which words.

  ems_json_oracle.py PROBE BOARD.kicad_pcb JSON.HPP [--seed N] [--count N]

PROBE is `blood build drc_probe.check.main`, JSON.HPP KiCad's thirdparty/nlohmann_json/nlohmann/json.hpp.
Texts are read as KiCad does, `stream >> json`; what is wrong with the values in them is ems_oracle.py's to compare."""
import argparse, collections, json, os, random, subprocess, sys, tempfile

SAY = r'''#include JSON
#include <fstream>
#include <iostream>
#include <sstream>
int main( int, char** v )
{
    std::ifstream f( v[1], std::ios::binary );
    std::string   n;
    while( std::getline( f, n ) )
    {
        std::string s( std::stoul( n ), 0 ), out;
        f.read( s.data(), s.size() );
        std::istringstream i( s );
        try { nlohmann::json j; i >> j; }
        catch( const std::exception& e ) { out = e.what(); }
        std::cout << nlohmann::json( out ).dump( -1, ' ', true, nlohmann::json::error_handler_t::replace ) << "\n";
    }
}
'''
WHOLE = ['{"schema_version": 1, "scope": 0, "ports": [{"id": 1, "x_mm": -2.5e+1, "name": "P\\u00dc"}, {}], "solver": {"f_stop_ghz": 10.0, "x": null}}',
         '{\n    "schema_version": 1,\n    "selected_net_names": [\n        "GND\\n",\n        "\\ud83d\\ude00 Ü 漢 😀"\n    ],\n    "use_global_solver_settings": false\n}\n',
         '[1, 2, [true, false, null], {"a": -0.0e-1}]', '"text"', '-12', 'true', '{}', '[]', '\ufeff{"a": 1}', '']
BITS = ['"', "\\", "{", "}", "[", "]", ",", ":", " ", "\n", "\t", "\r", "\0", "\b", "\x1f", "\x7f", "-", "+", ".", "e", "E", "0", "1", "9", "1e999", "-1e400", "tru", "nul", "/", "//", "\\u", "\\ud800",
        "\\udc00", "\\ud83d\\ude00", "\\ud83d\\n", "\\u12g4", "\\x", "é", "漢", "\ufeff", "01", "-a", "1.", "2e", "2e+", "'", "NaN"]


def damaged(r):
    s = r.choice(WHOLE)
    for _ in range(r.choice([0, 1, 1, 1, 2, 3])):
        i = r.randint(0, len(s)); j = min(len(s), i + r.choice([0, 0, 1, 1, 2, 5]))
        s = s[:i] + r.choice(BITS + ["", ""]) + s[j:]
        if r.random() < .15: s = s[:r.randint(0, len(s))]
    return s


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("probe"); ap.add_argument("board"); ap.add_argument("json")
    ap.add_argument("--seed", type=int, default=1); ap.add_argument("--count", type=int, default=100000)
    a = ap.parse_args()
    r = random.Random(a.seed)
    texts = [damaged(r) for _ in range(a.count)]
    with tempfile.TemporaryDirectory() as d:
        at = lambda n: os.path.join(d, n)
        open(at("say.cpp"), "w").write(SAY)
        subprocess.run(["c++", "-std=c++20", "-O1", '-DJSON="%s"' % os.path.abspath(a.json), "-o", at("say"), at("say.cpp")], check=True)
        with open(at("texts"), "wb") as f:
            for t in texts: f.write(b"%d\n%s" % (len(t.encode()), t.encode()))
        with open(at("asked"), "w") as f:
            for t in texts: f.write(json.dumps({"op": "read", "sidecar": t}) + "\n")
        theirs = [json.loads(x) for x in subprocess.run([at("say"), at("texts")], capture_output=True, check=True, text=True).stdout.splitlines()]
        ours = [json.loads(x).get("error", "") for x in subprocess.run([a.probe, "ems", a.board, at("asked")], capture_output=True, check=True, text=True).stdout.splitlines()]
    ours = ["" if x.startswith("[json.exception.type_error") else x for x in ours]
    wrong = [(t, x, y) for t, x, y in zip(texts, ours, theirs) if x != y]
    for t, x, y in wrong[:12]: print("%r\n  %r\n  KiCad %r" % (t, x, y))
    kinds = collections.Counter(y.split("last read")[0].split(": ", 1)[-1] for y in theirs)
    print("%d texts, %d refused in %d ways, %d differ" % (len(texts), sum(map(bool, theirs)), len(kinds) - 1, len(wrong) + abs(len(ours) - len(texts))))
    sys.exit(bool(wrong) or len(ours) != len(texts) or len(theirs) != len(texts))
