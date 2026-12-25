#!/usr/bin/env python3
"""Imports Eagle boards with ours and with KiCad, and compares what they write and say.

eagle_import.py CLI KICAD_CLI [BOARD.brd ...]

Without boards it makes small ones for the things few real boards have: all kinds of dimensions, pours, texts,
turned and flipped parts, net classes, vias and wrong values. Compared are the board, its library, the report,
the rules and the messages. KiCad prints a freed text for the name in the place of a mistake; that name is left out.
"""
import os, re, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
CLI, KICAD, GIVEN = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2]), [os.path.abspath(p) for p in sys.argv[3:]]
ROOT = tempfile.mkdtemp(prefix='eagle-import-', dir=os.environ.get('BP_TMP'))
D = ROOT + '/in/'
os.makedirs(D)

L=[(1,'Top'),(2,'Route2'),(15,'Route15'),(16,'Bottom'),(17,'Pads'),(18,'Vias'),(19,'Unrouted'),(20,'Dimension'),(21,'tPlace'),(22,'bPlace'),(23,'tOrigins'),(25,'tNames'),(26,'bNames'),(27,'tValues'),(28,'bValues'),(29,'tStop'),(30,'bStop'),(31,'tCream'),(32,'bCream'),(39,'tKeepout'),(40,'bKeepout'),(41,'tRestrict'),(42,'bRestrict'),(43,'vRestrict'),(44,'Drills'),(45,'Holes'),(46,'Milling'),(47,'Measures'),(48,'Document'),(49,'Reference'),(51,'tDocu'),(52,'bDocu'),(100,'Muster')]
def layers(some=None): return '<layers>'+''.join(f'<layer number="{n}" name="{s}" color="4" fill="1" visible="yes" active="yes"/>' for n,s in L if not some or n in some)+'</layers>'
R='<designrules name="x"><param name="mdWireWire" value="8mil"/><param name="msWidth" value="10mil"/><param name="rvPadTop" value="0.25"/><param name="rlMinPadTop" value="10mil"/><param name="rlMaxPadTop" value="20mil"/><param name="rvViaOuter" value="0.25"/><param name="rlMinViaOuter" value="8mil"/><param name="rlMaxViaOuter" value="20mil"/><param name="mvStopFrame" value="1"/><param name="mvCreamFrame" value="0"/><param name="mlMinStopFrame" value="4mil"/><param name="mlMaxStopFrame" value="4mil"/><param name="mlMinCreamFrame" value="0mil"/><param name="mlMaxCreamFrame" value="0mil"/><param name="srRoundness" value="0"/><param name="srMinRoundness" value="0mil"/><param name="srMaxRoundness" value="0mil"/><param name="psTop" value="-1"/><param name="psFirst" value="-1"/></designrules>'
def f(name,plain='',sig='',pack='',el='',cls='<class number="0" name="default" width="0" drill="0"></class>',lay=None,rules=R,attrs=''):
    libs=f'<library name="lib"><packages>{pack}</packages></library>' if pack else ''
    open(D+name+'.brd','w').write(f'''<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE eagle SYSTEM "eagle.dtd">
<eagle version="9.6.2"><drawing><settings/><grid distance="0.1"/>{layers(lay)}<board><plain>{plain}</plain><libraries>{libs}</libraries>{attrs}<variantdefs/><classes>{cls}</classes>{rules}<elements>{el}</elements><signals>{sig}</signals></board></drawing></eagle>
''')
box='<wire x1="0" y1="0" x2="50" y2="0" width="0" layer="20"/><wire x1="50" y1="0" x2="50" y2="40" width="0" layer="20"/><wire x1="50" y1="40" x2="0" y2="40" width="0" layer="20"/><wire x1="0" y1="40" x2="0" y2="0" width="0" layer="20"/>'
V=lambda *p: ''.join(f'<vertex x="{a[0]}" y="{a[1]}"'+(f' curve="{a[2]}"' if len(a)>2 else '')+'/>' for a in p)
dims=''
for i,(d,ts) in enumerate([('parallel',None),('horizontal',1.778),('vertical',1.27),('radius',1.5),('diameter',2),('angle',1),('leader',1.27),(None,None)]):
    for l in (21,1,47,20,51):
        dims+=f'<dimension x1="{5+i}" y1="{5+i*2}" x2="{20-i}" y2="{17+i}" x3="{9+i}" y3="{25-i}" '+(f'textsize="{ts}" ' if ts else '')+f'layer="{l}"'+(f' dtype="{d}"' if d else '')+'/>'
