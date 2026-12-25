#!/usr/bin/env python3
"""pcb import of KiCad's boards from before version 4 against KiCad: test/parity/legacy_import.py BLOOD_CLI KICAD_CLI

KiCad's own test boards, small ones for what few of those have, and copies in which words, numbers or lines are changed at random.
Compared are also the ids that KiCad makes of the times in these files.
KICAD_REF is KiCad's source, N the number of changed files (60), SEED where to begin, ONLY a pattern of names, P how many run at once.
"""
import glob, os, random, re, resource, shutil, subprocess, sys
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
REF = os.environ.get('KICAD_REF', HERE + '/../../.ref/Backplane_KiCad')
T = f"{os.environ.get('BP_TMP', '/tmp')}/legacy-{os.getpid()}/"
N, SEED, ONLY = int(os.environ.get('N', '60')), int(os.environ.get('SEED', '1')), os.environ.get('ONLY', '')
os.makedirs(T)
found = sorted(glob.glob(REF + '/qa/data/pcbnew/plugins/legacy_demos/**/*.brd', recursive=True)) + [REF + '/qa/data/cli/artwork_generation_regressions/ZoneFill-Legacy.brd']
boards = {os.path.basename(f)[:-4].replace(' ', '_'): open(f, 'rb').read() for f in found if os.path.exists(f)}
if not boards: sys.exit('no boards under ' + REF)

files = []
def put(name, d):
    if re.search(ONLY, name): open(T + name + '.brd', 'wb').write(d if isinstance(d, bytes) else d.encode()); files.append(T + name + '.brd')

HEAD = 'PCBNEW-BOARD Version 1 date 1/1/2010 10:00:00\n\n# x\n\n'
def general(more='LayerCount 2\n', nets=3): return f'$GENERAL\n{more}Links 0\nNoConn 0\nDi 0 0 100 100\nNdraw 1\nNnets {nets}\n$EndGENERAL\n\n'
def setup(rows=''): return f'$SETUP\nInternalUnit 0.000100 INCH\n{rows}$EndSETUP\n\n'
NETS = ''.join(f'$EQUIPOT\nNa {i} "{n}"\nSt ~\n$EndEQUIPOT\n' for i, n in enumerate(['', 'GND', '/~RST~x', 'N-1']))
def c(name, *rows, head=HEAD, gen=None, sets='', end='$EndBOARD\n', nets=NETS): put(name, head + (general() if gen is None else gen) + setup(sets) + nets + ''.join(r + '\n' for r in rows) + end)
def part(*rows, at='Po 10000 20000 900 15 4A0B1C2D 4A0B1C2E ~~', name='R3'): return f'$MODULE {name}\n{at}\nLi {name}\nSc 4A0B1C2E\nOp 0 0 0\n' + ''.join(r + '\n' for r in rows) + f'$EndMODULE {name}'
def pad(*rows, shape='"1" C 550 550 0 0 900'): return '$PAD\nSh ' + shape + '\n' + ''.join(r + '\n' for r in rows) + '$EndPAD'
T0, T1 = 'T0 0 -500 550 500 900 80 N V 21 N"R1"', 'T1 0 500 550 500 900 80 N V 21 N"10K"'
def zone(*rows, corners='ZCorner 1000 1000 0\nZCorner 5000 1000 0\nZCorner 5000 5000 1', layer=0): return f'$CZONE_OUTLINE\nZInfo 4B000001 1 "GND"\nZLayer {layer}\nZAux 4 E\nZClearance 200 I\nZMinThickness 100\nZOptions 0 32 F 200 200\n' + ''.join(r + '\n' for r in rows) + corners + '\n$endCZONE_OUTLINE'
def track(*rows): return '$TRACK\n' + '\n'.join(rows) + '\n$EndTRACK'
def draw(po, de='24 0 900 0 0'): return f'$DRAWSEGMENT\nPo {po}\nDe {de}\n$EndDRAWSEGMENT'
def text(*rows): return '$TEXTPCB\n' + '\n'.join(rows) + '\n$EndTEXTPCB'

