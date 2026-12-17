"""A look at the result: track surface between the edges, kerbs, laps on top. One local HTML page.

usage: python3 -I spike/view.py <name> <imagery source|none> <zoom> <S,W,N,E> [lap.json ...] [--layout "<OSM relation>"]
  the first lap is the guide and must fit inside the edges; the others are only drawn (a fair test)
  no laps: the guide is OSM's (a layout relation, or the longest raceway loop)
  source none: no free imagery there, a default width (measure.DEFAULT_W) around the guide
  writes out/<name>.html (+ out/<name>-aerial.jpg, the check underlay). Open it in a browser.
  The laps hold the user's name: only their positions go into the page, and out/ is git ignored.
"""
import sys, os, json, math, glob
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import numpy as np
from PIL import Image
from measure import measure, default_width, DEFAULT_W
from osm_layout import layout_guide
from from_lap import guide_from_lap
from kerbs import kerbs, edge_confidence
from common import CACHE, lonlat_to_px

CREDIT = {'basemap': 'Datenquelle: basemap.at', 'ign': 'IGN Géoplateforme', 'pnoa': 'PNOA CC BY 4.0 scne.es',
          'pdok': 'PDOK Luchtfoto CC-BY', 'nys': 'NYS ITS Geospatial Services', 'gsi': '地理院タイル', 'rlp': '©GeoBasis-DE / LVermGeoRP, dl-de/by-2-0',
          'bw': 'LGL-BW, dl-de/by-2-0', 'sn': 'GeoSN, dl-de/by-2-0', 'nrw': 'Geobasis NRW',
          'wal': 'Source : Service public de Wallonie (SPW) - Orthophotos - Vues aériennes les plus récentes, CC BY 4.0'}


def runs(mask):
    """index runs where mask is True, as lists of indices (wrapping around the lap)"""
    n = len(mask)
    if mask.all(): return [list(range(n)) + [0]]
    start = int(np.argmin(mask)); out = []; cur = []
    for t in range(start, start + n + 1):
        i = t % n
        if mask[i]: cur.append(i)
        elif cur: out.append(cur); cur = []
    if cur: out.append(cur)
    return out


