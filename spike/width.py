"""Spike: track width from aerial imagery along an OSM circuit layout, no person in the loop.

usage: python3 spike/width.py <S,W,N,E bbox> "<OSM layout relation name>" <imagery source> [zoom] [out prefix]
  e.g. python3 spike/width.py 43.243,5.770,43.262,5.810 "Circuit Paul Ricard Piste GP" ign 18 out/paul-ricard

Method (md-notes/paul-ricard.md):
  1. OSM layout relation from Overpass (dresel.systems), its ways chained into one loop = rough centerline
  2. aerial tiles along the loop, cached in cache/ (each tile fetched once, 4 threads at most)
  3. every 5 m, a 60 m profile across the track. Pixel = asphalt when close to the asphalt colour
     learned from the pixels on the centerline, per 300 m window
  4. per side, the edge path that best splits asphalt / not asphalt, smooth along the lap (dynamic programming)
  5. the track's own width learned from the stretches with a sharp edge, total width capped at that + 3 m
Pure Python + numpy + Pillow. Sources and their rules: md-notes/sources.md
"""
import sys, math, os, json, time, urllib.request, urllib.parse, concurrent.futures as cf
import xml.etree.ElementTree as ET
import numpy as np
from PIL import Image, ImageDraw

UA = {'User-Agent': 'track-edges/0.1'}
OVERPASS = ['https://ovp.dresel.systems/api/interpreter', 'https://overpass.private.coffee/api/interpreter']
# web mercator XYZ / WMTS (PM tile matrix) sources with an open licence, see md-notes/sources.md
SOURCES = {
    'ign': 'https://data.geopf.fr/wmts?SERVICE=WMTS&REQUEST=GetTile&VERSION=1.0.0&LAYER=ORTHOIMAGERY.ORTHOPHOTOS'
           '&STYLE=normal&TILEMATRIXSET=PM&TILEMATRIX={z}&TILEROW={y}&TILECOL={x}&FORMAT=image/jpeg',
    'pnoa': 'https://www.ign.es/wmts/pnoa-ma?SERVICE=WMTS&REQUEST=GetTile&VERSION=1.0.0&LAYER=OI.OrthoimageCoverage'
            '&STYLE=default&TILEMATRIXSET=GoogleMapsCompatible&TILEMATRIX={z}&TILEROW={y}&TILECOL={x}&FORMAT=image/jpeg',
    'gsi': 'https://cyberjapandata.gsi.go.jp/xyz/seamlessphoto/{z}/{x}/{y}.jpg',
    'usgs': 'https://basemap.nationalmap.gov/arcgis/rest/services/USGSImageryOnly/MapServer/tile/{z}/{y}/{x}',
}
STEP = 5.0      # m between profiles
HALF = 30.0     # m each side of the centerline
DS = 0.25       # m between samples on a profile
LAM = 4.0       # DP penalty per 0.25 m of edge change between profiles
CAP = 3.0       # m above the learned width allowed


def overpass(bbox):
    s, w, n, e = bbox
    q = (f'[out:xml][timeout:60];(way["highway"="raceway"]({s},{w},{n},{e});'
         f'relation["highway"="raceway"]({s},{w},{n},{e}););(._;>;);out body;')
    os.makedirs('cache', exist_ok=True)
    f = f'cache/osm-{s}-{w}-{n}-{e}.xml'
    if os.path.exists(f): return f
    for url in OVERPASS:
        try:
            req = urllib.request.Request(url, data=urllib.parse.urlencode({'data': q}).encode(), headers=UA)
            body = urllib.request.urlopen(req, timeout=90).read()
            if body.lstrip().startswith(b'<?xml') and b'<osm' in body[:500]:
                open(f, 'wb').write(body); return f
            print(f'{url}: not OSM data, next server')
        except Exception as ex:
            print(f'{url}: {ex}, next server')
    sys.exit('no Overpass server answered')


