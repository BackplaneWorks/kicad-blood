"""Compares the net classes of random projects with KiCad.
netclass_oracle.py KICAD_CLI PROBE BOARDS SEED. PROBE is drc_probe.check. Every board holds parallel tracks of oddly named nets;
rules ask for class names, and the tracks lie closer than some clearances; one class has a name no rule can hold. Classes leave settings out at random, patterns are
wildcards, expressions and buses, and projects come in all versions of their format. DUMP=DIR keeps the boards."""
import collections,json,os,random,re,shutil,subprocess,sys,tempfile
from concurrent.futures import ThreadPoolExecutor
K,P,N,S=sys.argv[1],sys.argv[2],int(sys.argv[3]),int(sys.argv[4])
NETS=['/MOSI','/MISO','/CLK','/CS-0','/CS-12','/CS','N1','N12','D0','D3','D07','USB_D+','USB_D-','+3V3','+3V3A','GND','gnd','/A/D[1]','Net-(U1-VBUS)','Net-(J3-Pin_1)',
      '/SIG_1','/SIG_{1}','~{RST}','~RST~','a b','ABN','ABP','{slash}X','X.Y','XaY','N$1','D[0..3]','G{N1 N12}','MOSI','/A//MOSI','(A','A|B','\u03a9x','D~{A}']
CLASSES=['Default','HS','Power','A','B b','Zed']
ODD='Tail\\'  # KiCad cannot write this one into a rule and says so
KEYS=['clearance','track_width','via_diameter','via_drill','microvia_diameter','microvia_drill','diff_pair_width','diff_pair_gap','wire_width','bus_width']
ATOMS=['A','B','D','N','1','3','/','MOSI','USB','.','\\d','\\w','[A-Z]','[^/]','[0-9]','[+-]','\\+','_','(1|3)','(?:MO|MI)','V','S','-','\\.','[[:digit:]]','~','x','\\b','\\s','[\\d+]','(?i)','(?!M)','(?=/)','|','^','$',')','(','[','{','}']
def pattern(r):
    q=r.random()
    if q<.2: return r.choice(NETS)
    if q<.35:
        n=r.choice(NETS); i=r.randrange(len(n)+1); j=r.randrange(i,len(n)+1); return n[:i]+r.choice('*?*')+n[j:]
    if q<.55: return r.choice(['/MOSI|/MISO|/CLK','/MOSI|/MISO|/CS-?[0-9]+|','.*/\\+.*|\\+.*','.*_[PN]','.*D[+-]','/SIG_{1}','USB_D+','+3V3','+3V3A?','Net-(U1-VBUS)','Net-(J*-Pin_*)','N$1','D[0..3]','D[00..12]','G{N1 N12}','{MOSI CLK}','USB_D{+ -}','AB[1..2]P','~{RST}','','*','.*','D_{[1..3]}','{/MOSI /CLK}','"a b"','G{D[0..3] "a b"}','a\\ b','AB[2..2]','N[1..2','{a\\ b}'])
    out=''
    for _ in range(r.randint(1,5)): out+=r.choice(ATOMS)+r.choice(['']*5+['*','+','?','{1}','{0,2}','{1,}','{2}','*?','??','{,2}','{ 1, 2 }','{1}{2}','+?','*+'])
    return out
def project(r):
    v=r.choice([5]*6+[None,0,1,2,3,4]); cs=[]
    for n in CLASSES+[ODD]:
        if r.random()<.25: continue
        c={'name':n}
        if r.random()<.8: c['priority']=r.choice([0,0,1,2,2147483647,-1])
        full=r.random()<.35
        for k in KEYS:
            if full or r.random()<.75: c[k]=r.choice([.1,.15,.2,.25,.3]) if k=='clearance' else .3
        if v is not None and v<3 and r.random()<.8: c['nets']=r.sample(NETS,r.randint(0,4))
        if r.random()<.2: c['tuning_profile']=r.choice(['','P1'])
        cs.append(c)
    r.shuffle(cs)
    names=CLASSES+['Ghost','Aaa',ODD]
    ns={'classes':cs,'netclass_patterns':[{'pattern':pattern(r),'netclass':r.choice(names)} for _ in range(r.randint(0,7))]}
    if v is not None: ns['meta']={'version':v}
    a={}
    for n in r.sample(NETS,r.randint(0,5)): a[n]=r.choice(names) if v is not None and v<4 else r.sample(names,r.randint(0,3))
    ns['netclass_assignments']=a
    return {'net_settings':ns,'board':{'design_settings':{'rules':{'min_clearance':0.0},'rule_severities':{'track_dangling':'ignore','missing_tuning_profile':'ignore'}}}}
