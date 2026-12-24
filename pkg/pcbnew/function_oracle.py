"""Compares the functions of custom rules with KiCad.
function_oracle.py KICAD_CLI PROBE BOARDS SEED [functions]. PROBE is drc_probe.check. Writes boards with routed footprints, pairs, chains, groups, sheets and microvia stacks, and assertion rules on what each function answers; DUMP=dir keeps them. Boards with 199 reports reached KiCad's limit and are left out."""
import collections,json,os,random,re,shutil,subprocess,sys,tempfile,uuid
from concurrent.futures import ThreadPoolExecutor
K,P,N,S=sys.argv[1],sys.argv[2],int(sys.argv[3]),int(sys.argv[4]); ONLY=sys.argv[5].split(',') if len(sys.argv)>5 else None
ROOT=os.environ.get('DUMP') or tempfile.mkdtemp()
NETS=['A','B','D_P','D_N','USB+','USB-','X_P_','X_N_','CLK1P2','CLK1N2','LONE_P','/s/Q','ÄP','ÄN']
CHAINS=['ch1','Ch2','long chain']; SHEETS=['/','/a/','/a/b/','/a/c/','/Power/']; GROUPS=['g1','G2','outer','']
class Gen:
    def __init__(s,r): s.r=r; s.ids={}; s.body=[]; s.refs=[]; s.free=[]
    def U(s,k): u=str(uuid.UUID(int=s.r.getrandbits(128),version=4)); s.ids[u]=k; s.free.append(u); return u
    def cp(s):
        t=''
        while s.r.random()<.3: t+=f' (custom_property "{s.r.choice(["k","Key","KEY","a b"])}" "{s.r.choice(["v","w","1.5",""])}")'
        return t
    def lay(s): return s.r.choice(['F.Cu','B.Cu','In1.Cu'])
    def track(s,a,b,l,net):
        w=s.r.choice([.2,.25,.3]); q=lambda p:f'{p[0]:g} {p[1]:g}'
        if s.r.random()<.15 and a!=b:
            m=((a[0]+b[0])/2+(b[1]-a[1])/4,(a[1]+b[1])/2-(b[0]-a[0])/4)
            s.body.append(f'(arc (start {q(a)}) (mid {q(m)}) (end {q(b)}) (width {w}) (layer "{l}") (net "{net}") (uuid "{s.U("arc")}"){s.cp()})')
        elif s.r.random()<.12: s.body.append(f'(gr_line (start {q(a)}) (end {q(b)}) (stroke (width {w}) (type solid)) (layer "{l}") (net "{net}") (uuid "{s.U("line")}"){s.cp()})')
        else: s.body.append(f'(segment (start {q(a)}) (end {q(b)}) (width {w}) (layer "{l}") (net "{net}") (uuid "{s.U("track")}"){s.cp()})')
    def via(s,p,net):
        ty,l=s.r.choice([('','"F.Cu" "B.Cu"'),('','"F.Cu" "B.Cu"'),('blind','"F.Cu" "In1.Cu"'),('buried','"In1.Cu" "In2.Cu"'),('micro','"F.Cu" "In1.Cu"')])
        s.body.append(f'(via {ty} (at {p[0]:g} {p[1]:g}) (size .6) (drill .3) (layers {l}) (net "{net}") (uuid "{s.U("via")}"){s.cp()})')
    def stack(s,x,y):
        for i in range(s.r.randint(2,5)):
            l=s.r.choice(['"F.Cu" "In1.Cu"','"In1.Cu" "In2.Cu"','"In2.Cu" "B.Cu"','"F.Cu" "In2.Cu"'])
            s.body.append(f'(via micro (at {x+s.r.choice([0,0,.1,.2,.21,.3]):g} {y+s.r.choice([0,0,.1,.2]):g}) (size .4) (drill {s.r.choice([.2,.2,.1])}) (layers {l}) (net "{s.r.choice(NETS[:3])}") (uuid "{s.U("microvia")}"))')
    def fp(s,x,y,nets):
        ref=s.r.choice(['U','R','j'])+str(s.r.choice([1,2,3,12])); s.refs.append(ref); b=s.r.random()<.3; pads=[]
        t=''
        for i in range(s.r.randint(1,4)):
            px=(-2.5+i*1.6); n=s.r.choice(nets); num=s.r.choice([str(i+1),str(i+1),'A'+str(i),'1',''])
            k=s.r.choice(['thru_hole','smd','smd','np_thru_hole'])
            l='"*.Cu"' if k!='smd' else ('"B.Cu"' if b else '"F.Cu"')
            if k!='np_thru_hole': pads.append(((x+px,y),n,k=='smd' and ('B.Cu' if b else 'F.Cu')))
            t+=f'(pad "{num}" {k} circle (at {px:g} 0) (size .8 .8) {"" if k=="smd" else "(drill .4)"} (layers {l}) {"" if k=="np_thru_hole" else f"(net {chr(34)}{n}{chr(34)})"} (uuid "{s.U("pad")}"){s.cp()})'
        side='B' if b else 'F'
        prop=lambda n,v:f'(property "{n}" "{v}" (at 0 2 0) (layer "{side}.Fab") (uuid "{s.U("field")}") (effects (font (size 1 1) (thickness .15))))'
        cl=s.r.sample(['CC','CD','Big'],s.r.randint(0,2)); sh=s.r.choice(SHEETS)
        s.body.append(f'(footprint "lib:{s.r.choice(["part_a","part_b"])}" (layer "{side}.Cu") (uuid "{s.U("footprint")}") (at {x} {y}) {prop("Reference",ref)} {prop("Value",s.r.choice(["10k","VAL",""]))} {prop("Extra",s.r.choice(["e1","10k"])) if s.r.random()<.5 else ""} {"(component_classes "+" ".join(f"(class {chr(34)}{c}{chr(34)})" for c in cl)+")" if cl else ""} (path "/{uuid.UUID(int=s.r.getrandbits(128),version=4)}") (sheetname "{sh}") (sheetfile "x.kicad_sch") (attr {s.r.choice(["smd","through_hole"])}) (fp_line (start -3 1) (end 3 1) (stroke (width .12) (type solid)) (layer "{side}.{s.r.choice(["SilkS","SilkS","Cu"])}") (uuid "{s.U("fp line")}"){s.cp()}) {t} {s.cp()})')
        return pads
    def table(s,x,y): s.body.append(f'(table (uuid "{s.U("table")}") (layer "F.SilkS") (column_count 1) (border (external yes) (header no) (stroke (width .1) (type solid))) (separators (rows yes) (cols yes) (stroke (width .1) (type solid))) (column_widths 8) (row_heights 5) (cells (table_cell "x" (start {x} {y}) (end {x+8} {y+5}) (margins .5 .5 .5 .5) (span 1 1) (layer "F.SilkS") (uuid "{s.U("cell")}") (effects (font (size 1 1) (thickness .15)))))'+s.cp()+')')