def layout_loop(osmf, relname):
    r = ET.parse(osmf).getroot()
    nodes = {n.get('id'): (float(n.get('lat')), float(n.get('lon'))) for n in r.iter('node')}
    ways = {w.get('id'): [n.get('ref') for n in w.findall('nd')] for w in r.iter('way')}
    rels = {next((t.get('v') for t in x.findall('tag') if t.get('k') == 'name'), None): x for x in r.iter('relation')}
    if relname not in rels: sys.exit(f'no relation {relname!r}; found {sorted(k for k in rels if k)}')
    mem = [ways[m.get('ref')] for m in rels[relname].findall('member') if m.get('type') == 'way' and m.get('ref') in ways]
    chain = list(mem[0]); left = mem[1:]
    while left:
        for i, w in enumerate(left):
            if w[0] == chain[-1]: chain += w[1:]; break
            if w[-1] == chain[-1]: chain += w[::-1][1:]; break
        else:
            print(f'chain broke, {len(left)} ways left'); break
        left.pop(i)
    return [nodes[n] for n in chain]


def main():
    bbox = tuple(map(float, sys.argv[1].split(','))); relname = sys.argv[2]; src = sys.argv[3]
    Z = int(sys.argv[4]) if len(sys.argv) > 4 else 18
    out = sys.argv[5] if len(sys.argv) > 5 else f'out/{src}'
    os.makedirs(os.path.dirname(out) or '.', exist_ok=True)
    T0 = time.time()
    ll = layout_loop(overpass(bbox), relname)
    t_osm = time.time() - T0
    lat0, lon0 = ll[0]; ky = 111195.0; kx = ky * math.cos(math.radians(lat0))
    P = np.array([((lo - lon0) * kx, (la - lat0) * ky) for la, lo in ll])
    s = np.concatenate([[0], np.cumsum(np.hypot(*np.diff(P, axis=0).T))]); L = s[-1]
    print(f'OSM: loop {L:.0f} m, gap at the end {np.hypot(*(P[-1] - P[0])):.1f} m, {t_osm:.1f} s')

    ss = np.arange(0, L, STEP)
    def at(d):
        d = d % L; return np.stack([np.interp(d, s, P[:, 0]), np.interp(d, s, P[:, 1])], 1)
    C = at(ss); H = at(ss + 15) - at(ss - 15); H /= np.hypot(*H.T)[:, None]
    N = np.stack([-H[:, 1], H[:, 0]], 1)  # left normal

    def to_px(x, y):
        lat = lat0 + y / ky; lon = lon0 + x / kx; n = 2 ** Z * 256
        return (lon + 180) / 360 * n, (1 - np.arcsinh(np.tan(np.radians(lat))) / np.pi) / 2 * n

    offs = np.arange(-HALF, HALF + DS, DS)
    PX, PY = to_px(C[:, None, 0] + N[:, None, 0] * offs[None], C[:, None, 1] + N[:, None, 1] * offs[None])
    tiles = sorted(set(zip((PX // 256).astype(int).ravel(), (PY // 256).astype(int).ravel())))

    def fetch(x, y):
        f = f'cache/{src}-{Z}-{x}-{y}.jpg'
        if not os.path.exists(f):
            req = urllib.request.Request(SOURCES[src].format(z=Z, x=x, y=y), headers=UA)
            open(f, 'wb').write(urllib.request.urlopen(req, timeout=30).read())
        return (x, y), np.asarray(Image.open(f).convert('RGB'), dtype=np.float32) / 255
    t1 = time.time()
    with cf.ThreadPoolExecutor(4) as ex:
        img = dict(ex.map(lambda t: fetch(*t), tiles))
    t_img = time.time() - t1
    print(f'imagery: {len(tiles)} tiles from {src}, {t_img:.1f} s')

    t2 = time.time()
    rgb = np.zeros(PX.shape + (3,), np.float32)
    tx = (PX // 256).astype(int); ty = (PY // 256).astype(int)
    ix = np.clip((PX % 256).astype(int), 0, 255); iy = np.clip((PY % 256).astype(int), 0, 255)
    for (x, y), a in img.items():
        m = (tx == x) & (ty == y); rgb[m] = a[iy[m], ix[m]]

    track = classify(rgb, offs)
    W, conf = edges(track, offs)
    print(f'measure: {time.time() - t2:.1f} s')

    wl, wr = W[:, 0], W[:, 1]; tot = wl + wr
    print(f'width: p10 {np.percentile(tot, 10):.1f}  median {np.median(tot):.1f}  p90 {np.percentile(tot, 90):.1f} m')
    print(f'confident (sharp edge both sides): {conf.mean():.0%}')
    print(f'OSM centerline off the measured center: median {np.median(np.abs(wl - wr) / 2):.1f} m')
    print(f'total {time.time() - T0:.1f} s')
    LE = C + N * wl[:, None]; RE = C - N * wr[:, None]; CE = (LE + RE) / 2
    toll = lambda A: [[round(lon0 + x / kx, 7), round(lat0 + y / ky, 7)] for x, y in A]
    json.dump({'source': src, 'zoom': Z, 'step_m': STEP, 'left_m': wl.round(2).tolist(), 'right_m': wr.round(2).tolist(),
               'confident': conf.tolist(), 'left': toll(LE), 'right': toll(RE), 'center': toll(CE)},
              open(out + '-edges.json', 'w'))

    # overlays at 8 spots: yellow left edge, green right edge, magenta OSM centerline
    for frac in (0.1, 0.2, 0.3, 0.4, 0.5, 0.65, 0.8, 0.9):
        i = int(len(ss) * frac); cx, cy = to_px(C[i, 0], C[i, 1])
        x0, y0 = int(cx // 256) - 1, int(cy // 256) - 1
        canvas = Image.new('RGB', (768, 768))
        for a in range(3):
            for b in range(3):
                try: canvas.paste(Image.fromarray((fetch(x0 + a, y0 + b)[1] * 255).astype(np.uint8)), (256 * a, 256 * b))
                except Exception: pass
        d = ImageDraw.Draw(canvas)
        for E, col in ((LE, (255, 255, 0)), (RE, (0, 255, 0)), (C, (255, 0, 255))):
            px, py = to_px(E[:, 0], E[:, 1]); d.line(list(zip(px - x0 * 256, py - y0 * 256)), fill=col, width=2)
        canvas.save(f'{out}-at{int(frac * 100)}.png')


def classify(rgb, offs):
    """asphalt = within 3 robust sigmas of the colour on the centerline (+-2 m), per 300 m window"""
    c = len(offs) // 2; k = int(2 / DS); core = rgb[:, c - k:c + k + 1]
    win = int(150 / STEP); out = np.zeros(rgb.shape[:2], np.float32)
    for i in range(len(rgb)):
        ref = core[np.arange(i - win, i + win + 1) % len(rgb)].reshape(-1, 3)
        med = np.median(ref, 0); spread = np.median(np.abs(ref - med), 0) * 1.4826 + 0.02
        out[i] = np.sqrt(((np.abs(rgb[i] - med) / spread) ** 2).mean(-1)) < 3.0
    return out


def dp(sc, lam):
    """per profile pick k (edge index) maximising sum sc[t, k_t] - lam * |k_t - k_t-1|"""
    n, K1 = sc.shape; kk = np.arange(K1); best = sc[0].copy(); back = np.zeros(sc.shape, int)
    for t in range(1, n):
        prev = best[None, :] - lam * np.abs(kk[:, None] - kk[None, :])
        back[t] = prev.argmax(1); best = sc[t] + prev.max(1)
    path = np.zeros(n, int); path[-1] = best.argmax()
    for t in range(n - 1, 0, -1): path[t - 1] = back[t][path[t]]
    return path


def edges(track, offs):
    c = len(offs) // 2; K = c; m3 = int(3 / DS)
    sides = [track[:, c:c + K + 1], track[:, c::-1][:, :K + 1]]
    scs = [np.cumsum(sd * 2 - 1, axis=1) for sd in sides]   # asphalt inside counts +1, anything else -1
    paths = [dp(sc, LAM) for sc in scs]
    sharp = []
    for sd, p in zip(sides, paths):
        ok = np.zeros(len(p), bool)
        for t, k in enumerate(p):
            if m3 <= k <= K - m3:
                ok[t] = sd[t, k - m3:k].mean() > 0.85 and sd[t, k + 1:k + 1 + m3].mean() < 0.15
        sharp.append(ok)
    conf = sharp[0] & sharp[1]
    tot = (paths[0] + paths[1]) * DS
    W0 = np.median(tot[conf]) if conf.sum() > 20 else np.median(tot)
    print(f'learned width {W0:.1f} m from {conf.mean():.0%} of the lap')
    for _ in range(3):
        for i in (0, 1):
            cap = np.clip(((W0 + CAP) - paths[1 - i] * DS) / DS, 0, K).astype(int)
            pen = np.maximum(0, np.arange(K + 1)[None, :] - cap[:, None]) * 3.0
            paths[i] = dp(scs[i] - pen, LAM)
    return np.stack([p * DS for p in paths], 1), conf


if __name__ == '__main__':
    main()