dims+='<dimension x1="5" y1="5" x2="25" y2="5.02" x3="15" y3="9" textsize="1" layer="21"/><dimension x1="25" y1="5" x2="5" y2="5" x3="15" y3="9" textsize="1" layer="21"/><dimension x1="5" y1="25" x2="5" y2="5" x3="1" y3="9" textsize="1" layer="22"/><dimension x1="5" y1="5" x2="5" y2="25" x3="1" y3="9" textsize="1" layer="21"/><dimension x1="5" y1="5" x2="1" y2="1" x3="-4" y3="9" textsize="1" layer="21" dtype="radius"/><dimension x1="5" y1="5" x2="5" y2="5" x3="5" y3="5" textsize="1" layer="21"/>'
f('dims',box+dims)
pours=''.join(f'<signal name="{n}"><polygon width="{w}" layer="{l}" {a}>{V((x,2),(x+8,2),(x+8,12),(x,12))}</polygon></signal>' for n,w,l,a,x in [('A',.3,1,'pour="hatch" spacing="0.8"',1),('B',.2,1,'pour="hatch"',11),('C',.3,16,'isolate="0.5" rank="2"',1),('D',.3,16,'orphans="yes" thermals="no" rank="6"',11),('E',0,1,'pour="cutout"',21),('F',.25,1,'pour="cutout" isolate="0.4"',31),('G',.4,1,'isolate="0" rank="1"',41),('H',.254,100,'',1)])
f('pours',box+f'<polygon width="0.3" layer="1">{V((1,20),(9,20,90),(9,30),(1,30,-45))}</polygon><polygon width="0" layer="16" pour="cutout">{V((11,20),(19,20),(15,30))}</polygon><polygon width="0.2" layer="21">{V((21,20),(29,20),(25,30))}</polygon><polygon width="0.1" layer="41">{V((31,20),(39,20),(35,30))}</polygon><polygon width="0.1" layer="43">{V((41,20,180),(49,20),(45,30))}</polygon><polygon width="0.2" layer="21">{V((1,32),(9,32))}</polygon><polygon width="0.2" layer="1">{V((1,33),(9,33),(9,33),(9,38),(1,38))}</polygon><polygon width="0.5" layer="1">{V((11,33),(19,38),(11,38),(19,33))}</polygon><polygon width="0.2" layer="42">{V((21,33),(29,33),(29,33),(29,38),(21,38))}</polygon>',pours)
shapes=''.join(f'<circle x="{4+i*5}" y="5" radius="{r}" width="{w}" layer="{l}"/>' for i,(r,w,l) in enumerate([(2,.2,21),(2,0,21),(2,.4,41),(2,0,42),(1.5,1,43),(2,.1,1),(2,.1,100),(1,0,20)]))
shapes+=''.join(f'<rectangle x1="{2+i*6}" y1="12" x2="{6+i*6}" y2="15" layer="{l}"{r}/>' for i,(l,r) in enumerate([(21,''),(1,' rot="R45"'),(41,' rot="R30"'),(43,''),(22,' rot="MR90"'),(100,''),(51,' rot="R22.5"')]))
shapes+=''.join(f'<wire x1="{2+i*6}" y1="20" x2="{6+i*6}" y2="{24-i}" width="{w}" layer="{l}"{r}/>' for i,(w,l,r) in enumerate([(.2,21,' curve="90"'),(0,21,''),(.1,51,' curve="-60.5"'),(0,20,' curve="180"'),(.3,1,' style="shortdash"'),(.2,46,' cap="flat"'),(.2,48,' curve="359"')]))
shapes+='<hole x="5" y="30" drill="3"/><hole x="15" y="30" drill="0"/><hole x="25" y="30" drill="0.5"/>'
f('shapes',box+shapes)
al=['bottom-left','bottom-center','bottom-right','center-left','center','center-right','top-left','top-center','top-right']
t=''.join(f'<text x="{2+(i%6)*8}" y="{2+(i//6)*5}" size="{1+i%3*.27}" layer="{[21,22,25,1,16,51][i%6]}" ratio="{[8,12,18,15][i%4]}" rot="{["R0","R45","R90","R135","R180","R225","R270","R315","MR0","MR45","MR90","MR180","MR270","SR180","SR135","SMR180","SMR0","R22.5"][i%18]}" align="{al[i%9]}">T{i}</text>' for i in range(54))
t+='<text x="1" y="50" size="1" layer="21">two\nlines &amp; &lt;x&gt;</text><text x="1" y="52" size="1" layer="21" font="vector">&gt;DRAWING_NAME</text><text x="1" y="54" size="1" layer="21">&gt;PROJECT</text><text x="1" y="56" size="1" layer="21"></text><text x="1" y="58" size="1.27" layer="100">gone</text><text x="1" y="60" size="1.27" layer="21">Ω µ 日本</text>'
f('texts',box+t,attrs='<attributes><attribute name="PROJECT" value="My board"/><attribute name="NONE" value=""/></attributes>')
cls='<class number="0" name="default" width="0.2" drill="0.3"><clearance class="0" value="0.2"/></class><class number="1" name="power" width="0.5" drill="0.4"><clearance class="0" value="0.3"/><clearance class="1" value="0.25"/></class><class number="2" name="hv" width="0" drill="0"><clearance class="1" value="1"/></class><class number="3" name="empty" width="0" drill="0"></class>'
sig='<signal name="VCC" class="1"><wire x1="2" y1="2" x2="12" y2="2" width="0.5" layer="1"/><wire x1="12" y1="2" x2="20" y2="8" width="0.5" layer="1" curve="60"/><wire x1="20" y1="8" x2="30" y2="8" width="0.3" layer="16" curve="-90"/><wire x1="20" y1="8" x2="30" y2="9" width="0" layer="19" extent="1-1"/><wire x1="3" y1="3" x2="3" y2="9" width="0.2" layer="2"/><wire x1="3" y1="3" x2="3" y2="9" width="0.2" layer="15"/>'
sig+=''.join(f'<via x="{4+i*3}" y="20" extent="{e}" drill="{d}"{r}/>' for i,(e,d,r) in enumerate([('1-16',.3,''),('1-16',.5,' diameter="1"'),('1-2',.2,' diameter="0.4"'),('2-15',.2,''),('15-16',.2,' shape="square"'),('1-16',.4,' stop="no"'),('1-16',.4,' alwaysstop="yes"'),('1-16',1.2,' shape="octagon"'),('1-16',0.3,' diameter="0.2"'),('1-15',0.3,'')]))
sig+='</signal><signal name="HV" class="2"><wire x1="2" y1="12" x2="12" y2="12" width="0.2" layer="1"/></signal><signal name="!RST!/X" class="3"><wire x1="2" y1="14" x2="12" y2="14" width="0.2" layer="1"/></signal><signal name="" class="0"><wire x1="2" y1="16" x2="12" y2="16" width="0.2" layer="1"/></signal><signal name="N$4" airwireshidden="yes"><wire x1="2" y1="17" x2="12" y2="17" width="0.2" layer="1"/><wire x1="2" y1="17" x2="2" y2="17" width="0.2" layer="1"/></signal>'
f('nets',box,sig,cls=cls)
P=''.join(f'<pad name="{n}" x="{x}" y="{y}" drill="{d}"{r}/>' for n,x,y,d,r in [('1',0,0,.8,''),('2',3,0,.8,' shape="square"'),('3',6,0,.8,' shape="octagon" diameter="1.6"'),('4',9,0,.8,' shape="long"'),('5',12,0,.8,' shape="long" rot="R90"'),('6',15,0,.8,' shape="offset"'),('7',18,0,.8,' shape="offset" rot="R30" diameter="1.5"'),('8',21,0,.8,' first="yes"'),('9',24,0,.8,' stop="no" thermals="no"'),('P@1',27,0,3.2,' diameter="5"'),('10',30,0,.8,' shape="round" rot="R45"')])
S=''.join(f'<smd name="{n}" x="{x}" y="{y}" dx="{a}" dy="{b}" layer="{l}"{r}/>' for n,x,y,a,b,l,r in [('S1',0,5,1,2,1,''),('S2',3,5,1,2,1,' roundness="50"'),('S3',6,5,1,1,1,' roundness="100"'),('S4',9,5,1,2,16,' rot="R45"'),('S5',12,5,1,2,1,' stop="no"'),('S6',15,5,1,2,1,' cream="no"'),('S7',18,5,1,2,1,' thermals="no" roundness="25" rot="R90"'),('S8',21,5,2,1,16,' rot="R315" roundness="0"')])
W='<wire x1="-2" y1="-2" x2="32" y2="-2" width="0.127" layer="21"/><wire x1="-2" y1="-2" x2="-2" y2="8" width="0" layer="21" curve="-70"/><wire x1="0" y1="8" x2="5" y2="8" width="0.2" layer="1"/><wire x1="0" y1="9" x2="5" y2="9" width="0.05" layer="39"/><circle x="5" y="10" radius="1" width="0.2" layer="21"/><circle x="9" y="10" radius="1" width="0" layer="51"/><circle x="13" y="10" radius="1" width="0.5" layer="41"/><rectangle x1="16" y1="9" x2="18" y2="11" layer="21" rot="R20"/><rectangle x1="20" y1="9" x2="22" y2="11" layer="43" rot="R20"/><hole x="26" y="10" drill="2"/><polygon width="0.2" layer="21">'+V((0,12),(4,12,90),(4,15),(4,15),(0,15))+'</polygon><polygon width="0.2" layer="41">'+V((6,12),(10,12),(10,12),(10,15))+'</polygon><polygon width="0" layer="1" pour="cutout">'+V((12,12),(16,12),(14,15))+'</polygon><polygon width="0.1" layer="100">'+V((12,12),(16,12),(14,15))+'</polygon><polygon width="0.1" layer="21">'+V((12,12),(16,12))+'</polygon>'
Q='<text x="0" y="-4" size="1.27" layer="25" ratio="10">&gt;NAME</text><text x="0" y="-6" size="1.27" layer="27" rot="R90" align="center">&gt;VALUE</text><text x="8" y="-4" size="1" layer="21" rot="R180">fixed</text><text x="8" y="-6" size="1" layer="51" rot="SR200">&gt;PARTNO</text><text x="12" y="-6" size="1" layer="22" rot="MR0">under</text><text x="16" y="-6" size="1" layer="25">&gt;NAME</text>'
pk=f'<package name="BIG/1"><description>&lt;b&gt;A part&lt;/b&gt;&lt;p&gt;more</description>{W}{P}{S}{Q}</package><package name="BARE"><smd name="1" x="0" y="0" dx="1" dy="1" layer="1"/></package><package name="HOLE"><hole x="1" y="1" drill="3"/></package>'
e=[]
for i,(n,p,rt,more) in enumerate([('U1','BIG/1','R0',''),('U2','BIG/1','R90',''),('U3','BIG/1','MR0',''),('U4','BIG/1','MR37.3',''),('U5','BIG/1','R211.7',''),('U6','BIG/1','SR180',''),('U7','BIG/1','SMR135',''),('R1','BARE','R45',''),('7','BARE','MR45',''),('ABC','BARE','R0',''),('#X1','HOLE','R30',''),
  ('S1','BIG/1','R90','<attribute name="NAME" x="5" y="6" size="1.5" layer="25" ratio="12" rot="R90"/><attribute name="VALUE" x="7" y="6" size="1.5" layer="27" align="center"/>'),('S2','BIG/1','MR90','<attribute name="NAME" x="5" y="6" size="1.5" layer="26" rot="MR270"/><attribute name="VALUE" x="7" y="6" size="1.5" layer="28" rot="SMR0" display="off"/>'),
  ('S3','BIG/1','R0','<attribute name="NAME" x="5" y="6" size="1.5" layer="25" display="both"/><attribute name="VALUE" x="7" y="6" size="1.5" layer="27" display="name"/><attribute name="PARTNO" value="X-1" x="7" y="9" size="1.5" layer="27"/>'),('S4','BIG/1','R0','<attribute name="NAME" x="5" y="6" size="1.5" layer="25" display="name"/><attribute name="VALUE" x="7" y="6" size="1.5" layer="27" display="both"/>'),('S5','BIG/1','R180','')]):
    sm=' smashed="yes"' if n[0]=='S' else ''
    e.append(f'<element name="{n}" library="lib" package="{p}" value="v{i}" x="{(i%4)*45}" y="{(i//4)*30}"{sm} rot="{rt}">{more}</element>')
