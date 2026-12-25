#!/usr/bin/env python3
"""Binary PADS Logic schematics with other pictures in them, for sch_import_diff.py: bitmaps of all depths, metafiles drawn at random, boxes stretched and turned over.

    sch_pads_picture_cases.py SEED COUNT OUT_FOLDER OLE_IMAGES.sch

OLE_IMAGES.sch is KiCad's qa/data/eeschema/plugins/pads/binary/ole_images.sch: its first object, a bitmap, is large enough to hold any of these."""
import os,random,struct,sys
seed,count,out=int(sys.argv[1]),int(sys.argv[2]),sys.argv[3]
R=random.Random(seed); os.makedirs(out,exist_ok=True)
D=open(sys.argv[4],'rb').read()
AT,LONG=36999,176640          # the bitmap's compound file
END=AT+LONG+38                # extent, box, sheet and flags follow

def sectors(c):
    """Where every byte of the stream \\x01Ole10Native lies in the compound file."""
    U=lambda a:struct.unpack_from('<I',c,a)[0]
    fat=[]
    for k in range(109):
        s=U(76+4*k)
        if s<0xfffffffa: fat+=struct.unpack_from('<128I',c,(s+1)*512)
    s=U(48)
    while s<0xfffffffa:
        for e in range(4):
            a=(s+1)*512+128*e; n=U(a+64)&0xffff
            if n and c[a:a+n-2].decode('utf-16le')=='\x01Ole10Native':
                p,left,o=U(a+116),U(a+120),[]
                while p<0xfffffffa and left>0: o+=range((p+1)*512,(p+1)*512+min(512,left)); left-=512; p=fat[p]
                return o
        s=fat[s]
WHERE=sectors(D[AT:AT+LONG])

def bitmap():
    deep=R.choice([1,4,8,16,24,24,32]); w,h=R.randint(1,90),R.randint(1,70)
    line=(w*deep+31)//32*4; few=0
    if deep<16: few=R.choice([0,R.randint(2,1<<deep)])
    n=few or (1<<deep if deep<16 else 0)
    cols=b''.join(bytes([R.randrange(256) for _ in range(3)]+[0]) for _ in range(n))
    rows=bytearray(line*h)
    for i in range(len(rows)):
        rows[i]=R.randrange(256) if R.random()<.3 else rows[i-1]
    if n and n<1<<deep: rows=bytearray(len(rows)) if deep>1 else rows
    if deep==32 and R.random()<.5: rows[3::4]=bytes(w*h)
    res=R.choice([0,2834,3780,3937,11811,99])
    f=54+len(cols)
    return b'BM'+struct.pack('<IHHI',f+len(rows),0,0,f)+struct.pack('<IiiHHIIiiII',40,w,h if R.random()<.8 else -h,1,deep,0,len(rows),res,res,few,0)+cols+bytes(rows)

def metafile():
    X,Y=R.choice([(400,300),(4000,2250),(90,120),(20000,9000)]); rec=[]
    def put(f,*a): rec.append((f,[v&0xffff for v in a]))
    ox,oy=R.choice([(0,0),(R.randint(-X//4,X//4),R.randint(-Y//4,Y//4))])
    place=R.random()<.7
    if R.random()<.85: put(0x20b,oy,ox); put(0x20c,Y*R.choice([1,1,-1]),X); 
    m=R.choice([8,8,8,7,1,2,3,4,5,6])
    put(0x103,m)
    if R.random()<.3: put(0x20e,R.randint(100,2000),R.randint(100,2000))
    if R.random()<.2: put(0x20d,R.randint(-99,99),R.randint(-99,99))
    if R.random()<.15: put(0x410,R.randint(1,5),R.randint(1,5),R.randint(1,5),R.randint(1,5))
    if R.random()<.3: put(0x201,R.randrange(65536),R.randrange(256))
    put(0x102,R.choice([1,2])); put(0x104,13)
    slots=[None]*6; saves=0
    pt=lambda:(R.randint(0,X)+ox,R.randint(0,Y)+oy)
    for _ in range(R.randint(3,25)):
        q=R.random(); free=[i for i,s in enumerate(slots) if s is None]
        if q<.18 and free: put(0x2fa,R.choice([0,0,0,1,2,3,4,5,6]),R.choice([0,1,1,X//200,X//40]),0,R.choice([0,R.randrange(65536)]),R.choice([0,R.randrange(256)])); slots[free[0]]='p'
        elif q<.36 and free: put(0x2fc,R.choice([0,0,0,1,2]),R.randrange(65536),R.randrange(256),R.randrange(7)); slots[free[0]]='b'
        elif q<.42:
            u=[i for i,s in enumerate(slots) if s]
            if u: put(0x12d,R.choice(u))
        elif q<.46:
            u=[i for i,s in enumerate(slots) if s]
            if u: i=R.choice(u); put(0x1f0,i); slots[i]=None
        elif q<.62: p=[pt() for _ in range(R.randint(2,9))]; put(0x324,len(p),*[v for a in p for v in a])
        elif q<.72:
            c=[R.randint(3,6) for _ in range(R.randint(1,4))]; put(0x538,len(c),*c,*[v for n in c for _ in range(n) for v in pt()])
        elif q<.80: p=[pt() for _ in range(R.randint(1,7))]; put(0x325,len(p),*[v for a in p for v in a])
        elif q<.86: a=pt(); put(0x214,a[1],a[0]); a=pt(); put(0x213,a[1],a[0])
        elif q<.95: a,b=pt(),pt(); put(0x41b,b[1],b[0],a[1],a[0])
        elif q<.97: put(0x1e); saves+=1
        elif saves: put(0x127,0xffff); saves-=1
    body=b''.join(struct.pack('<IH',3+len(a),f)+struct.pack('<%dH'%len(a),*a) for f,a in rec)+struct.pack('<IH',3,0)
    head=struct.pack('<HHHIHIH',1,9,0x300,9+len(body)//2,6,max(3+len(a) for f,a in rec),0)
    if R.random()<.03: body=body[:R.randrange(len(body))]
    if not place: return head+body
    box=[ox,oy,ox+X,oy+Y] if R.random()<.8 else [0,0,0,0]
    h=struct.pack('<IH4hHI',0x9AC6CDD7,0,*box,R.choice([96,1000,1440,72]),0); s=0
    for v in struct.unpack('<10H',h): s^=v
    return h+struct.pack('<H',s)+head+body

for k in range(count):
    wmf=R.random()<.7
    pic=metafile() if wmf else bitmap()
    d=bytearray(D); s=struct.pack('<I',len(pic))+pic
    for i,b in enumerate(s): d[AT+WHERE[i]]=b
    l,b,r,t=struct.unpack_from('<4i',D,END+16)
    r,t=l+2*R.randint(20,900),b+2*R.randint(20,700)
    if R.random()<.3: l,r=r,l
    if R.random()<.3: b,t=t,b
    w,h=R.randint(1,500),R.randint(1,400)
    if R.random()<.03: w=5000
    struct.pack_into('<8i',d,END,30,30,30+w,30+h,l,b,r,t)
    open(f"{out}/{'wmf' if wmf else 'bmp'}{seed}_{k:03d}.sch",'wb').write(d)