def board(r):
    g=Gen(r); nets=r.sample(NETS,r.randint(2,4)); 
    for n in list(nets):
        for a,b in (('_P','_N'),('+','-'),('P','N')):
            if a in n and r.random()<.7: nets.append(n.replace(a,b)); break
    nets=[n for n in dict.fromkeys(nets) if n in NETS]
    pads=[p for i in range(r.randint(2,4)) for p in g.fp(20+i*12,30+r.choice([0,0,6]),nets)]
    by=collections.defaultdict(list)
    for p in pads: by[p[1]].append(p)
    for n,ps in by.items():
        for a,b in zip(ps,ps[1:]):
            if r.random()<.2: continue
            for _ in range(r.choice([1,1,2])):
                l=a[2] or b[2] or g.lay(); m=(round((a[0][0]+b[0][0])/2,2),round(a[0][1]+r.choice([-4,-3,3,5,-4]),2))
                g.track(a[0],m,l,n)
                if b[2] and b[2]!=l or r.random()<.2: g.via(m,n); l=b[2] or g.lay()
                g.track(m,b[0],l,n)
                if r.random()<.2: g.track(m,(m[0],m[1]-3),l,n)
    if r.random()<.4: g.stack(20,50)
    if r.random()<.3: g.stack(30,50)
    if r.random()<.2: g.table(60,50)
    if r.random()<.3:
        n=r.choice(nets); g.body.append(f'(zone (net "{n}") (layer "F.Cu") (uuid "{g.U("zone")}") (hatch edge .5) (connect_pads yes (clearance .3)) (min_thickness .25) (fill yes (thermal_gap .5) (thermal_bridge_width .5)) (polygon (pts (xy 15 20) (xy 50 20) (xy 50 40) (xy 15 40))) (filled_polygon (layer "F.Cu") (pts (xy 15 20) (xy 50 20) (xy 50 24) (xy 15 24))){g.cp()})')
    if r.random()<.8:
        free=list(g.free); r.shuffle(free); prev=None
        for i in range(r.randint(1,3)):
            u=str(uuid.UUID(int=r.getrandbits(128),version=4)); m=[free.pop() for _ in range(min(len(free),r.randint(1,4)))]
            m=[x for x in m if g.ids[x] not in ('pad','field','fp line','cell')]
            if prev and r.random()<.6: m.append(prev)
            if m: g.body.append(f'(group "{r.choice(GROUPS)}" (uuid "{u}") (members {" ".join(chr(34)+x+chr(34) for x in m)}))'); prev=u
    if r.random()<.7:
        t=''; left=list(nets); r.shuffle(left)
        for c in r.sample(CHAINS,r.randint(1,3)):
            m=[left.pop() for _ in range(min(len(left),r.randint(1,2)))]
            if m: t+=f'(net_chain (name "{c}") (members {" ".join(f"(net {chr(34)}{x}{chr(34)})" for x in m)}))'
        g.body.append(f'(net_chains {t})')
    return g,nets
