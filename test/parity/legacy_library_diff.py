#!/usr/bin/env python3
"""KiCad 5 symbol libraries through `sym upgrade`, KiCad against ours: files, output and exit codes.

legacy_library_diff.py CLI FOLDER             every .lib below FOLDER as it is (KiCad needs minutes for the largest)
legacy_library_diff.py CLI FOLDER SEED COUNT  COUNT damaged copies of the small ones
Set KICAD_ORACLE_CLI to KiCad's kicad-cli. Where KiCad prints an offset it never set, the offset is not compared."""
import concurrent.futures as cf, hashlib, os, pathlib, random, re, shutil, subprocess, sys, tempfile
OURS,ROOT=os.path.abspath(sys.argv[1]),pathlib.Path(sys.argv[2]); damage=len(sys.argv)>3
seed,n=(int(sys.argv[3]),int(sys.argv[4])) if damage else (0,0)
TMP=tempfile.TemporaryDirectory(); W=pathlib.Path(TMP.name)
K=os.environ.get('KICAD_ORACLE_CLI') or os.path.expanduser('~/.backplane-gpui-fresh/home/kicad/10.99.0-bp.17.4/bin/kicad-cli')
src=[p for p in sorted(ROOT.rglob('*.lib')) if p.read_bytes()[:8].lower()==b'eeschema' and (not damage or p.stat().st_size<9000)]
R=random.Random(seed)
extra=['T 900 10 20 50 0 1 1 "a \'\'b\'\' ~c~" Italic 1 L T','T 0 10 20 50 1 0 1 hid~den Normal 0 C C','T 0 5 5 40 0 0 0 sp~ace','B 4 0 1 10 0 0 100 100 200 0 300 300 f','B 3 0 1 10 0 0 1 1 2 2 N','A 0 0 100 0 900 0 1 10 N','A 0 0 100 -1800 -1 0 1 10 F 100 0 0 100','A 10 20 50 1 1799 0 1 0','A 0 0 71 450 2250 0 1 0 f','C 0 0 0 0 1 0 N','X ~RST~ A1 0 0 100 L 50 40 0 2 w NIC','X a~b 7 0 0 0 Q 50 40 1 1 T V','X P 9 0 0 200 D 0 0 1 1 E F','X P 9 0 0 200 D 0 0 1 1 E IL','P 3 0 1 0 0 0 10 10 0 0','# x','','Pfoo','F5 "x ~Y" 0 0 50 V V L TIB "Value"','S 0 0 10 10 2 1 -5 f']
outer=['ALIAS one two/three a:b','F4 "part" 1 2 50 H I C CNN "MPN"','F5 "~" 1 2 50 H V R BNN','F0 "~" 0 0 50 H V','$FPLIST','F3 "a\\"b\\\\c" 0 0 50 H I C CNN','F1 "x" 0 0 60 H V L TNB']
def cut(l):
    w=l.split(' ')
    i=R.randrange(len(w)); k=R.randrange(5)
    if k==0: del w[i]
    elif k==1: w[i]=R.choice(['~','x','-1','1.5','""','"','N','99999999999999999999','0','P','é'])
    elif k==2: w.insert(i,R.choice(['','0','N','"a"']))
    elif k==3: w=w[:i]
    else: w[i]=w[i][::-1]
    return ' '.join(w)
def make(i):
    L=R.choice(src).read_text(errors='surrogateescape').split('\n')[:400]
    for _ in range(R.choice([1,1,2])):
        j=R.randrange(len(L)); k=R.randrange(4)
        d=[x for x,l in enumerate(L) if l.startswith('DRAW')]; e=[x for x,l in enumerate(L) if l.startswith('DEF')]
        if k==0 and d: L.insert(R.choice(d)+1,R.choice(extra))
        elif k==1 and e: L.insert(R.choice(e)+1,R.choice(outer))
        elif k==2: L[j]=cut(L[j])
        elif R.random()<.5: del L[j]
        elif e: j=R.choice(e); L[j]=cut(L[j])
    if R.random()<.08: L[0]=R.choice(['EESchema-LIBRARY Version 2.2','EESchema-LIBRARY Version 1.9','EESchema-LIBRARY Version 2/10/2006-18:49:15','EESchema-LIB Version 2.3 SYMBOL','EESchema-LIBRARY Version x','EESchema-LIBRARY Version 2.5'])
    s='\n'.join(L)
    if R.random()<.05: s=s[:R.randrange(len(s))]
    p=W/f'{i}.lib'; p.write_bytes(s.encode(errors='surrogateescape'))
    if R.random()<.3:
        N=[l.split()[1] for l in L if l.startswith('DEF ') and len(l.split())>1] or ['x']
        p.with_suffix('.dcm').write_text('EESchema-DOCLIB  Version 2.0\n#\n'+''.join(f'$CMP {R.choice(N+["zz"])}\nD d{q} "x" \nK k{q}\n{R.choice(["F http://x","","Z bad","#"])}\n$ENDCMP\n#\n' for q in range(3)))
    return p
def one(p):
    r=[]
    for tag,c in (('k',K),('o',OURS)):
        o=p.with_suffix(f'.{tag}.kicad_sym')
        e=dict(os.environ,BLOOD_KICAD_NO_BRIDGE='1')
        try: q=subprocess.run([c,'sym','upgrade','-o',str(o),str(p)],capture_output=True,text=True,timeout=40 if damage else 1500,env=e); t=(q.returncode,q.stdout,re.sub(r'(prematurely.*|missing ENDDEF.*|ENDHEADER not.*)offset -?\d+',r'\1offset ?',q.stderr))
        except subprocess.TimeoutExpired: t=('hang','','')
        r.append((t,o.read_text() if o.exists() else None))
    return p,r
def copies():
    seen={}
    for p in src:
        d=p.with_suffix('.dcm'); seen.setdefault(hashlib.md5(p.read_bytes()+(d.read_bytes() if d.exists() else b'')).digest(),p)
    for i,p in enumerate(seen.values()):
        shutil.copy(p,W/f'{i}.lib'); d=p.with_suffix('.dcm')
        if d.exists(): shutil.copy(d,W/f'{i}.dcm')
        yield W/f'{i}.lib'
P=[make(i) for i in range(n)] if damage else list(copies())
with cf.ThreadPoolExecutor(4) as ex: res=list(ex.map(one,P))
same=bad=0
for p,((a,x),(b,y)) in res:
    if a==b and x==y: same+=1; bad+=a[0]!=0; continue
    print('DIFF',p.name,a[0],b[0],'files same' if x==y else 'files differ'); 
    if a!=b: print('  K',(a[1]+a[2]).replace(str(W),'').strip()[-230:]); print('  O',(b[1]+b[2]).replace(str(W),'').strip()[-230:])
print(same,'of',len(P),'same,',bad,'of them refused'); sys.exit(same!=len(P))
