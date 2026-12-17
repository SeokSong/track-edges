"""TUM racetrack-database (LGPL-3.0) tracks put on the map: fitted onto OSM's raceway lines
(turn + shift, no scaling, worst 15 % ignored), so their widths can score ours."""
import os, xml.etree.ElementTree as ET
import numpy as np
from common import get, overpass, Frame, CACHE

TUM_URL = 'https://raw.githubusercontent.com/TUMFTM/racetrack-database/master/tracks/{}.csv'


def tum_rows(name):
    f = os.path.join(CACHE, f'tum-{name}.csv')
    if not os.path.exists(f):
        os.makedirs(CACHE, exist_ok=True); open(f, 'wb').write(get(TUM_URL.format(name)))
    return np.array([list(map(float, l.split(','))) for l in open(f) if l.strip() and not l.startswith('#')])


def osm_points(osmf, frame, step=2.0):
    """motor raceway ways (no pit lanes, karting, motocross), densified every `step` m"""
    r = ET.parse(osmf).getroot()
    nodes = {n.get('id'): (float(n.get('lat')), float(n.get('lon'))) for n in r.iter('node')}
    pts = []
    for w in r.iter('way'):
        t = {x.get('k'): x.get('v') for x in w.findall('tag')}
        if t.get('highway') != 'raceway' or t.get('sport') in ('karting', 'motocross', 'cycling', 'horse_racing'): continue
        name = t.get('name', '').lower()
        if any(k in name for k in ('pit', 'boxen', 'stand', 'kart')): continue
        ll = np.array([nodes[n.get('ref')] for n in w.findall('nd') if n.get('ref') in nodes])
        if len(ll) < 2: continue
        P = np.stack(frame.to_m(ll[:, 0], ll[:, 1]), 1)
        for a, b in zip(P, P[1:]):
            n = max(1, int(np.hypot(*(b - a)) / step))
            pts.append(a + (b - a) * np.linspace(0, 1, n + 1)[:, None])
    return np.vstack(pts)


def nearest(A, B, chunk=2000):
    """for every point of A: distance to the nearest point of B, and its index"""
    d = np.empty(len(A)); idx = np.empty(len(A), int)
    for i in range(0, len(A), chunk):
        D = ((A[i:i + chunk, None, :] - B[None, :, :]) ** 2).sum(-1)
        idx[i:i + chunk] = D.argmin(1); d[i:i + chunk] = np.sqrt(D.min(1))
    return d, idx


def xf(P, th, t, mir):
    c, s = np.cos(th), np.sin(th); X = P[:, 0] * mir; Y = P[:, 1]
    return np.stack([c * X - s * Y + t[0], s * X + c * Y + t[1]], 1)


def fit(src, tgt):
    """turn + shift (and a mirror check) of src onto tgt: coarse search, then trimmed ICP"""
    tg = tgt[::5]; sub = src[::max(1, len(src) // 150)]
    best = None
    for mir in (1, -1):
        for deg in range(0, 360, 3):
            th = np.radians(deg); R0 = xf(sub, th, (0, 0), mir)
            base = tgt.mean(0) - R0.mean(0)
            for dx in range(-300, 301, 60):
                for dy in range(-300, 301, 60):
                    d, _ = nearest(R0 + base + (dx, dy), tg)
                    sc = np.sort(d)[:int(len(d) * .7)].mean()
                    if best is None or sc < best[0]: best = (sc, th, base + (dx, dy), mir)
    _, th, t, mir = best
    for _ in range(60):
        d, idx = nearest(xf(src, th, t, mir), tgt)
        keep = d <= np.quantile(d, 0.85)
        A = np.stack([src[keep, 0] * mir, src[keep, 1]], 1); B = tgt[idx[keep]]
        am, bm = A.mean(0), B.mean(0); A0, B0 = A - am, B - bm
        th = np.arctan2((A0[:, 0] * B0[:, 1] - A0[:, 1] * B0[:, 0]).sum(), (A0 * B0).sum())
        c, s = np.cos(th), np.sin(th); t = bm - np.array([c * am[0] - s * am[1], s * am[0] + c * am[1]])
    d, _ = nearest(xf(src, th, t, mir), tgt)
    return th, t, mir, d


def tum_on_map(name, bbox, log=print):
    """TUM track `name` in lat / lon: center, left and right edges, widths. bbox (S,W,N,E) holds the circuit"""
    s, w, n, e = bbox
    fr = Frame((s + n) / 2, (w + e) / 2)
    rows = tum_rows(name); P = rows[:, :2]
    tgt = osm_points(overpass(bbox), fr)
    th, t, mir, d = fit(P, tgt)
    log(f'  TUM {name} on OSM: mirror {mir}, median {np.median(d):.1f} m, p90 {np.quantile(d, .9):.1f} m, '
        f'within 3 m {np.mean(d <= 3):.0%}')
    C = xf(P, th, t, mir)
    nxt = np.roll(C, -1, 0); prv = np.roll(C, 1, 0); H = nxt - prv; H /= np.hypot(*H.T)[:, None]
    N = np.stack([-H[:, 1], H[:, 0]], 1)
    wr, wl = rows[:, 2], rows[:, 3]  # TUM: w_tr_right, w_tr_left, relative to its direction of travel
    if mir == -1: wr, wl = wl, wr    # a mirror swaps the sides
    ll = lambda A: np.stack(fr.to_ll(A[:, 0], A[:, 1]), 1)
    return dict(center=ll(C), left=ll(C + N * wl[:, None]), right=ll(C - N * wr[:, None]), wl=wl, wr=wr,
                fit_median=float(np.median(d)), fit_p90=float(np.quantile(d, .9)), mirror=mir, frame=fr)
