"""Align TUM racetrack-database centerline (local metres) to OSM raceway centerline, build edges.
Pure stdlib. usage: align.py <tum.csv> <osm.xml> <out_prefix> <lat0> <lon0>"""
import sys,math,json,collections,xml.etree.ElementTree as ET
tum,osmf,out,lat0,lon0=sys.argv[1],sys.argv[2],sys.argv[3],float(sys.argv[4]),float(sys.argv[5])
R=6371008.8; kx=math.radians(1)*R*math.cos(math.radians(lat0)); ky=math.radians(1)*R
def tom(lat,lon): return ((lon-lon0)*kx,(lat-lat0)*ky)
def toll(x,y): return (lat0+y/ky, lon0+x/kx)
# OSM motor raceway ways -> densified points (exclude pit lanes, karting, motocross, disused)
r=ET.parse(osmf).getroot()
nodes={n.get('id'):tom(float(n.get('lat')),float(n.get('lon'))) for n in r.iter('node')}
tgt=[]
for w in r.iter('way'):
    t={x.get('k'):x.get('v') for x in w.findall('tag')}
    if t.get('highway')!='raceway' or t.get('sport')!='motor': continue
    if 'pit' in t.get('name','').lower() or 'boxen' in t.get('name','').lower(): continue
    p=[nodes[n.get('ref')] for n in w.findall('nd')]
    for a,b in zip(p,p[1:]):
        d=math.dist(a,b); n=max(1,int(d/2))
        for i in range(n+1): tgt.append((a[0]+(b[0]-a[0])*i/n,a[1]+(b[1]-a[1])*i/n))
G=20; grid=collections.defaultdict(list)
for p in tgt: grid[(int(p[0]//G),int(p[1]//G))].append(p)
def nn(p,rad=3):
    cx,cy=int(p[0]//G),int(p[1]//G);best=None;bd=1e18
    for i in range(-rad,rad+1):
        for j in range(-rad,rad+1):
            for q in grid.get((cx+i,cy+j),()):
                d=(p[0]-q[0])**2+(p[1]-q[1])**2
                if d<bd: bd=d;best=q
    return best,math.sqrt(bd) if best else 1e9
rows=[tuple(map(float,l.split(','))) for l in open(tum) if not l.startswith('#')]
pts=[(a,b) for a,b,_,_ in rows]
def xf(p,th,tx,ty,mir=1):
    x,y=p[0]*mir,p[1];c,s=math.cos(th),math.sin(th);return (c*x-s*y+tx,s*x+c*y+ty)
def score(th,tx,ty,mir,sub=4):
    ds=sorted(nn(xf(p,th,tx,ty,mir),rad=5)[1] for p in pts[::sub]);k=int(len(ds)*.8);return sum(ds[:k])/k
cx=sum(p[0] for p in tgt)/len(tgt);cy=sum(p[1] for p in tgt)/len(tgt)
mx=sum(p[0] for p in pts)/len(pts);my=sum(p[1] for p in pts)/len(pts)
best=None
for mir in(1,-1):
    for deg in range(0,360,4):
        th=math.radians(deg);c,s=math.cos(th),math.sin(th)
        bx0=cx-(c*mx*mir-s*my);by0=cy-(s*mx*mir+c*my)
        for dx in range(-300,301,100):
            for dy in range(-300,301,100):
                sc=score(th,bx0+dx,by0+dy,mir,12)
                if best is None or sc<best[0]: best=(sc,th,bx0+dx,by0+dy,mir)
sc,th,tx,ty,mir=best
# ICP refine (trimmed 85%, rigid)
for it in range(60):
    pr=[];qr=[]
    for p in pts:
        q,d=nn(xf(p,th,tx,ty,mir),rad=5)
        if q: pr.append((p,q,d))
    pr.sort(key=lambda z:z[2]);pr=pr[:int(len(pr)*.85)]
    A=[(p[0]*mir,p[1]) for p,q,d in pr];B=[q for p,q,d in pr]
    ax=sum(a[0] for a in A)/len(A);ay=sum(a[1] for a in A)/len(A);bx=sum(b[0] for b in B)/len(B);by=sum(b[1] for b in B)/len(B)
    sxx=sum((a[0]-ax)*(b[0]-bx)+(a[1]-ay)*(b[1]-by) for a,b in zip(A,B))
    sxy=sum((a[0]-ax)*(b[1]-by)-(a[1]-ay)*(b[0]-bx) for a,b in zip(A,B))
    th=math.atan2(sxy,sxx);c,s=math.cos(th),math.sin(th)
    tx=bx-(c*ax-s*ay);ty=by-(s*ax+c*ay)
ds=sorted(nn(xf(p,th,tx,ty,mir),rad=8)[1] for p in pts)
n=len(ds);pct=lambda f:ds[min(n-1,int(n*f))]
print(f"{out}: mirror={mir} rot={math.degrees(th):.1f}deg  dist TUM->OSM centerline: median {pct(.5):.1f} m, p75 {pct(.75):.1f}, p90 {pct(.9):.1f}, p95 {pct(.95):.1f}, max {ds[-1]:.1f}; share within 3m {sum(d<=3 for d in ds)/n:.0%}, within 6m {sum(d<=6 for d in ds)/n:.0%}")
# edges: normal to heading. TUM: w_tr_right/left relative to travel direction
L=[];Rr=[];C=[]
m=len(rows)
for i,(x,y,wr,wl) in enumerate(rows):
    x0,y0=rows[i-1][:2];x1,y1=rows[(i+1)%m][:2]
    hx,hy=x1-x0,y1-y0;h=math.hypot(hx,hy);hx/=h;hy/=h
    lx,ly=-hy,hx   # left normal
    L.append((x+lx*wl,y+ly*wl));Rr.append((x-lx*wr,y-ly*wr));C.append((x,y))
def ll(seq):
    o=[]
    for p in seq:
        X,Y=xf((p[0],p[1]),th,tx,ty,mir);la,lo=toll(X,Y);o.append([round(lo,7),round(la,7)])
    return o
def closed(l): return l+[l[0]]
feat=lambda n,c:{"type":"Feature","properties":{"name":n},"geometry":{"type":"LineString","coordinates":closed(c)}}
json.dump({"type":"FeatureCollection","features":[feat("left_edge",ll(L)),feat("right_edge",ll(Rr)),feat("centerline",ll(C))]},open(out+'-edges.geojson','w'))
# SVG preview
S=[xf(p,th,tx,ty,mir) for p in C];allp=tgt+S
x0=min(p[0] for p in allp);x1=max(p[0] for p in allp);y0=min(p[1] for p in allp);y1=max(p[1] for p in allp)
sc=1100/(x1-x0);H=int((y1-y0)*sc)+20
f=lambda p:f"{(p[0]-x0)*sc+10:.1f},{(y1-p[1])*sc+10:.1f}"
def poly(seq,col,wd): return f'<polyline fill="none" stroke="{col}" stroke-width="{wd}" points="'+' '.join(f(xf(p,th,tx,ty,mir)) for p in seq+[seq[0]])+'"/>'
svg=[f'<svg xmlns="http://www.w3.org/2000/svg" width="1120" height="{H}"><rect width="100%" height="100%" fill="white"/>']
svg+=[f'<circle cx="{f(p).split(",")[0]}" cy="{f(p).split(",")[1]}" r="1.2" fill="red"/>' for p in tgt]
svg+=[poly(L,'blue',1),poly(Rr,'green',1)]
svg.append('</svg>');open(out+'-preview.svg','w').write('\n'.join(svg))