f('parts',box,'<signal name="GND"><contactref element="U1" pad="1"/><contactref element="U1" pad="S1"/><contactref element="U4" pad="P@1"/><contactref element="R1" pad="1"/></signal>',pk,''.join(e),attrs='<attributes><attribute name="PARTNO" value="board"/></attributes>')
f('few',box+shapes,sig,lay=[1,16,20,21])
f('norules',box,sig,pk,e[0]+e[3],rules='')
f('nolib',box,'',pk,'<element name="U1" library="lib" package="NOPE" value="" x="0" y="0"/>')
f('twice',box,'',pk+'<package name="BARE"></package>',e[7])
f('badnum','<wire x1="abc" y1="0" x2="5" y2="0" width="0.1" layer="21"/>')
f('miss','<wire y1="0" x2="5" y2="0" width="0.1" layer="21"/>')
f('empty')
s=open(D+'empty.brd').read(); open(D+'cut.brd','w').write(s[:600]); open(D+'nodrawing.brd','w').write('<?xml version="1.0"?>\n<eagle version="6"></eagle>\n'); open(D+'noboard.brd','w').write('<?xml version="1.0"?>\n<eagle version="6"><drawing><layers/></drawing></eagle>\n')
def bad(name,old,new,src='parts',n=1):
    s=open(D+src+'.brd').read(); assert old in s,(name,old); open(D+'bad_'+name+'.brd','w').write(s.replace(old,'\n'+new,n))
