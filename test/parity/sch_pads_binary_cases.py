#!/usr/bin/env python3
"""Altered copies of binary PADS Logic schematics, for sch_import_diff.py: values moved, bits turned, fields swapped between rows.

    sch_pads_binary_cases.py SEED COUNT OUT_FOLDER FOLDER_WITH_SCH_FILES"""
import sys,random,struct,glob,os
seed,count,out=int(sys.argv[1]),int(sys.argv[2]),sys.argv[3]
R=random.Random(seed); os.makedirs(out,exist_ok=True)
S=sorted(glob.glob(sys.argv[4]+'/*.sch'))
def tables(d):
    u=lambda a:struct.unpack_from('<I',d,a)[0]
    t=[]; at=0x254
    for i in range(1,20):
        n=u(0x20+i*28+12); t.append((i,at,n,u(0x20+i*28+8))); at+=n
    for s in range(u(0x20+3*28+8)):
        st=at; at+=20+24*28
        for i in range(23):
            r=st+20+i*28; n=u(r+16); t.append((100+i+1,at,n,u(r+12))); at+=n
    return [x for x in t if x[2]]
for k in range(count):
    f=S[(k+seed)%len(S)]; d=bytearray(open(f,'rb').read()); T=tables(d)
    for _ in range(R.choice([1,1,2,4])):
        i,at,n,rows=R.choice(T); m=R.random(); p=at+R.randrange(n)
        w=n//rows if rows else 0
        if m<.35: d[p]=R.randrange(256)
        elif m<.6:
            p=min(p&~1,at+n-2) if (p-at)%2==0 else p-1
            v=struct.unpack_from('<H',d,p)[0]; struct.pack_into('<H',d,p,(v+R.choice([1,-1,50,-50,100,450,900,1800,2700,-900]))&0xffff)
        elif m<.8: d[p]^=1<<R.randrange(8)
        elif w>1 and rows>1:   # one value taken from another row
            a,b=R.randrange(rows),R.randrange(rows); q=R.randrange(w)&~1; l=R.choice([2,2,4]); l=min(l,w-q)
            d[at+a*w+q:at+a*w+q+l]=d[at+b*w+q:at+b*w+q+l]
        else: d[p]=R.choice([0,1,2,3,4,8,255])
    open(f'{out}/m{seed}_{k:03d}_{os.path.basename(f)}','wb').write(d)