def call(r,g,f):
    w=lambda *a:r.choice(a)
    ref=lambda:w(r.choice(g.refs),r.choice(g.refs),r.choice(g.refs).lower(),r.choice(g.refs)[0]+'*','?1','*')
    end=lambda:ref()+w('','-1','-2','-3','-A1','-*','-?','-')
    arg={'existsOnLayer':lambda:w('F.Cu','B.Cu','In1.Cu','*.Cu','F.*','F.SilkS','Nope','F.Fab','?.Cu'),'memberOf':lambda:w('g1','G2','outer','g*','*','G1'),
     'memberOfFootprint':lambda:w(ref(),'lib:*','lib:part_a','${Class:CC}','${Class:C*}','${Class:cc}'),'memberOfSheet':lambda:w('/','/a/','/a','/a/b/','/a/*','*','/A/','/Power','/*/','a'),
     'inDiffPair':lambda:w('D','D_','D_P','USB','USB+','X','X_','CLK1','LONE','*','D*','LONE*','Ä','CLK*','?'),'inNetChain':lambda:w('ch1','Ch2','ch*','*','long chain','CH1','ch?'),
     'inNetChainClass':lambda:w('fast','F*','*','slow','Fast'),'getField':lambda:w('Reference','Value','Extra','value','Nope','extra'),'hasNetclass':lambda:w('Default','HS','*','H?','hs'),
     'hasExactNetclass':lambda:w('Default','HS','HS,Default','*'),'hasComponentClass':lambda:w('CC','C*','Big','cc','*','CC,CD'),'customProperty':lambda:w('k','K','key','a b','none',''),'fromTo':lambda:end()}
    arg['memberOfGroup']=arg['memberOf']; arg['memberOfSheetOrChildren']=arg['memberOfSheet']; arg['hasCustomProperty']=arg['customProperty']
    up=w('A','A','A','A','A','A.Parent'); a=[]
    if f in arg:
        a=[arg[f]()]
        if f=='fromTo': a.append(end())
        if r.random()<.015: a[r.randrange(len(a))]=''
        if r.random()<.01: a.pop()
    if r.random()<.01: a.append('A*')
    e=f'{up}.{w(f,f,f,f.lower())}({", ".join(chr(39)+x+chr(39) for x in a)})'
    if f in('getField','customProperty'): e+=w(' == ',' == ',' != ')+chr(39)+w('10k','VAL','','v','w','1.5','e1','?*','*')+chr(39)
    return e