bad('smdlayer','<smd name="S1" x="0" y="5" dx="1" dy="2" layer="1"/>','<smd name="S1" x="0" y="5" dx="1" dy="2"/>')
bad('smddx','<smd name="S1" x="0" y="5" dx="1"','<smd name="S1" x="0" y="5" dx="q"')
bad('elx','<element name="U3" library="lib" package="BIG/1" value="v2" x="90"','<element name="U3" library="lib" package="BIG/1" value="v2" x="e"')
bad('elval','<element name="U3" library="lib" package="BIG/1" value="v2"','<element name="U3" library="lib" package="BIG/1"')
bad('elsm',' smashed="yes"',' smashed="maybe"')
bad('attrx','<attribute name="VALUE" x="7" y="6" size="1.5" layer="27" align="center"/>','<attribute name="VALUE" x="7" y="?" size="1.5" layer="27" align="center"/>')
bad('attrl','<attribute name="VALUE" x="7" y="6" size="1.5" layer="27" align="center"/>','<attribute name="VALUE" x="7" y="6" size="z" align="center"/>')
bad('sigw','<wire x1="2" y1="12" x2="12" y2="12" width="0.2" layer="1"/>','<wire x1="2" y1="12" x2="12" y2="12" width="0.2" layer=""/>','nets')
bad('sigc','<wire x1="2" y1="12" x2="12" y2="12" width="0.2" layer="1"/>','<wire x1="2" y1="12" x2="12" y2="12" width="0.2" layer="1" curve="bent"/>','nets')
bad('viad','<via x="4" y="20" extent="1-16" drill="0.3"/>','<via x="4" y="20" extent="1-16"/>','nets')
bad('viae','<via x="4" y="20" extent="1-16" drill="0.3"/>','<via x="4" y="20" drill="0.3"/>','nets')
bad('viax','<via x="4" y="20" extent="1-16" drill="0.3"/>','<via x="4" y="20" extent="all" drill="0.3"/>','nets')
bad('class','<class number="1" name="power"','<class number="1"','nets')
bad('clear','<clearance class="1" value="0.25"/>','<clearance class="1"/>','nets')
bad('rules','name="msWidth" value="10mil"','name="msWidth" value="wide"','nets')
bad('ruler','name="rvPadTop" value="0.25"','name="rvPadTop" value="wide"','nets')
bad('layer','<layer number="21"','<layer ','nets')
bad('dim','<dimension x1="5" y1="5" x2="20"','<dimension x1="5" y1="5"','dims')
bad('text','<text x="1" y="50" size="1"','<text x="1" y="50"','texts')
bad('poly','<polygon width="0.3" layer="1">','<polygon layer="1">','pours')
bad('vert','<vertex x="1" y="20"/>','<vertex x="1"/>','pours')
bad('hole','<hole x="5" y="30" drill="3"/>','<hole x="5" y="30"/>','shapes')
bad('smdzero','<smd name="S1" x="0" y="5" dx="1"','<smd name="S1" x="0" y="5" dx="0"')
bad('smdinner','<smd name="S1" x="0" y="5" dx="1" dy="2" layer="1"/>','<smd name="S1" x="0" y="5" dx="1" dy="2" layer="2"/>')
bad('smdsilk','<smd name="S1" x="0" y="5" dx="1" dy="2" layer="1"/>','<smd name="S1" x="0" y="5" dx="1" dy="2" layer="21"/>')
bad('emptyx','<hole x="5" y="30" drill="3"/>','<hole x="5" y="30" drill=""/>','shapes')
bad('padrill','<pad name="1" x="0" y="0" drill="0.8"/>','<pad name="1" x="0" y="0"/>')
bad('patext','<text x="0" y="-4" size="1.27" layer="25" ratio="10">','<text x="0" y="-4" size="1.27" layer="25" ratio="x">')