if SEED == 1:
    for k, d in boards.items(): put(k, d)
    # Heads, sections and their ends
    for i, h in enumerate(['PCBNEW-BOARD\n', 'PCBNEW-BOARD Version 2\n', 'PCBNEW-BOARD Version 7 x\n', 'PCBNEW-BOARD Version 3\n', 'pcbnew-board Version 9\n', 'PCBNEW-BOARD  Version   1\n', 'PCBNEW-BOARDS\n', 'PCBNEW-BOARD Version -4\n']): c(f'head{i}', part(T0, T1, pad(shape='"\xfc" R 500 300 0 0 0')), head=h)
    c('noend', end=''); put('nothing', ''); put('headonly', HEAD); c('crlf'); c('early', part(T0, T1), end='$EndBOARD\n$MODULE\n')
    put('crlf2', (HEAD + general() + NETS + part(T0, T1, pad('Dr 320 0 0', 'At STD N 00E0FFFF', 'Ne 1 "GND"', 'Po 100 0')) + '\n$EndBOARD\n').replace('\n', '\r\n'))
    for i, cut in enumerate(['$EndGENERAL', '$EndSETUP', '$EndEQUIPOT', '$EndMODULE', '$EndPAD', '$EndDRAWSEGMENT', '$EndTRACK', '$endCZONE', '$EndTEXTPCB', '$EndSHAPE3D', '$endPOLYS']):
        whole = HEAD + general() + setup() + NETS + part(T0, T1, '$SHAPE3D\nNa "a.wrl"\n$EndSHAPE3D', pad()) + '\n' + draw('0 0 0 1000 1000 100') + '\n' + text('Te "x"', 'Po 0 0 600 800 120 0', 'De 21 1 0 Normal') + '\n' + track('Po 0 0 0 1000 0 80 -1', 'De 15 0 1 0 0') + '\n' + zone('$POLYSCORNERS\n1000 1000 0 0\n5000 1000 0 0\n5000 5000 1 0\n$endPOLYSCORNERS') + '\n'
        put(f'cut{i}', whole[:whole.index(cut)])
    # Layers
    marks = [text(f'Te "L{n}"', f'Po {n * 1000} 0 600 800 120 0', f'De {n} {n % 2} 0 Normal') for n in list(range(0, 31)) + [-1, 77]]
    lines = [draw(f'0 0 {n * 100} 1000 {n * 100} 100', f'{n} 0 0 0 0') for n in (0, 15, 16, 20, 24, 27, 28, 29, 31, -1)]
    runs = [track(*[x for n in list(range(0, 18)) + [-1] for x in (f'Po 0 {n * 100} 0 {n * 100} 1000 80 -1', f'De {n} 0 1 {n:X} 0')])]
    for n in (1, 2, 3, 4, 6, 16, 17, 0): c(f'copper{n}', *marks, *lines, *runs, part(T0, T1, pad('At STD N 00E0FFFF'), pad('At SMD N 00888000')), zone(layer=1), zone(layer=21), zone(layer=15), gen=general(f'LayerCount {n}\n'))
    for m in ('1FFF8001', '30008001', '0FFF8003', 'FFFF', '1', 'zz', '0x1FFF8001'): c(f'ly_{m}', *marks, *runs, gen=general(f'Ly {m}\n')); c(f'enabled_{m}', *marks, *runs, *lines, part(T0, T1, pad()), gen=general(f'LayerCount 4\nLy 1\nEnabledLayers {m}\n'))
    c('enabledlost', gen=general('EnabledLayers 1FFF8001\n')); c('nolayers', *marks, *runs, gen=general(''))
    c('names', *marks, gen=general('LayerCount 4\nEnabledLayers 10008003\n'), sets='Layer[0] Copper signal\nLayer[1] Mid power\nLayer[2] In mixed\nLayer[15] Top jumper\nLayer[21] Silk\nLayer[28] Rand signal\nLayer[20] Off power\nLayer[24] Zeich\nLayer[0]\nLayer[2] a"b power\nLayer[15] F.Cu odd\n')
    c('names2', sets='Layer[0] F\xfcr signal\nLayer[15] Bauteil front\nLayer[21] Druck back\n')
    # Settings
    c('sets', sets='AuxiliaryAxisOrg 10000 -2000\nGridOrigin 100 200\nPad2MaskClearance 40\nSolderMaskMinWidth 20\nPad2PasteClearance -10\nPad2PasteClearanceRatio -0.1\nZoneClearence 77\nTrackWidth 80\nTrackWidthList 170\nViaSizeList 600 250\nViaSizeList 700\nTextPcbSize 600 800\nPadSize 600 600\nPadDrill 320\nVisibleElements 7FFFFFFF\n', gen=general('LayerCount 2\nBoardThickness 310\nVisibleLayers 1\n'))
    for i, s in enumerate(['TrackWidth', 'TrackWidth x', 'TextPcbSize 1', 'PadDrill -', 'GridOrigin 1,2', 'AuxiliaryAxisOrg 0 0', 'Pad2PasteClearanceRatio -5', 'TrackWidth 1e4', 'TrackWidth .5', 'TrackWidth nan', 'ViaSizeList 1 x']): c(f'set{i}', sets=s + '\n')
    c('mm', part(T0.replace('550 500', '1.2 1').replace('-500', '-1.5').replace(' 80 ', ' 0.2 '), pad('Dr 0.8 0.1 0', 'Po 1.27 0'), at='Po 10.16 20.32 900 15 4A0B1C2D 4A0B1C2E ~~'), track('Po 0 1.0005 0 10 0.33333333 0.2 -1', 'De 0 0 1 0 0'), gen=general('Units mm\nLayerCount 2\nBoardThickness 0.8\n')); c('inches', gen=general('Units inch\nLayerCount 2\n'))
    PLOT = '(pcbplotparams (layerselection 3178497) (usegerberextensions true) (excludeedgelayer true) (linewidth 0.15) (plotframeref false) (viasonmask false) (mode 1) (useauxorigin false) (hpglpennumber 1) (hpglpenspeed 20) (hpglpendiameter 15) (hpglpenoverlay 2) (psnegative false) (psa4output false) (plotreference true) (plotvalue true) (plotothertext true) (plotinvisibletext false) (padsonsilk false) (subtractmaskfromsilk false) (outputformat 1) (mirror false) (drillshape 1) (scaleselection 1) (outputdirectory ""))'
    for i, (a, b) in enumerate([('', ''), ('viasonmask false', 'viasonmask true'), ('excludeedgelayer true', 'excludeedgelayer false'), ('usegerberextensions true', 'usegerberextensions yes'), ('outputdirectory ""', 'outputdirectory "a b/c"'), ('outputdirectory ""', 'outputdirectory plots/'), ('scaleselection 1', 'scaleselection 9'), ('drillshape 1', 'drillshape 0'), ('outputformat 1', 'outputformat 2'), ('mirror false', 'mirror maybe'), ('mode 1', 'mode 2'), ('layerselection 3178497', 'layerselection'), ('(linewidth 0.15)', '(odd (a b) c)'), ('(outputdirectory ""))', '')]): c(f'plot{i}', sets='PcbPlotParams ' + PLOT.replace(a, b, 1) + '\n')
    # Sheets
    def sheet(rows, name): c(name, '$SHEETDESCR\n' + rows + '$EndSHEETDESCR')
    for i, s in enumerate(['A4 11700 8267', 'A3 1 1', 'a3 1 1 portrait', 'User 5000 4000', 'User 4000 5000', 'User 4000 5000 portrait', 'User 5000 4000 portrait', 'User', 'User 5 x', 'user 900', 'B 17000 11000', 'usledger', 'GERBER 0 0', 'A7 0 0', '', 'E 1 1 Portrait', 'User 5000 5000 portrait']): sheet(f'Sheet {s}\n', f'sheet{i}')
    sheet('Title "A \\"b\\" \\\\ c"\nDate "1 jan 2010"\nRev "2"\nComp "Fr\xe9"\nComment1 "eins"\nComment4 "vier"\nComment9 "neun"\n', 'title'); sheet('Title ""\nComment2 "zwei"\nTitle "zuletzt" "x"\n', 'title2'); sheet('Title "' + 'x' * 400 + '"\n', 'title3')
    # Nets
    c('nets', track('Po 0 0 0 1000 0 80 -1', 'De 0 0 2 0 0', 'Po 0 0 0 0 1000 80 -1', 'De 0 0 9 0 0', 'Po 0 0 0 0 900 80 -1', 'De 0 0 50 0 0', 'Po 0 0 0 0 800 80 -1', 'De 0 0 -1 0 0'), nets='$EQUIPOT\nNa 0 ""\n$EndEQUIPOT\n$EQUIPOT\nNa 7 "B"\n$EndEQUIPOT\n$EQUIPOT\nNa 2 "A~x"\n$EndEQUIPOT\n$EQUIPOT\nNa 9 "B"\n$EndEQUIPOT\n$EQUIPOT\nNa 4 ""\n$EndEQUIPOT\n$EQUIPOT\nNa 3 "~~"\n$EndEQUIPOT\n$EQUIPOT\n$EndEQUIPOT\n$EQUIPOT\nNa 5 "a~~{b"\n$EndEQUIPOT\n')
    c('nettwice', nets='$EQUIPOT\nNa 1 "A"\nNa 2 "B"\n$EndEQUIPOT\n'); c('nonets', track('Po 0 0 0 1000 0 80 -1', 'De 0 0 1 0 0'), nets='', gen='$GENERAL\nLayerCount 2\n$EndGENERAL\n')
    # Parts
    c('turns', *[part(T0, T1, 'T2 100 200 400 300 450 60 M V 20 I "%R of %V"', 'T3 100 300 400 300 0 60 N I 20 N "hid"', 'T4 1 3 400 300 0 60 N I 24 I "too" L T', 'DS -500 0 500 100 60 21', 'DC 0 0 300 0 60 21', 'DA 0 0 300 0 900 60 21', 'DA 0 0 300 0 -450 60 21', 'DA 0 0 300 0 3600 60 20', 'DP 0 0 0 0 4 60 0\nDl 0 0\nDl 500 0\nDl 500 0\nDl 0 500', 'DP 0 0 0 0 2 60 0\nDl 0 0\nDl 500 0', pad('Dr 320 0 0', 'At STD N 00E0FFFF', 'Ne 1 "GND"', 'Po 100 50'), at=f'Po {5000 * i} 3001 {a} {side} 4A0B1C2D {i:X} {f}') for i, (a, side, f) in enumerate([(0, 15, '~~'), (900, 0, 'F~'), (1800, 15, 'FP'), (2700, 0, ' FP'), (450, 15, ' F~'), (-900, 15, ' ~P'), (3600, 0, ''), (1234, 15, '~~ x'), (-1800, 15, '')])])
    c('fields', part(T0, T1.replace(' V ', ' I '), 'T0 5 5 100 100 0 0 N V 25 N "again"', 'T2 0 0 100 100 0 -5 N V 0 N "~BAR~ x~"', 'T5 0 0 100 100 0 12 N V 15 N "in" R B', 'T-1 0 0 100 100 0 12 N V 7 N "neg" C C', 'T9 0 0 0 0 0 12 N V 40 N ""', 'T9 0 0 99999999 1 0 12 N V -4 N "q\\"q\\x"')); c('notexts', part()); c('noref', part(T1, at='Po 100 100 450 0 1 2')); c('oldtext', part('T0 0 500 600 400 900 80 M V 20 N"74LS245"', 'T1 0 500 600 400 900 80', 'T2 0 0 600 400 0 80 N'))
    c('words', part(T0, T1, 'Cd  Doppel  Reihe \xfc ', 'Kw A B\t', 'AR /4B001122/4C', '.SolderMask 12', '.SolderPaste -5', '.SolderPasteRatio -0.2', '.LocalClearance 90', '.ZoneConnection 2', '.ThermalWidth 100', '.ThermalGap 100', 'At SMD'), part(T0, 'At VIRTUAL', '.SolderPasteRatio -9', 'AR'), part(T0, 'At OTHER', '.SolderPasteRatio 3', '.ZoneConnection -1', 'AR /'), part(T0, '.ZoneConnection 0', 'AR 68183921-93a5-49ac-91b0-49d05a0e1647'))
    for i, n in enumerate(['a/b:c', 'x y', '', 'q"*?<>|\\', '\xfc', '~', 'Lib:Name']): c(f'name{i}', part(T0, name=n))
    for i, a in enumerate(['Po 1 1 0 21 0 0 ~~', 'Po 1 1', 'Po 1 1 0 15 0 G123', 'Po 1 1 0 15 0 123456789 FP', 'Po 1 1 0 15', 'Po 1 1 5 2 0 0', 'Li x']): c(f'place{i}', part(T0, at=a))
    c('models', part(T0, '$SHAPE3D\nNa "discret/r.wrl"\nSc 1.000000 0.300000 1.5\nOf 0.1 0 -0.00001\nRo 0 0 270.5\n$EndSHAPE3D', '$SHAPE3D\nNa ""\n$EndSHAPE3D', '$SHAPE3D\nNa "a\\\\b.wrl"\nSc 1 1 1 9\n$EndSHAPE3D', '$SHAPE3D\n$EndSHAPE3D'))
    for i, m in enumerate(['Sc 1 1', 'Of a b c', 'Ro', 'Sc 1,0 2 3', 'Ro 1e1 2 3']): c(f'model{i}', part(T0, f'$SHAPE3D\nNa "x"\n{m}\n$EndSHAPE3D'))
    KINDS = ['STD N 00E0FFFF', 'SMD N 00888000', 'SMD N 00440001', 'SMD N 00008001', 'CONN N 00808000', 'HOLE N 00C0FFFF', 'HOLE N 00E0FFFF', 'STD N 00008000', 'STD N 0', 'MECA N 0FFFFFFF', 'SMD N 0000FFFF', 'SMD N 00000006', 'smd N 00888000']
    for s, shape in enumerate(['C 550 550 0 0 0', 'R 550 350 0 0 900', 'O 350 550 0 0 1800', 'T 550 350 100 0 450', 'R 550 550 50 0 -900', 'C 550 300 0 0 2700']): c(f'pads{s}', *[part(T0, *[pad(f'Dr {d}', f'At {k}', 'Ne 2 "/~RST~x"', f'Po {200 * i} {j * 100}', shape=f'"{i}" {shape}') for i, k in enumerate(KINDS)], at=f'Po 0 {5000 * j} {900 * j} {15 * (j % 2)} 0 0') for j, d in enumerate(['0 0 0', '320 0 0', '320 50 -20', '320 0 0 O 320 500', '0 0 0 O 0 0'])], gen=general(f'LayerCount {2 + s % 2 * 2}\n'))
    c('padbits', part(T0, pad('.SolderMask 10', '.SolderPaste -4', '.SolderPasteRatio -0.3', '.LocalClearance 0', '.ZoneConnection 1', '.ThermalWidth 111', '.ThermalGap 222', 'Le 900'), pad('At SMD N 00888000', 'Dr 320 0 0', 'Po 7 7'), pad('Ne 1 "GND"', 'At HOLE N 00E0FFFF', 'Ne 1 "GND"'), pad('At HOLE N 00E0FFFF', 'At STD N 00808000'), pad('.ZoneConnection 0', '.SolderPasteRatio 0.7'), pad('.ZoneConnection 5'), '$PAD\n$EndPAD', '$PAD\nPo 9 9\n$EndPAD', pad(shape='"a\\"b" R 10 10 0 0 0'), pad(shape='"" R 10 10 0 0 0'), pad(shape='"12345678901234567890123456789012345678901234567890123456789" R 10 10 0 0 0')))
    for i, s in enumerate(['"1" C 0 0 0 0 0', '"1" X 5 5 0 0 0', '"1" C 5', '"1"', '"1" R -5 5 0 0 0', '"1"  C 5 5 0 0 0', '1 C 5 5 0 0 0']): c(f'pad{i}', part(T0, pad(shape=s)))
    for i, s in enumerate(['DS 1 2 3', 'DX 1 2 3 4 5 6', 'DS 1 2 3 4 5 40', 'DS 1 2 3 4 5 -1', 'DS 1 2 3 4 -5 16', 'DS 1 2 1 2 5 3', 'DC 5 5 5 5 1 21', 'DA 0 0 0 0 900 5 21', 'DA 0 0 100 0 0 5 21', 'DA 0 0 100 0 7000 5 21', 'DP 0 0 0 0 3 5 21\nDl 1 1', 'DP 0 0 0 0 1 5 21\nDX', 'ds 1 2 3 4 5 21']): c(f'shape{i}', part(T0, s))
    # Tracks
    vias = [x for i, (r, l) in enumerate([(3, 'F0'), (3, '0'), (2, 'F0'), (2, '1F'), (2, '12'), (1, 'F1'), (1, '10'), (0, 'F0'), (2, '11'), (2, 'E0'), (1, 'FF')]) for d in ('-1', '250', '', '0') for x in (f'Po {r} {1000 * i} 0 {1000 * i} 0 600 {d}', f'De {int(l, 16)} 1 {i % 4} {i:X} 0')]
    for n in (2, 4, 6, 8): c(f'vias{n}', track(*vias), gen=general(f'LayerCount {n}\n'), sets='ViaDrill 270\nMicroViaDrill 90\n')
    NC = '$NCLASS\nName "{}"\nDesc "d"\nClearance 100\nTrackWidth 80\nViaDia 600\nViaDrill {}\nuViaDia 200\nuViaDrill {}\n{}$EndNCLASS'
    c('classes', NC.format('Default', 111, 55, 'AddNet "N-1"\n'), NC.format('W', 222, 66, 'AddNet "GND"\nAddNet "/~RST~x"\n'), track(*vias), gen=general('LayerCount 8\n')); c('classtwice', NC.format('A', 1, 1, ''), NC.format('A', 1, 1, '')); c('classes2', track(*vias), NC.format('W', 222, 66, 'AddNet "GND"\n'), NC.format('V', 333, 77, 'AddNet "GND"\n')); c('wild', NC.format('W', 222, 66, 'AddNet "/*"\n'), track(*vias))
    c('tracks', track('Po 0 0 0 1000 0 80 -1', 'De 15 0 1 0 800000', 'Po 0 0 0 0 0 80 -1', 'De 0 0 1 12AB 0', 'Po 0 0 0 9 9 0 -1', 'De 0 0 0 G 0', 'Po 0 0 0 9 9 -7', 'De 0 5 0 1234567890 0'), '$ZONE\nPo 0 0 0 5 5 80 -1\nDe 0 0 1 0 0\n$EndZONE'); c('trackbad', track('Po 0 0 x 1000 0 80 -1', 'De 15 0 1 0 0')); c('trackhalf', '$TRACK\nPo 0 0 0 1000 0 80 -1', end='')
    # Drawings
    c('draws', *[draw(f'{s} 1000 1000 3000 {y} 150', f'24 0 {a} 1F 0') for s in (0, 1, 2, 3) for y in (1000, 2500) for a in (0, 900, -900, 3600, 1234, -3600, 7300)], draw('0 0 0 0 0 100'), draw('3 0 0 0 0 100'), draw('0 0 0 5 5 -100'), draw('0 0 0 5 5 100', '24 0 900 0 0 1 2 3 4')); c('curve', draw('5 0 0 5 5 100')); c('poly', draw('4 0 0 5 5 100')); c('drawless', '$DRAWSEGMENT\n$EndDRAWSEGMENT')
    c('texts', *[text('Te "Ein ~TEXT~ \\"q\\""', *(['Nl "zwei ~x~"', 'nl "drei"'] if i % 2 else []), f'Po {i * 1000} 0 {600 + i} 800 {i * 20} {a}', f'De {l} {m} {i:X} {tail}') for i, (l, m, a, tail) in enumerate([(24, 1, 0, 'Normal C'), (0, 0, 900, 'Italic L'), (15, 1, 1800, 'Normal R T'), (21, 1, -900, 'Italic L B'), (20, 0, 455, 'Italicx X Y'), (5, 1, 0, 'Normal'), (28, 7, 3600, 'Normal C B')])]); c('textless', text()); c('textstyle', text('Te "x"', 'Po 0 0 1 1 1 0', 'De 21 1 0')); c('textempty', text('Te ""', 'Po 0 0 600 600 100 0', 'De 21 1 0 Normal')); c('textnone', text('Po 0 0 600 600 100 0', 'De 21 1 0 Normal')); c('textlong', text('Te "' + 'ab ' * 500 + '"', 'Po 0 0 600 600 100 0', 'De 21 1 0 Normal'))
    c('targets', '$MIREPCB\nPo 0 28 76000 43500 5000 120 0\n$EndMIREPCB', '$PCB_TARGET\nPo 1 0 35000 24500 3000 0 4B\nPo 5 99 1 1 -3 7 G\n$EndPCB_TARGET')
    def dim(sb, sd, sg, te='Te "45,5"\n', po='Po 40000 41500 600 800 170 0 1', ge='Ge 1 24 0'): return f'$COTATION\n{ge}\nVa 320000\n{te}{po}\nSb 0 {sb} 170\nSd 0 {sd} 0 0\nSg 0 {sg} 0 0\nS1 0 1 2 3 4\nS2 0 1 2 3 4\nS3 0 1 2 3 4\nS4 0 1 2 3 4\n$endCOTATION'
    c('dims', *[dim(f'{x0} {y0 - 1500} {x1} {y1 - 1500}', f'{x1} {y1}', f'{x0} {y0}', po=f'Po 0 0 600 {h} {p} {a} {m}', ge=f'Ge 1 {l} {l:X}') for x0, y0, x1, y1 in [(1000, 1000, 9000, 1000), (9000, 1000, 1000, 1000), (1000, 1000, 1000, 9000), (1000, 1000, 8000, 6000), (1000, 1000, 1000, 1000)] for h, p, a, m, l in [(800, 170, 0, 1, 24), (500, 0, 900, 0, 28), (800, 100, 0, '', 21), (800, 100, 0, 1, 15), (800, 100, 0, 1, 40)]], dim('0 0 10 10', '5 5', '9 9', te='Te ""\n')); c('dimfree', dim('0 0 9000 0', '9000 500', '0 500', te='')); c('dimshort', '$COTATION\nGe 1 24 0\n$endCOTATION'); c('dimbad', dim('0 0 x 0', '1 1', '2 2'))
    # Zones
    FILL = '$POLYSCORNERS\n1100 1100 0 0\n4900 1100 0 0\n4900 4900 1 0\n1200 1100 0 0\n1300 1100 0 0\n1300 1200 1 0\n$endPOLYSCORNERS'
    TWO = 'ZCorner 0 0 0\nZCorner 9000 0 0\nZCorner 9000 9000 0\nZCorner 0 9000 1\nZCorner 100 100 0\nZCorner 200 100 0\nZCorner 200 100 0\nZCorner 200 200 1'
    c('zones', zone(), zone(FILL, corners=TWO), zone('ZOptions 0 32 S 111 222', FILL), zone('ZOptions 1 32 S 111 222', '$FILLSEGMENTS\n1 2 3 4\n$endFILLSEGMENTS'), zone('ZOptions 1 16 F 1 2'), *[zone(f'ZClearance 55 {k}', f'ZAux 9 {h}', f'ZPriority {i}') for i, (k, h) in enumerate(['IN', 'TE', 'HF', 'XF'])], *[zone(f'ZSmoothing {k} {r}', f'ZKeepout {w}') for k, r, w in [(0, 5, 'tracks N vias N copperpour A'), (1, 100, 'tracks A vias N copperpour N'), (2, 0, 'pads N'), (2, 77, 'tracks N copperpour')]], zone(FILL, layer=21), zone(FILL, 'ZLayer 15'), zone(FILL, 'ZMinThickness 0'), zone(corners='ZCorner 0 0 0\nZCorner 5 5 1'), zone(corners='ZCorner 0 0 0\nZCorner 5 5 1\nZCorner 0 0 0\nZCorner 5 5 1'), zone('ZInfo 4B000002 0 ""', FILL), zone(corners='ZCorner 0 0 0\nZCorner 500 0 0\nZCorner 500 500 0'), sets='ZoneClearence 33\n')
    for i, r in enumerate(['ZAux 4 X', 'ZAux 4', 'ZSmoothing 5 0', 'ZSmoothing 3 0', 'ZClearance 5 Q', 'ZClearance 5', 'ZPriority -3', 'ZInfo 0 1 "' + 'x' * 1100 + '"', 'ZCorner 5', '$POLYSCORNERS\nx\n$endPOLYSCORNERS', 'ZLayer 40', 'ZLayer -3', 'ZOptions 0 32 S']): c(f'zone{i}', zone(r))
    c('told', zone('ZOptions 1 16 F 1 2'), part(T0, pad(shape='"1" C 0 0 0 0 0'))); c('toldbad', zone('ZOptions 1 16 F 1 2'), draw('0 x'))

