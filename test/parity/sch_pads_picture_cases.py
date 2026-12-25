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

def packed(w,h,deep,n):
    "Lines of a run-length bitmap: runs, plain pieces, jumps, early line ends and an early end."
    out=bytearray(); v=lambda: R.randrange(n) if deep==8 else R.randrange(n)<<4|R.randrange(n)
    y=0
    while y<h:
        x=0
        while x<w:
            q=R.random()
            if q<.55: c=R.randint(1,min(255,w-x+(3 if R.random()<.1 else 0))); out+=bytes([c,v()]); x+=c
            elif q<.9 and w-x>=3:
                c=R.randint(3,min(255,w-x)); z=bytes(v() for _ in range(c if deep==8 else (c+1)//2)); out+=bytes([0,c])+z+bytes(len(z)%2); x+=c
            elif q<.93 and y+3<h: a,b=R.randint(0,w-x),R.randint(0,2); out+=bytes([0,2,a,b]); x+=a; y+=b
            elif q<.95 and x: break
            elif q<.955: return bytes(out)+b'\0\1'
        out+=b'\0\0'; y+=1
    return bytes(out)+b'\0\1'

def bitmap():
    if R.random()<.4: return small_bitmap()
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

def small_bitmap():
    "A run-length bitmap, or one with colour masks."
    w,h=R.randint(1,90),R.randint(1,70); res=R.choice([0,2834,3937]); up=h if R.random()<.8 else -h
    if R.random()<.5:
        deep=R.choice([4,8]); n=R.choice([0,R.randint(2,1<<deep)]); m=n or 1<<deep
        cols=b''.join(bytes([R.randrange(256) for _ in range(3)]+[0]) for _ in range(m)); d=packed(w,h,deep,m); f=54+len(cols)
        return b'BM'+struct.pack('<IHHI',f+len(d),0,0,f)+struct.pack('<IiiHHIIiiII',40,w,up,1,deep,1 if deep==8 else 2,len(d),res,res,n,0)+cols+d
    deep=R.choice([16,32]); a=0
    if deep==16: r,g,b=R.choice([(0xf800,0x7e0,0x1f),(0x7c00,0x3e0,0x1f),(0x1f,0x7e0,0xf800),(0xf00,0xf0,0xf)])
    else: r,g,b=R.choice([(0xff0000,0xff00,0xff),(0xff,0xff00,0xff0000),(0xff000000,0xff0000,0xff00),(0x3ff00000,0xffc00,0x3ff)]); a=R.choice([0,0xff000000&~(r|g|b)])
    head=R.choice([56,108,124]) # after a head of 40 KiCad's last pixels are random memory
    line=(w*deep+31)//32*4
    d=bytearray(line*h)
    for i in range(len(d)): d[i]=R.randrange(256) if R.random()<.4 else d[i-1]
    more=struct.pack('<4I',r,g,b,a)+bytes(max(0,head-56)); f=54+len(more)
    return b'BM'+struct.pack('<IHHI',f+len(d),0,0,f)+struct.pack('<IiiHHIIiiII',head,w,up,1,deep,3,len(d),res,res,0,0)+more+bytes(d)

LETTERS=[*range(32,127)]*3+[196,228,223,181,9]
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
    slots=[None]*6; saves=0; texts=R.random()<.6
    pt=lambda:(R.randint(0,X)+ox,R.randint(0,Y)+oy)
    def dib():
        deep=R.choice([1,4,8,16,24,24,32]); w,h=R.randint(1,20),R.randint(1,16)
        if R.random()<.25:
            deep=R.choice([4,8]); n=R.randint(1,1<<deep); d=packed(w,h,deep,n)
            if R.random()<.8: d=d[:-4]+b'\0\1'  # with an end of its last line libwmf takes it for broken
            b=struct.pack('<IiiHHIIiiII',40,w,h,1,deep,1 if deep==8 else 2,len(d),0,0,n,0)+b''.join(bytes([R.randrange(256),R.randrange(256),R.randrange(256),0]) for _ in range(n))+d
            return w,h,struct.unpack('<%dH'%(len(b)//2),b)
        n=R.randint(1,1<<deep) if deep<=8 and R.random()<.8 else 0
        rows=bytearray(((w*deep+31)//32*4)*h)
        for i in range(len(rows)): rows[i]=R.randrange(256) if R.random()<.4 else rows[i-1]
        b=struct.pack('<IiiHHIIiiII',40,w,h if R.random()<.8 else -h,1,deep,0,len(rows),0,0,n,0)+b''.join(bytes([R.randrange(256),R.randrange(256),R.randrange(256),0]) for _ in range(n))+bytes(rows)
        return w,h,struct.unpack('<%dH'%(len(b)//2),b)
    for _ in range(R.randint(3,25)):
        q=R.random(); free=[i for i,s in enumerate(slots) if s is None]
        if texts and R.random()<.5:
            k=R.random(); a=pt(); t=bytes(R.choice(LETTERS) for _ in range(R.randint(1,R.choice([1,6,24])))); z=t+bytes(len(t)%2); t2=struct.unpack('<%dH'%(len(z)//2),z)
            if k<.35 and free:
                name=R.choice(['Arial','Times New Roman','Courier New','Symbol','Helvetica','Calibri','Verdana','MS Sans Serif','System','Wingdings','Terminal','Arial Narrow']).encode()+b'\0'; name+=bytes(len(name)%2)
                put(0x2fb,R.choice([1,-1,-1])*max(1,R.randint(Y//60,Y//8)),R.choice([0,0,0,R.randint(1,X//12)]),*[R.choice([0,0,0,900,1800,2700,450,R.randint(-3600,3600)])]*2,R.choice([400,400,700,0]),R.choice([0,0,1]),0,0,*struct.unpack('<%dH'%(len(name)//2),name)); slots[free[0]]='f'
            elif k<.42: put(0x209,R.randrange(65536),R.randrange(256))
            elif k<.47: put(0x201,R.randrange(65536),R.randrange(256))
            elif k<.52: put(0x102,R.choice([1,2]))
            elif k<.60: put(0x12e,R.choice([0,24,8,6,2,30,1,25,0]))
            elif k<.78: put(0x521,len(t),*t2,a[1],a[0])
            else:
                f=R.choice([0,0,2,4,6]); b=pt()
                put(0xa32,a[1],a[0],len(t),f,*([*a,*b] if f else []),*t2,*([R.randint(0,X//15) for _ in t] if R.random()<.5 else []))
            continue
        if R.random()<.4:
            a,b=pt(),pt(); k=R.randrange(9); size=(R.choice([1,1,1,-1])*R.randint(0,X//2),R.choice([1,1,1,-1])*R.randint(0,Y//2)); rop=R.choice([(0x20,0xcc),(0x29,0xaa),(0x42,0),(0x62,0xff),(0x21,0xf0)])
            if k==0: c,d=R.choice([(pt(),pt()),(a,a)]); put(R.choice([0x817,0x81a,0x830]),d[1],d[0],c[1],c[0],b[1],b[0],a[1],a[0])
            elif k==1: put(0x418,b[1],b[0],a[1],a[0])
            elif k==2: put(0x61c,R.randint(0,Y//9),R.randint(0,X//9),b[1],b[0],a[1],a[0])
            elif k==3: put(0x41f,R.randrange(65536),R.randrange(256),a[1],a[0])
            elif k==4: put(*R.choice([(0x61d,*rop,size[1],size[0],a[1],a[0]),(0x940,*rop,0,0,0,size[1],size[0],a[1],a[0])]))
            elif k==5: put(R.choice([0x416,0x416,0x415]),b[1],b[0],a[1],a[0])
            elif k==6 and R.random()<.4: put(0x220,R.randint(-Y//9,Y//9),R.randint(-X//9,X//9))
            elif k==7 and free and R.random()<.5: put(0x142,3,0,*dib()[2]); slots[free[0]]='b'
            else:
                w,h,b=dib(); m=(R.randint(0,w),R.randint(0,h),R.randint(1,w+3),R.randint(1,h+3)) if R.random()<.5 else (0,0,w,h)
                put(*R.choice([(0xf43,*rop,0,m[3],m[2],m[1],m[0],size[1],size[0],a[1],a[0]),(0xb41,*rop,m[3],m[2],m[1],m[0],size[1],size[0],a[1],a[0]),(0x940,*rop,m[1],m[0],size[1],size[0],a[1],a[0]),(0xd33,0,h,0,m[1],m[0],size[1],size[0],a[1],a[0])]),*b)
            continue
        if R.random()<.35:
            rgn=[i for i,z in enumerate(slots) if z=='r']; brush=[i for i,z in enumerate(slots) if z=='b']; k=R.randrange(8); a=pt()
            if k<2 and free:
                bands=[]; y=R.randint(0,Y//2)+oy
                for _ in range(R.randint(0,4)):
                    x=R.randint(0,X//3)+ox; row=[]
                    for _ in range(R.randint(0,4)): x2=x+R.randint(0,X//4); row+=[x,x2]; x=x2+R.randint(-X//20,X//8)
                    y2=y+R.randint(0,Y//4); bands+=[len(row),y,y2]+(row if R.random()<.8 or not bands else (bands[3:3+len(row)] if bands[0]==len(row) else row))+[len(row)]; y=y2+R.choice([0,0,R.randint(-Y//20,Y//10)])
                n=0; i=0
                while i<len(bands): i+=bands[i]+4; n+=1
                put(0x6ff,0,6,0x1f6,0,0,n,0,0,0,0,0,*bands); slots[free[0]]='r'
            elif k==2 and rgn: put(0x12c,R.choice(rgn))
            elif k<5 and rgn: put(R.choice([0x12a,0x12b]),R.choice(rgn))
            elif k==5 and rgn and brush: put(0x228,R.choice(rgn),R.choice(brush))
            elif k==6 and rgn and brush: put(0x429,R.choice(rgn),R.choice(brush),R.randint(0,Y//20),R.randint(0,X//20))
            elif k==7: c=(R.randrange(65536),R.randrange(256)); put(*R.choice([(0x419,0,*c,a[1],a[0]),(0x548,1,*c,a[1],a[0]),(0x548,1,*c,a[1],a[0]),(0x548,0,*c,a[1],a[0])]))
            continue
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