FUNCS=['existsOnLayer','isPlated','isMicroVia','isBlindVia','isBuriedVia','isBlindBuriedVia','isStackedVia','memberOf','memberOfGroup','memberOfFootprint','memberOfSheet','memberOfSheetOrChildren','isCoupledDiffPair','inDiffPair','inNetChain','hasNetChain','inNetChainClass','getField','hasNetclass','hasExactNetclass','hasComponentClass','customProperty','hasCustomProperty']+['fromTo']*6
def one(k):
    r=random.Random(S*100003+k); g,nets=board(r); d=f'{ROOT}/{S}_{k}'; os.makedirs(d,exist_ok=True); rules=[]
    for q in range(9):
        f=r.choice(ONLY or FUNCS); e=call(r,g,f)
        # A call that lacks an argument takes KiCad's previous operand off its stack, so those stay alone.
        whole=lambda c:c if '()' not in c or re.search(r'(?i)\.(isPlated|is\w*Via|isCoupledDiffPair|hasNetChain)\(\)',c) and not re.search(r"\('[^']*'\)",c) else 'A.isPlated()'
        if r.random()<.25: e=''.join((r.choice([' && ',' || ']) if i else '')+r.choice(['','','!'])+whole(call(r,g,r.choice(FUNCS)) if i else e) for i in range(r.randint(2,4)))
        # Half the calls stand in the condition of a rule that always fails.
        rules.append((f,e,r.random()<.5))
    pro={'net_settings':{'classes':[{'name':'Default','clearance':.1,'track_width':.2,'via_diameter':.6,'via_drill':.3,'microvia_diameter':.3,'microvia_drill':.1,'diff_pair_gap':.25,'diff_pair_width':.2,'diff_pair_via_gap':.25,'priority':2147483647},{'name':'HS','clearance':.1,'priority':0}],'netclass_patterns':[{'pattern':r.choice(NETS),'netclass':'HS'}],'meta':{'version':5},'net_chain_classes':{c:r.choice(['Fast','fast','slow','']) for c in r.sample(CHAINS,r.randint(0,3))}}}
    open(d+'/x.kicad_pcb','w').write('(kicad_pcb (version 20261031) (generator "pcbnew") (general (thickness 1.6)) (paper "A4") (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (7 "B.SilkS" user) (1 "F.Mask" user) (3 "B.Mask" user) (25 "Edge.Cuts" user) (31 "F.CrtYd" user) (29 "B.CrtYd" user) (35 "F.Fab" user) (33 "B.Fab" user)) (setup)\n'+'\n'.join(g.body)+')')
    json.dump(pro,open(d+'/x.kicad_pro','w'),ensure_ascii=False)
    open(d+'/x.kicad_dru','w').write('(version 1)\n'+''.join(f'(rule r{q} (condition "{e}") (constraint assertion "A.Type == \'none\'"))\n' if c else f'(rule r{q} (constraint assertion "!({e})"))\n' for q,(f,e,c) in enumerate(rules)))
    p=subprocess.run([K,'pcb','drc','--severity-all','--format','json','-o',d+'/d.json',d+'/x.kicad_pcb'],capture_output=True,text=True)
    o=subprocess.run([P,d+'/x.kicad_pcb','rules'],capture_output=True,text=True).stdout
    if not os.path.exists(d+'/d.json') or '#note rule' in o:
        # KiCad stops at a rule it cannot compile; ours leaves it out and says so.
        both='#note rule' in o and 'could not compile' in p.stdout+p.stderr
        return k,'refused by both' if both else 'refused by one','' if both else [l for l in o.split('\n') if '#note' in l] or p.stdout+p.stderr,[],rules,g
    v=[x for x in json.load(open(d+'/d.json'))['violations'] if x['type']=='assertion_failure']
    if len(v)>=199: return k,'full','',[],rules,g
    a=collections.Counter((x['items'][0]['uuid'],int(re.search(r"r(\d+)",x['description'])[1])) for x in v if x['items'][0]['uuid'] in g.ids)
    b=collections.Counter((l.split()[-2],int(l.split()[-1][1:])) for l in o.split('\n') if l.startswith('assertion_failure') and l.split()[-2] in g.ids)
    return k,'',[('missing',)+x for x in a-b]+[('extra',)+x for x in b-a],a,rules,g
if __name__=='__main__':
    kinds=collections.defaultdict(list); state=collections.Counter(); hit=collections.Counter(); bad=0
    with ThreadPoolExecutor(min(20,os.cpu_count())) as ex:
        for k,s,diff,a,rules,g in ex.map(one,range(N)):
            state[s]+=1
            if s=='refused by one' and state[s]<6: print(k,str(diff)[:300],[x[1] for x in rules])
            if s: continue
            bad+=bool(diff)
            for u,q in a: hit[rules[q][0]]+=1
            for w,u,q in diff: kinds[(rules[q][0],g.ids[u],w)].append((k,rules[q][1:]))
    for x,l in sorted(kinds.items()): print(*x,len(l),*l[0])
    print(N,'boards',sum(hit.values()),'findings',bad,'boards differ;',dict(state)); print(dict(hit)); print('never seen:',[n for n in dict.fromkeys(ONLY or FUNCS) if not hit[n]])
    if 'DUMP' not in os.environ: shutil.rmtree(ROOT,ignore_errors=True)