def one(k):
    r=random.Random(S*100003+k); d=f'{ROOT}/{S}_{k}'; os.makedirs(d)
    nets=r.sample(NETS,14); q=lambda s:s.replace('\\','\\\\').replace('"','\\"')
    b='(kicad_pcb (version 20260206) (generator "pcbnew") (general (thickness 1.6)) (paper "A4") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)) (setup)\n'
    y=20
    for i,n in enumerate(nets):
        b+=f'(segment (start 20 {y:.3f}) (end 40 {y:.3f}) (width 0.2) (layer "F.Cu") (net "{q(n)}") (uuid "00000000-0000-4000-8000-{i:012x}"))\n'
        y=round(y+.2+r.choice([.12,.17,.22,.27,.4]),3)
    ask=[f"A.hasNetclass('{r.choice(CLASSES+['Ghost','Aaa','*','D*','?'])}')" for _ in range(3)]
    ask+=[f"A.hasExactNetclass('{r.choice(['Default','HS','HS,Default','A','A,HS','Ghost,Default','A,Power,Default'])}')",f"A.NetClass == '{r.choice(['Default','HS','A*','*,*','Power','hs'])}'"]
    dru='(version 1)\n'+''.join(f'(rule r{i} (constraint assertion "!{a}"))\n' if a.startswith('A.has') else f'(rule r{i} (constraint assertion "!({a})"))\n' for i,a in enumerate(ask))
    pro=project(r)
    open(d+'/x.kicad_pcb','w').write(b+')'); open(d+'/x.kicad_dru','w').write(dru); json.dump(pro,open(d+'/x.kicad_pro','w'),ensure_ascii=False)
    p=subprocess.run([K,'pcb','drc','--severity-all','--all-track-errors','--format','json','-o',d+'/d.json',d+'/x.kicad_pcb'],capture_output=True,text=True)
    if not os.path.exists(d+'/d.json'): return k,None,None,nets,ask,p.stdout+p.stderr
    a=collections.Counter()
    for v in json.load(open(d+'/d.json'))['violations']:
        ids=tuple(sorted(int(i['uuid'][-12:],16) for i in v['items']))
        if v['type']=='assertion_failure': a[('r'+re.search(r'r(\d+)',v['description'])[1],ids)]+=1
        if v['type']=='clearance': a[('clearance',ids)]+=1
        if v['type']=='generic_warning': a[('generic_warning',ids)]+=1
    o=subprocess.run([P,d+'/x.kicad_pcb','rules'],capture_output=True,text=True).stdout
    c=collections.Counter()
    for l in o.split('\n'):
        w=l.split()
        if l.startswith('assertion_failure'): c[(w[-1],(int(w[-2][-12:],16),))]+=1
        if l.startswith('generic_warning'): c[('generic_warning',())]+=1
        if l.startswith('clearance'): c[('clearance',tuple(sorted(int(x[-12:],16) for x in w if x.startswith('00000000-'))))]+=1
    return k,a,c,nets,ask,pro
if __name__=='__main__':
    ROOT=os.environ.get('DUMP') or tempfile.mkdtemp()
    tot=bad=unread=0
    with ThreadPoolExecutor(8) as ex:
        for k,a,c,nets,ask,pro in ex.map(one,range(N)):
            if a is None:
                unread+=1; print(k,'unread',pro[:200]); continue
            tot+=sum(a.values())
            if a==c: continue
            bad+=1
            if bad>12: continue
            print('board',k)
            for w,m in (('KiCad only',a-c),('ours only',c-a)):
                for (rule,ids) in list(m)[:5]: print('  ',w,ask[int(rule[1:])] if rule[0]=='r' else rule,[nets[i] for i in ids])
            ns=pro['net_settings']; print('   version',ns.get('meta'),'patterns',[(p['pattern'],p['netclass']) for p in ns['netclass_patterns']],'assigned',ns['netclass_assignments'])
    if not os.environ.get('DUMP'): shutil.rmtree(ROOT,ignore_errors=True)
    print(N,'boards',tot,'findings',bad,'differ',unread,'unread')