def aerial(res, name, margin=40):
    """the cached tiles around the track as one picture, half size, and where it sits in meters"""
    prof = res['prof']; z = prof.z; src = res['src']
    pts = np.vstack([res['left'], res['right']])
    PX, PY = prof.px(pts[:, 0], pts[:, 1]); mpp = 156543.03 * math.cos(math.radians(prof.f.lat0)) / 2 ** z
    pad = margin / mpp
    x0, x1 = int((PX.min() - pad) // 256), int((PX.max() + pad) // 256)
    y0, y1 = int((PY.min() - pad) // 256), int((PY.max() + pad) // 256)
    mos = Image.new('RGB', ((x1 - x0 + 1) * 128, (y1 - y0 + 1) * 128), (21, 23, 27))
    for f in glob.glob(os.path.join(CACHE, f'{src}-{z}-*.jpg')):
        _, _, tx, ty = os.path.basename(f)[:-4].split('-')
        tx, ty = int(tx), int(ty)
        if x0 <= tx <= x1 and y0 <= ty <= y1:
            mos.paste(Image.open(f).convert('RGB').resize((128, 128)), ((tx - x0) * 128, (ty - y0) * 128))
    mos.save(f'out/{name}-aerial.jpg', quality=80)
    n = 2 ** z * 256
    def to_m(X, Y):
        lon = X / n * 360 - 180; lat = math.degrees(math.atan(math.sinh(math.pi * (1 - 2 * Y / n))))
        x, y = prof.f.to_m(lat, lon); return float(x), float(y)
    ax, ay = to_m(x0 * 256, y0 * 256); bx, by = to_m((x1 + 1) * 256, (y1 + 1) * 256)
    return dict(file=f'{name}-aerial.jpg', x=ax, y=by, w=bx - ax, h=ay - by)


def main():
    name, src, z, bbox = sys.argv[1], sys.argv[2], int(sys.argv[3]), tuple(map(float, sys.argv[4].split(',')))
    rest = sys.argv[5:]; layout = None
    if '--layout' in rest: i = rest.index('--layout'); layout = rest[i + 1]; rest = rest[:i] + rest[i + 2:]
    laps = rest
    os.makedirs('out', exist_ok=True)
    if laps:
        d0 = json.load(open(laps[0])); first = np.stack([d0['position']['lat'], d0['position']['lon']], 1)[::3]
        guide, constrain = guide_from_lap(laps[0], bbox), [first]   # the first lap must fit inside
    else:
        guide, constrain = layout_guide(bbox, layout), None
    if src == 'none':
        res = default_width(guide); n = len(res['wl']); z0 = np.zeros(n)
        kl = kr = (z0, z0); cl = cr = np.zeros(n, bool)
    else:
        res = measure(guide, src, z, laps=constrain)
        kl, kr = kerbs(res); cl, cr = edge_confidence(res)
    prof = res['prof']; N = prof.N
    kon = lambda k: (k[1] - k[0]) > 0
    print(f'  kerbs: left {np.mean(kon(kl)):.0%} of the lap, right {np.mean(kon(kr)):.0%}; '
          f'edges with a line found: left {cl.mean():.0%}, right {cr.mean():.0%}')
    r2 = lambda A: np.round(A, 2).tolist()
    kerb_paths = []
    for (ki, ko), E, sign in ((kl, res['left'], 1), (kr, res['right'], -1)):
        for run in runs(ko - ki > 0):
            w = float(np.median((ko - ki)[run])); mid = (ki + ko)[run] / 2
            P = E[run] + N[run] * sign * mid[:, None]
            kerb_paths.append(dict(w=round(w, 2), p=r2(P)))
    low = []
    for E, conf in ((res['left'], cl), (res['right'], cr)):
        for run in runs(~conf):
            idx = [run[0] - 1] + run + [(run[-1] + 1) % len(conf)]
            low.append(r2(E[[i % len(conf) for i in idx]]))
    lap_lines = []
    for lp in laps:
        d = json.load(open(lp))
        lat = np.array(d['position']['lat'])[::6]; lon = np.array(d['position']['lon'])[::6]
        x, y = prof.f.to_m(lat, lon)
        lap_lines.append(dict(name=f"lap {d['label'].split('lap')[-1].strip()}, {d['lap']['lap_time']:.3f} s", p=r2(np.stack([x, y], 1))))
    data = dict(name=name, left=r2(res['left']), right=r2(res['right']), kerbs=kerb_paths, low=low, laps=lap_lines,
                aerial=aerial(res, name) if src != 'none' else None,
                credit=CREDIT.get(src, src) if src != 'none' else f'no free aerial imagery here: a default {DEFAULT_W:.0f} m width around the OSM line, not measured',
                stats=dict(width=round(float(np.median(res['wl'] + res['wr'])), 1),
                           kerbs=round(float(np.mean(kon(kl) | kon(kr))) * 100),
                           conf=round(float(np.mean(cl & cr)) * 100)))
    html = PAGE.replace('/*DATA*/', json.dumps(data))
    open(f'out/{name}.html', 'w').write(html)
    print(f'  wrote out/{name}.html')


PAGE = r'''<!DOCTYPE html>
<html><head><meta charset="utf-8"><title>track edges prototype</title>
<style>
:root{--bg:#15171b;--panel:#1e2127;--line:#2f343c;--text:#e6e8eb;--muted:#8a919c;--target:#3b82f6;--comp:#e5484d}
html,body{margin:0;height:100%;background:var(--bg);color:var(--text);font:14px -apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif}
#bar{position:absolute;top:12px;left:12px;background:var(--panel);border:1px solid var(--line);border-radius:6px;padding:10px 12px;z-index:2;max-width:300px}
#bar h1{font-size:15px;margin:0 0 6px}#bar .s{color:var(--muted);font-size:12px;margin-bottom:8px}
#bar label{display:block;margin:3px 0;cursor:pointer}#bar .k{display:inline-block;width:18px;height:4px;vertical-align:middle;margin-right:6px}
#credit{position:absolute;right:10px;bottom:8px;color:var(--muted);font-size:11px;z-index:2}
#hint{position:absolute;left:12px;bottom:8px;color:var(--muted);font-size:11px;z-index:2}
svg{width:100%;height:100%;display:block;cursor:grab}svg.drag{cursor:grabbing}
.surface{fill:#3a3f47;fill-rule:evenodd;stroke:none}
.edge{fill:none;stroke:#e6e8eb;stroke-width:1.2;vector-effect:non-scaling-stroke;stroke-linejoin:round}
.kerbW{fill:none;stroke:#f2f2f2;stroke-linejoin:round}
.kerbR{fill:none;stroke:#d2343b;stroke-dasharray:1 1;stroke-linejoin:round}
.low{fill:none;stroke:#e3b341;stroke-width:4;vector-effect:non-scaling-stroke;stroke-linejoin:round;opacity:.9}
.lap{fill:none;stroke-width:1.6;vector-effect:non-scaling-stroke;stroke-linejoin:round}
</style></head><body>
<div id="bar"><h1></h1><div class="s"></div>
<label><input type="checkbox" id="cKerbs" checked> <span class="k" style="background:repeating-linear-gradient(90deg,#d2343b 0 4px,#f2f2f2 4px 8px)"></span>kerbs</label>
<label><input type="checkbox" id="cEdges" checked> <span class="k" style="background:#e6e8eb"></span>edges</label>
<label><input type="checkbox" id="cLaps" checked> laps</label><div id="lapList" style="margin-left:22px"></div>
<label><input type="checkbox" id="cDev"> <span class="k" style="background:#e3b341"></span>dev: low confidence</label>
<label><input type="checkbox" id="cAerial"> aerial photo (check only)</label>
<label><input type="range" id="op" min="0" max="100" value="60" style="width:120px;margin-left:22px"> photo opacity</label>
<button id="fit" style="margin-top:6px">fit</button></div>
<svg id="svg"><g id="world"></g></svg>
<div id="hint">scroll to zoom, drag to move</div><div id="credit"></div>
<script>
const D=/*DATA*/;
const NS='http://www.w3.org/2000/svg',svg=document.getElementById('svg'),world=document.getElementById('world');
document.querySelector('#bar h1').textContent=D.name;
document.querySelector('#bar .s').textContent=`median width ${D.stats.width} m · kerbs on ${D.stats.kerbs}% of the lap · a line found at both edges on ${D.stats.conf}%`;
document.getElementById('credit').textContent=(D.aerial?`edges, kerbs measured from aerial imagery: ${D.credit}`:D.credit)+' · © OpenStreetMap contributors';
if(!D.aerial){for(const id of ['cAerial','op'])document.getElementById(id).parentElement.style.display='none'}
if(!D.laps.length)document.getElementById('cLaps').parentElement.style.display='none';
const el=(t,a,p)=>{const e=document.createElementNS(NS,t);for(const k in a)e.setAttribute(k,a[k]);(p||world).appendChild(e);return e};
const pts=P=>P.map(p=>p[0]+','+(-p[1])).join(' ');
const path=(P,close)=>'M'+P.map(p=>p[0]+' '+(-p[1])).join('L')+(close?'Z':'');
const gA=el('g',{id:'gA'}),gS=el('g',{}),gK=el('g',{id:'gK'}),gE=el('g',{id:'gE'}),gLow=el('g',{id:'gLow'}),gL=el('g',{id:'gL'});
const A=D.aerial||{file:'',x:0,y:0,w:0,h:0};
const img=el('image',{href:A.file,x:A.x,y:-(A.y+A.h),width:A.w,height:A.h,preserveAspectRatio:'none',opacity:.6},gA);
el('path',{class:'surface',d:path(D.left,true)+path(D.right,true)},gS);
for(const k of D.kerbs){el('polyline',{class:'kerbW',points:pts(k.p),'stroke-width':k.w},gK);el('polyline',{class:'kerbR',points:pts(k.p),'stroke-width':k.w},gK)}
el('polygon',{class:'edge',points:pts(D.left)},gE);el('polygon',{class:'edge',points:pts(D.right)},gE);
for(const l of D.low)el('polyline',{class:'low',points:pts(l)},gLow);
const cols=['#3b82f6','#e5484d','#3fb950','#e3b341'];
D.laps.forEach((l,i)=>{const pl=el('polyline',{class:'lap',points:pts(l.p),stroke:cols[i%4],'stroke-dasharray':i==1?'5 4':''},gL);
  const lab=document.createElement('label');lab.innerHTML=`<input type="checkbox" checked> <span class="k" style="background:${cols[i%4]}"></span>${l.name}`;
  lab.querySelector('input').onchange=e=>pl.style.display=e.target.checked?'':'none';document.getElementById('lapList').appendChild(lab)});
const tog=(id,g)=>{const c=document.getElementById(id);const f=()=>g.style.display=c.checked?'':'none';c.onchange=f;f()};
tog('cKerbs',gK);tog('cEdges',gE);tog('cLaps',gL);tog('cDev',gLow);tog('cAerial',gA);
{const c=document.getElementById('cAerial'),f0=c.onchange;c.onchange=()=>{f0();gS.style.opacity=c.checked?.25:1};c.onchange()}
document.getElementById('op').oninput=e=>img.setAttribute('opacity',e.target.value/100);
// view: viewBox in meters
const all=D.left.concat(D.right);let vb;
function fit(){const xs=all.map(p=>p[0]),ys=all.map(p=>-p[1]);const x0=Math.min(...xs),x1=Math.max(...xs),y0=Math.min(...ys),y1=Math.max(...ys);
  const P=330,W=svg.clientWidth-P,r=W/svg.clientHeight,w=Math.max(x1-x0,(y1-y0)*r)*1.08,h=w/r,mpp=w/W;vb=[(x0+x1)/2-w/2-P*mpp,(y0+y1)/2-h/2,w+P*mpp,h];set()}
function set(){svg.setAttribute('viewBox',vb.join(' '))}
document.getElementById('fit').onclick=fit;fit();
// #v=x,y,w (meters, y north) zooms there; &aerial=1 &dev=1 tick those boxes
const H=new URLSearchParams(location.hash.slice(1));
if(H.get('v')){const [x,y,w]=H.get('v').split(',').map(Number),h=w*svg.clientHeight/svg.clientWidth;vb=[x-w/2,-y-h/2,w,h];set()}
for(const [k,id] of [['aerial','cAerial'],['dev','cDev']])if(H.get(k)){const c=document.getElementById(id);c.checked=true;c.onchange()}
svg.addEventListener('wheel',e=>{e.preventDefault();const r=svg.getBoundingClientRect(),fx=(e.clientX-r.left)/r.width,fy=(e.clientY-r.top)/r.height;
  const k=Math.exp(e.deltaY*0.0015),mx=vb[0]+fx*vb[2],my=vb[1]+fy*vb[3];vb=[mx-fx*vb[2]*k,my-fy*vb[3]*k,vb[2]*k,vb[3]*k];set()},{passive:false});
let drag=null;svg.onmousedown=e=>{drag=[e.clientX,e.clientY,vb[0],vb[1]];svg.classList.add('drag')};
window.onmouseup=()=>{drag=null;svg.classList.remove('drag')};
window.onmousemove=e=>{if(!drag)return;const r=svg.getBoundingClientRect();vb[0]=drag[2]-(e.clientX-drag[0])*vb[2]/r.width;vb[1]=drag[3]-(e.clientY-drag[1])*vb[3]/r.height;set()};
</script></body></html>'''

if __name__ == '__main__':
    main()
