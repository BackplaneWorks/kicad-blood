#!/usr/bin/env python3
"""Writes Eagle schematics with what KiCad's test files lack: modules, variants, buses, turned parts, random wiring.

    sch_eagle_cases.py FOLDER [HOW_MANY_RANDOM]

Then: sch_import_diff.py BIN FOLDER"""
import os, random, sys

def text(x,y,t,layer=94,extra=''): return f'<text x="{x}" y="{y}" size="1.778" layer="{layer}"{extra}>{t}</text>'
lib='''<library name="mix"><packages><package name="P0603"><smd name="1" x="0" y="0" dx="1" dy="1" layer="1"/><smd name="2" x="1" y="0" dx="1" dy="1" layer="1"/></package></packages>
<symbols>
<symbol name="R"><wire x1="-2.54" y1="-0.889" x2="2.54" y2="-0.889" width="0.254" layer="94"/><wire x1="2.54" y1="0.889" x2="-2.54" y2="0.889" width="0.254" layer="94"/><rectangle x1="-1" y1="-0.5" x2="1" y2="0.5" layer="94" rot="R90"/><circle x="0" y="0" radius="0.4" width="0" layer="94"/><wire x1="0" y1="0" x2="1" y2="1" width="0.1" layer="94" curve="-77"/><polygon width="0.1" layer="94"><vertex x="0" y="0"/><vertex x="1" y="0" curve="40"/><vertex x="1" y="1"/></polygon><text x="-3.81" y="1.4986" size="1.778" layer="95">&gt;NAME</text><text x="-3.81" y="-3.302" size="1.778" layer="96" rot="MR90" font="fixed">&gt;VALUE</text><text x="0" y="3" size="1" layer="97">&gt;TOL</text><pin name="2" x="5.08" y="0" visible="off" length="short" direction="pas" swaplevel="1" rot="R180"/><pin name="1" x="-5.08" y="0" visible="off" length="short" direction="pas" swaplevel="1"/></symbol>
<symbol name="GND"><wire x1="-1.905" y1="0" x2="1.905" y2="0" width="0.254" layer="94"/><text x="-2.54" y="-2.54" size="1.778" layer="96">&gt;VALUE</text><pin name="GND" x="0" y="2.54" visible="off" length="short" direction="sup" rot="R270"/></symbol>
<symbol name="GATE"><wire x1="-5.08" y1="5.08" x2="5.08" y2="-5.08" width="0.4" layer="94"/><text x="2.54" y="5.715" size="1.778" layer="95">&gt;NAME</text><text x="2.54" y="-7.62" size="1.778" layer="96">&gt;VALUE</text><pin name="A!B!@1" x="-10.16" y="2.54" length="middle" direction="in" function="dot"/><pin name="B" x="-10.16" y="-2.54" length="middle" direction="in" function="dotclk"/><pin name="Y" x="10.16" y="0" length="middle" direction="oc" rot="R180"/></symbol>
<symbol name="PWR"><text x="0.6" y="-0.6" size="1.778" layer="95">&gt;NAME</text><pin name="VDD" x="0" y="7.62" visible="pad" length="middle" direction="pwr" rot="R270"/><pin name="VSS" x="0" y="-7.62" visible="pad" length="middle" direction="pwr" rot="R90"/></symbol>
</symbols><devicesets>
<deviceset name="R-" prefix="R" uservalue="yes"><description>&lt;b&gt;Resistor&lt;/b&gt; all sizes</description><gates><gate name="G$1" symbol="R" x="0" y="0"/></gates><devices><device name="0603" package="P0603"><connects><connect gate="G$1" pin="1" pad="1"/><connect gate="G$1" pin="2" pad="2"/></connects><technologies><technology name=""><attribute name="TOL" value="1%" constant="no"/><attribute name="MPN" value="ABC" constant="no"/></technology><technology name="HOT"><attribute name="TOL" value="5%" constant="no"/><attribute name="ZED" value="z" constant="no"/></technology></technologies></device></devices></deviceset>
<deviceset name="GND" prefix="GND"><gates><gate name="1" symbol="GND" x="0" y="0"/></gates><devices><device name=""><technologies><technology name=""/></technologies></device></devices></deviceset>
<deviceset name="74*00" prefix="IC"><gates><gate name="A" symbol="GATE" x="0" y="0" swaplevel="1"/><gate name="B" symbol="GATE" x="0" y="0" swaplevel="1"/><gate name="P" symbol="PWR" x="0" y="0" addlevel="request"/></gates><devices><device name="N" package="P0603"><connects><connect gate="A" pin="A!B!@1" pad="1 2"/><connect gate="P" pin="VDD" pad="14"/><connect gate="P" pin="VSS" pad="7"/></connects><technologies><technology name="LS"/><technology name="HC"><attribute name="FAM" value="hc"/></technology></technologies></device></devices></deviceset>
</devicesets></library>'''
def inst(p,g,x,y,rot='',extra=''): return f'<instance part="{p}" gate="{g}" x="{x}" y="{y}"'+(f' rot="{rot}"' if rot else '')+(f' smashed="yes">{extra}</instance>' if extra else '/>')
def seg(ws,ls='',js='',pins=''): return '<segment>'+''.join(f'<wire x1="{a}" y1="{b}" x2="{c}" y2="{d}" width="0.1524" layer="91"/>' for a,b,c,d in ws)+js+ls+pins+'</segment>'
def lab(x,y,rot='',kind=''): return f'<label x="{x}" y="{y}" size="1.778" layer="95"'+(f' rot="{rot}"' if rot else '')+(' xref="yes"' if kind else '')+'/>'
mod='''<module name="AMP" prefix="" dx="30.48" dy="20.32"><ports><port name="IN" side="left" coord="2.54" direction="in"/><port name="OUT" side="right" coord="0" direction="out"/><port name="VCC" side="top" coord="-5.08" direction="pwr"/><port name="G" side="bottom" coord="5.08" direction="io"/></ports><variantdefs/><parts><part name="R1" library="mix" deviceset="R-" device="0603" value="10k"/><part name="R2" library="mix" deviceset="R-" device="0603" technology="HOT"/><part name="GND1" library="mix" deviceset="GND" device=""/></parts>
<sheets><sheet><plain>'''+text(0,30,'inner &amp; text')+'''</plain><instances>'''+inst('R1','G$1',20.32,20.32)+inst('R2','G$1',40.64,20.32,'MR90')+inst('GND1','1',50.8,10.16)+'''</instances><busses/><nets><net name="IN" class="0">'''+seg([(5.08,20.32,15.24,20.32)],lab(7.62,20.32,'R180'))+'''</net><net name="OUT" class="0">'''+seg([(25.4,20.32,33.02,20.32),(33.02,20.32,33.02,15.24),(33.02,15.24,40.64,15.24)],lab(33.02,17.78,'R90'))+'''</net><net name="GND" class="0">'''+seg([(50.8,12.7,50.8,25.4),(50.8,25.4,40.64,25.4)])+'''</net><net name="G" class="0">'''+seg([(60.96,10.16,71.12,10.16)],lab(66.04,10.16))+'''</net></nets></sheet></sheets></module>'''
buses=('<busses><bus name="D[0..3]"><segment><wire x1="60.96" y1="0" x2="60.96" y2="40.64" width="0.762" layer="92"/><wire x1="60.96" y1="40.64" x2="101.6" y2="40.64" width="0.762" layer="92"/><label x="60.96" y="20.32" size="1.778" layer="95" rot="R90"/></segment></bus>'
 '<bus name="CTL:A,!B,C"><segment><wire x1="110" y1="0" x2="130" y2="20" width="0.762" layer="92"/></segment></bus></busses>')