def load(cli, file, side):
    n = os.path.basename(file)[:-4]; d = f'{ROOT}/{side}/{n}'; os.makedirs(d, exist_ok=True)
    r = subprocess.run([cli, 'pcb', 'import', file, '-o', f'{side}/{n}/{n}.kicad_pcb', '--report-format', 'json', '--report-file', f'{side}/{n}/r.json'],
                       cwd=ROOT, env=dict(os.environ, BLOOD_KICAD_BRIDGE='/nonexistent'), capture_output=True, text=True, timeout=300)
    said = re.sub(r'\[name=[^\]]*\]', '', (r.stdout + r.stderr).replace(f"'{side}/", "'"))
    beside = [open(d + '/' + f).read() if os.path.exists(d + '/' + f) else None for f in ('r.json', n + '.kicad_dru')]
    return r.returncode, said, beside, f'{d}/{n}.kicad_pcb'

def one(file):
    n = os.path.basename(file)[:-4]
    ours, theirs = load(CLI, file, 'ours'), load(KICAD, file, 'kicad')
    # Text that is no XML, and empty numbers, are KiCad's to complain about.
    if ours[0] in (127, 254): return n, 'left to KiCad'
    if ours[:3] != theirs[:3]: return n, f'DIFFERS: {ours[0]} {ours[1]!r}\n  KiCad: {theirs[0]} {theirs[1]!r}'
    if ours[0]: return n, 'same'
    out = subprocess.run([sys.executable, HERE + '/import_diff.py', ours[3], theirs[3]], capture_output=True, text=True).stdout.strip()
    return n, 'same' if out == 'same' else 'DIFFERS\n' + out[:1500]

files = GIVEN or [D + f for f in sorted(os.listdir(D))]
with ThreadPoolExecutor(int(os.environ.get('P', '3'))) as pool: rows = list(pool.map(one, files))
for n, r in rows: print(f'{n}: {r}')
same = sum(r == 'same' for _, r in rows); left = sum(r == 'left to KiCad' for _, r in rows)
print(f'{same} of {len(rows)} the same, {left} left to KiCad')
sys.exit(same + left != len(rows))
