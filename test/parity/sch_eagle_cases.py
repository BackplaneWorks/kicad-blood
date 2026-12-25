import random' in c['input'].get('command',''): src=c['input']['command']
a=src.index('import random'); b=src.index('\nE\n',a)
s=src[a:b]
s=s.replace("import random\nr=random.Random(5)\n",'''#!/usr/bin/env python3
"""Writes Eagle schematics with what KiCad's test files lack: modules, variants, buses, turned parts, random wiring.

    sch_eagle_cases.py FOLDER [HOW_MANY_RANDOM]

Then: sch_import_diff.py BIN FOLDER"""
import os, random, sys

''').replace("d = sys.argv[1]
os.makedirs(d, exist_ok=True)","d = sys.argv[1]\nos.makedirs(d, exist_ok=True)").replace("for k in range(int(sys.argv[2]) if len(sys.argv) > 2 else 14):","for k in range(int(sys.argv[2]) if len(sys.argv) > 2 else 14):").replace("# 'text' above uses a str layer for the first\n","")
open('test/parity/sch_eagle_cases.py','w').write(s+'\n')
p='PARITY_MATRIX.md'; t=open(p).read()
t=t.replace("The vintage PC-CAPS file is rejected on detection. Altium, Eagle, CADSTAR, EasyEDA, EasyEDA Pro,","The vintage PC-CAPS file is rejected on detection. EasyEDA Standard imports natively. Eagle imports natively, XML and binary (versions 3 to 5): all 5 schematics of KiCad's tests give the same files, messages and report. Where one module is on a sheet twice, KiCad's file keeps only the designators of the last one and ours those of all, with the link to the exported child as for P-CAD. A design without any library leaves no empty library file. Eagle files that are not valid XML go to KiCad. Altium, CADSTAR, EasyEDA Pro,")
t=t.replace("`pkg/kicad_import/src/sch_pcad.blood`, `pkg/kicad_cli/src/sch_import.blood`","`pkg/kicad_import/src/sch_pcad.blood`, `sch_easyeda.blood`, `sch_eagle*.blood`, `pkg/kicad_cli/src/sch_import.blood`").replace("| `test/parity/sch_import_diff.py` | Partial. W1","| `test/parity/sch_import_diff.py`, `sch_eagle_cases.py` | Partial. W1")
open(p,'w').write(t)
