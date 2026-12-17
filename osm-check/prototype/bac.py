import sys,json,math
geo,edges,lat0=sys.argv[1],sys.argv[2],float(sys.argv[3])
kx=111194.9*math.cos(math.radians(lat0));ky=111194.9
def line(f,name=None):
    for ft in json.load(open(f))['features']:
        if name is None or ft['properties'].get('name')==name: return [(x*kx,y*ky) for x,y in ft['geometry']['coordinates']]
b=line(geo);c=line(edges,'centerline')
def dens(p):
    o=[]
    for a,bb in zip(p,p[1:]):
        n=max(1,int(math.dist(a,bb)/2));o+=[(a[0]+(bb[0]-a[0])*i/n,a[1]+(bb[1]-a[1])*i/n) for i in range(n)]
    return o
bd=dens(b);ds=sorted(min(math.dist(p,q) for q in bd) for p in c[::2])
n=len(ds);L=sum(math.dist(b[i],b[i+1]) for i in range(len(b)-1))
print(f"bacinger pts={len(b)} len={L:.0f} m; TUM-aligned centerline -> bacinger: median {ds[n//2]:.1f} m p90 {ds[int(n*.9)]:.1f} max {ds[-1]:.1f}")