nets=[('D0',seg([(60.96,10.16,45.72,10.16)],lab(50.8,10.16))),('D1',seg([(45.72,15.24,60.96,15.24)],lab(48.26,15.24))),('D2',seg([(60.96,5.08,76.2,5.08)],lab(71.12,5.08))),('D3',seg([(76.2,0,60.96,0)],lab(71.12,0))),
 ('E0',seg([(71.12,40.64,71.12,55.88)],lab(71.12,50.8,'R90'))),('E1',seg([(76.2,30.48,76.2,40.64)],lab(76.2,33.02,'R90'))),('E2',seg([(101.6,40.64,101.6,30.48)])),('E3',seg([(60.96,30.48,50.8,35.56)],lab(55.88,33.02))),('A',seg([(120,10,135,5)],lab(127,8,'','x'))),('X7',seg([(115,5,105,15)],lab(108,14,'R270'))),
 ('N$5',seg([(0,-20,10,-20)])+seg([(20,-20,30,-10)])),('N$6',seg([(0,-30,10,-30)])),('LONE',seg([(0,-40,0,-50)])),('CROSS',seg([(5,-55,5,-35),(5,-35,15,-35)],lab(5,-40)+lab(30,-34),'<junction x="5" y="-40"/>')),
 ('GND',seg([(-10.16,2.54,-10.16,-5.08)],'','','<pinref part="GND1" gate="1" pin="GND"/>'))]