# KiCad fills the computer's memory over some damaged files.
resource.setrlimit(resource.RLIMIT_AS, (6 << 30, 6 << 30))

r = random.Random(SEED)
names = sorted(k for k in boards if len(boards[k]) < 400000)
def spoilt(d):
    rows = d.split(b'\n')
    # The first lines and those of rare kinds as often as the many others.
    kinds = {}
    for i, x in enumerate(rows): kinds.setdefault(x[:4].split(b' ')[0], []).append(i)
    for _ in range(r.choice([1, 1, 2, 4, 12])):
        i = r.choice(kinds[r.choice(sorted(kinds))]); how = r.random(); w = rows[i].split(b' ')
        k = r.randrange(len(w))
        if how < .5: w[k] = r.choice([b'0', b'1', b'-1', b'2', b'15', b'16', b'28', b'29', b'900', b'-450', b'123.4', b'99999', b'x', b'"a ~b~"', b'N', b'I', b'~~', b'4B00AA11']); rows[i] = b' '.join(w)
        elif how < .65: del w[k]; rows[i] = b' '.join(w)
        elif how < .75: w.insert(k, r.choice([b'', b'0', b'F', b'"'])); rows[i] = b' '.join(w)
        elif how < .85: rows[i] = rows[r.randrange(len(rows))]
        elif how < .9: rows[i] = b''
        elif rows[i]: j = r.randrange(len(rows[i])); rows[i] = rows[i][:j] + bytes([r.choice([9, 32, 34, 45, 46, 48, 57, 65, 92, 126, 233])]) + rows[i][j + 1:]
    d = b'\n'.join(rows)
    return d[:r.randrange(len(d))] if r.random() < .06 else d
for i in range(N): put(f'{names[i % len(names)]}-{SEED}-{i}', spoilt(boards[names[i % len(names)]]))
if not files: sys.exit('nothing to compare')
bad = subprocess.run([sys.executable, HERE + '/pads_import.py', *sys.argv[1:3], *files], env=dict(os.environ, ONLY='')).returncode

# The ids that come of times in the file, which the comparison above leaves out.
OLD = re.compile(r'\(uuid "(00000000-0000-0000-0000-[0-9a-f]{12})"\)')
def ids(f, which):
    out = f + '.' + str(which)
    subprocess.run([sys.argv[1 + which], 'pcb', 'import', '-o', out, f], capture_output=True)
    return OLD.findall(open(out).read()) if os.path.exists(out) else None
def same_ids(f):
    a = ids(f, 0)
    return a is None or a == ids(f, 1)
with ThreadPoolExecutor(int(os.environ.get('P', '6'))) as p:
    off = [f for f, ok in zip(files, p.map(same_ids, files)) if not ok]
for f in off: print('ids differ:', os.path.basename(f))
print(f'ids: {len(files) - len(off)} of {len(files)} the same')
if not bad and not off: shutil.rmtree(T)
sys.exit(1 if bad or off else 0)
