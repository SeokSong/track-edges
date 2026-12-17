"""A guide line from OSM alone, for a track the user has no lap of yet.

  layout_guide(bbox)                     the longest loop through the raceway ways (pit lanes, karting left out):
                                         the full course with every loop and chicane in it
  layout_guide(bbox, 'Lusail Grand Prix Circuit')   an OSM layout relation's ways, chained

Returns (n, 2) lat, lon every 1 m, smoothed over +-5 m, like from_lap.guide_from_lap.
With a lap, use guide_from_lap instead: the lap picks the layout.
"""
import sys, os, itertools
import xml.etree.ElementTree as ET
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import numpy as np
from common import overpass, Frame

SKIP = ('pit', 'boxen', 'stand', 'kart', 'penalty', 'long lap', 'entry', 'exit', 'paddock', 'service')


def _read(osmf):
    r = ET.parse(osmf).getroot()
    nodes = {n.get('id'): (float(n.get('lat')), float(n.get('lon'))) for n in r.iter('node')}
    ways = {}
    for w in r.iter('way'):
        t = {x.get('k'): x.get('v') for x in w.iter('tag')}
        ways[w.get('id')] = (t, [n.get('ref') for n in w.findall('nd') if n.get('ref') in nodes])
    return r, nodes, ways


def _chain(parts):
    chain = list(parts[0]); left = list(parts[1:])
    while left:
        for i, w in enumerate(left):
            if w[0] == chain[-1]: chain += w[1:]; break
            if w[-1] == chain[-1]: chain += w[::-1][1:]; break
            if w[0] == chain[0]: chain = w[::-1] + chain[1:]; break
            if w[-1] == chain[0]: chain = w + chain[1:]; break
        else:
            raise SystemExit(f'the layout ways do not join up ({len(left)} left over)')
        left.pop(i)
    return chain


def relation_loop(osmf, name):
    r, nodes, ways = _read(osmf)
    rels = {next((t.get('v') for t in x.findall('tag') if t.get('k') == 'name'), None): x for x in r.iter('relation')}
    if name not in rels: raise SystemExit(f'no relation {name!r}; found {sorted(k for k in rels if k)}')
    parts = [ways[m.get('ref')][1] for m in rels[name].findall('member') if m.get('type') == 'way' and m.get('ref') in ways]
    return [nodes[n] for n in _chain(parts)]


def longest_loop(osmf):
    """the longest simple cycle in the graph of motor raceway ways (a small graph: brute force is fine)"""
    r, nodes, ways = _read(osmf)
    keep = {}
    for wid, (t, nd) in ways.items():
        name = (t.get('name') or '').lower()
        if t.get('highway') != 'raceway' or t.get('area') == 'yes' or len(nd) < 2: continue
        if t.get('sport') in ('karting', 'motocross', 'cycling', 'horse_racing'): continue
        if any(k in name for k in SKIP): continue
        keep[wid] = nd
    use = {}
    for nd in keep.values():
        for k in nd: use[k] = use.get(k, 0) + 1
    junction = lambda k: use[k] > 1
    f = Frame(*nodes[next(iter(use))])
    xy = {k: np.array(f.to_m(*nodes[k])) for k in use}
    # split ways at junctions: edges between junction nodes
    edges = []
    for nd in keep.values():
        cut = [0] + [i for i in range(1, len(nd) - 1) if junction(nd[i])] + [len(nd) - 1]
        for a, b in zip(cut, cut[1:]):
            seg = nd[a:b + 1]
            if seg[0] == seg[-1] and len(seg) > 2:      # a closed way on its own
                edges.append(seg); continue
            edges.append(seg)
    length = [sum(np.hypot(*(xy[p] - xy[q])) for p, q in zip(e, e[1:])) for e in edges]
    adj = {}
    for i, e in enumerate(edges):
        adj.setdefault(e[0], []).append(i); adj.setdefault(e[-1], []).append(i)
    best = (0, None)
    for start in adj:
        stack = [(start, [], {start})]
        while stack:
            at, path, seen = stack.pop()
            for i in adj[at]:
                if i in path: continue
                e = edges[i]; nxt = e[-1] if e[0] == at else e[0]
                if nxt == start and path:
                    L = sum(length[j] for j in path) + length[i]
                    if L > best[0]: best = (L, path + [i])
                elif nxt not in seen and len(path) < 60:
                    stack.append((nxt, path + [i], seen | {nxt}))
    if best[1] is None: raise SystemExit('no closed loop in the OSM raceway ways')
    chain = _chain([edges[i] for i in best[1]])
    return [nodes[n] for n in chain]


def layout_guide(bbox, relation=None, log=print):
    osmf = overpass(bbox)
    pts = relation_loop(osmf, relation) if relation else longest_loop(osmf)
    g = np.array(pts); f = Frame(*g[0]); P = np.stack(f.to_m(g[:, 0], g[:, 1]), 1)
    s = np.concatenate([[0], np.cumsum(np.hypot(*np.diff(P, axis=0).T))]); d = np.arange(0, s[-1], 1.0)
    P = np.stack([np.interp(d, s, P[:, j]) for j in (0, 1)], 1)
    k = 5; pad = np.vstack([P[-k:], P, P[:k]])
    P = np.stack([np.convolve(pad[:, j], np.ones(2 * k + 1) / (2 * k + 1), 'valid') for j in (0, 1)], 1)
    log(f'  guide from OSM ({relation or "longest loop"}): {s[-1] / 1000:.2f} km')
    return np.stack(f.to_ll(P[:, 0], P[:, 1]), 1)


if __name__ == '__main__':
    layout_guide(tuple(map(float, sys.argv[1].split(','))), sys.argv[2] if len(sys.argv) > 2 else None)