attrs=lambda x,y: f'<attribute name="NAME" x="{x}" y="{y}" size="1.778" layer="95" rot="R90" align="top-right"/><attribute name="VALUE" x="{x+3}" y="{y}" size="1.5" layer="96" rot="MR180" display="off"/><attribute name="TOL" x="{x+5}" y="{y}" size="1" layer="96" align="center" display="both"/>'
parts='''<parts><part name="GND1" library="mix" deviceset="GND" device=""/><part name="R1" library="mix" deviceset="R-" device="0603" value="4k7"><attribute name="POWER" value="1W"/><attribute name="NOTE" value="hid" display="off"/><variant name="LITE" populate="no"/><variant name="PRO" value="9k1" technology="HOT"/><variant name="ODD" technology="COLD"/></part><part name="R" library="mix" deviceset="R-" device="0603" technology="HOT"/><part name="7" library="mix" deviceset="R-" device="0603"/><part name="IC1" library="mix" deviceset="74*00" device="N" technology="LS"/><part name="IC2" library="mix" deviceset="74*00" device="N" technology="HC" value="74HC00"/><part name="LOST" library="none" deviceset="X" device=""/></parts>'''
ins=''.join([inst('GND1','1',-10.16,0),inst('R1','G$1',-30.48,20.32,'R90',attrs(-28,20)),inst('R','G$1',-30.48,0,'MR0'),inst('7','G$1',-30.48,-20.32,'MR270',attrs(-25,-20)),inst('IC1','A',0,50.8),inst('IC1','B',30.48,50.8,'MR180',attrs(33,52)),inst('IC1','P',-20.32,50.8),inst('IC2','P',-40.64,50.8,'R90'),inst('IC2','A',-60,50.8,'R270'),inst('LOST','G',0,0),inst('NOPART','G',0,0)])
plain=text(-60,80,'Two\nlines','97',' rot="R90" align="center"')+text(-40,80,'~{x}',97,' font="vector" ratio="15" rot="MR45"')+text(-20,80,'',97)+'<wire x1="0" y1="80" x2="10" y2="80" width="0.3" layer="97" curve="180"/><wire x1="0" y1="85" x2="10" y2="90" width="0" layer="97" style="shortdash"/><circle x="20" y="80" radius="3" width="0.2" layer="97"/><circle x="30" y="80" radius="3" width="0" layer="97"/><rectangle x1="35" y1="75" x2="45" y2="80" layer="97" rot="R30"/><polygon width="0.2" layer="97"><vertex x="50" y="75"/><vertex x="60" y="75" curve="-90"/><vertex x="55" y="85"/></polygon><frame x1="-80" y1="-60" x2="140" y2="110" columns="4" rows="3" layer="97" border-left="no"/><dimension x1="0" y1="0" x2="1" y2="1" x3="2" y3="2" layer="97"/>'
def doc(mods,sheets,parts=parts):
    layers=''.join(f'<layer number="{n}" name="L{n}" color="4" fill="1" visible="yes" active="yes"/>' for n in (1,91,92,93,94,95,96,97))
    return f'''<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE eagle SYSTEM "eagle.dtd">
<eagle version="9.6.2"><drawing><settings><setting alwaysvectorfont="no"/></settings><grid distance="0.1" unitdist="inch" unit="inch" style="lines" multiple="1" display="no" altdistance="0.01" altunitdist="inch" altunit="inch"/><layers>{layers}</layers><schematic xreflabel="%F%N/%S.%C%R" xrefpart="/%S.%C%R"><libraries>{lib}</libraries><attributes/><variantdefs><variantdef name="LITE"/><variantdef name="PRO"/></variantdefs><classes><class number="0" name="default" width="0" drill="0"/></classes>{mods}{parts}<sheets>{sheets}</sheets></schematic></drawing></eagle>'''
def sheet(plain,mi,ins,bus,nets): return f'<sheet><plain>{plain}</plain><moduleinsts>{mi}</moduleinsts><instances>{ins}</instances>{bus}<nets>'+''.join(f'<net name="{n}" class="0">{s}</net>' for n,s in nets)+'</nets></sheet>'
d = sys.argv[1]
os.makedirs(d, exist_ok=True)
mi='<moduleinst name="AMP1" module="AMP" x="0" y="0"/><moduleinst name="AMP2" module="AMP" x="60.96" y="0" rot="R0"/>'
W=lambda n,s: open(f'{d}/{n}.sch','w').write(s)
W('plain only',doc('',sheet(plain,'','','<busses/>',[])))
W('parts',doc('',sheet('','',ins,'<busses/>',[])))
W('buses',doc('',sheet('','','',buses,nets)))
W('modules',doc(f'<modules>{mod}</modules>',sheet('',mi,'','<busses/>',[('OUT',seg([(20.32,0,40.64,0)]))])))
W('all',doc(f'<modules>{mod}</modules>',sheet(plain,mi,ins,buses,nets)+sheet('','',inst('R1','G$1',0,0),'<busses/>',[('D0',seg([(0,10,10,10)]))])))
W('badmodule',doc('',sheet('','<moduleinst name="A" module="NO" x="0" y="0"/>','','<busses/>',[])))
W('nosheets',doc('',''))
W('broken','<?xml version="1.0"?>\n<!DOCTYPE eagle SYSTEM "eagle.dtd">\n<eagle version="6"><drawing>')
# random wires, buses and labels
for k in range(int(sys.argv[2]) if len(sys.argv) > 2 else 14):
    r=random.Random(k); g=lambda a=14: r.randrange(-a,a)*2.54
    def path():
        x,y=g(),g(); out=[]
        for _ in range(r.randrange(1,4)):
            m=r.random(); nx,ny=(g(),y) if m<.42 else (x,g()) if m<.84 else (g(),g())
            if (nx,ny)!=(x,y): out.append((round(x,3),round(y,3),round(nx,3),round(ny,3)))
            x,y=nx,ny
        return out or [(0,0,2.54,0)]
    def labels(p,n): 
        s=''
        for _ in range(n):
            a,b,c,d2=r.choice(p); t=r.choice([0,.5,1,.25]); off=r.choice([0,0,0,1.27]); s+=lab(round(a+(c-a)*t,3),round(b+(d2-b)*t+off,3),r.choice(['','R90','R180','R270','MR0','MR180']))
        return s
    ns=[]
    for i in range(12):
        name=r.choice(['N$%d'%i,'SIG%d'%i,'D%d'%i,'!RST%d'%i,'A/B%d'%i]); segs=''
        for _ in range(r.randrange(1,3)): p=path(); segs+=seg(p,labels(p,r.choice([0,0,1,2])))
        ns.append((name,segs))
    b=''
    for i in range(2):
        p=path(); b+=f'<bus name="{["D[0..7]","A,B,!C"][i]}"><segment>'+''.join(f'<wire x1="{q[0]}" y1="{q[1]}" x2="{q[2]}" y2="{q[3]}" width="0.762" layer="92"/>' for q in p)+labels(p,r.choice([0,1]))+'</segment></bus>'
    pin=''.join(inst(p,q,g(),g(),r.choice(['','R90','R180','R270','MR0','MR90','MR180','MR270'])) for p,q in [('R1','G$1'),('R','G$1'),('IC1','A'),('IC1','P'),('GND1','1'),('IC2','P')])
    W(f'wires{k:02}',doc('',sheet('','',pin if k%2 else '',f'<busses>{b}</busses>',ns)))
