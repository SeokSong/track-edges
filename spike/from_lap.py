"""Edges from aerial imagery with a driven lap as the guide line (what lsm-kv will pass in).

usage: python3 -I spike/from_lap.py <lap.json> <imagery source> <zoom> <out prefix> [S,W,N,E] [--constrain]
  --constrain: the edges must contain this lap (test with a different lap then)
  with a bbox, each lap point moves onto the nearest OSM raceway centerline (within 12 m): the lap
  picks the layout, OSM centers the guide
  lap.json: lsm-kv's export (position.lat / position.lon). It holds the user's name: read it in place,
  never copy it here. Writes <out>-edges.geojson (left_edge, right_edge, centerline, index-aligned,
  for lap_vs_edges.py) and overlay pictures.
"""
import sys, os, json
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import numpy as np
from measure import measure, overlays
from common import overpass, Frame
from tum import osm_points, nearest


def geojson(res, path):
    f = res['prof'].f
    def line(name, A):
        lat, lon = f.to_ll(A[:, 0], A[:, 1]); c = [[round(a, 7), round(b, 7)] for a, b in zip(lon, lat)]
        return {'type': 'Feature', 'properties': {'name': name}, 'geometry': {'type': 'LineString', 'coordinates': c + c[:1]}}
    json.dump({'type': 'FeatureCollection', 'properties': {'source': res['src'], 'confident': res['conf'].astype(int).tolist()},
               'features': [line('left_edge', res['left']), line('right_edge', res['right']), line('centerline', res['center'])]},
              open(path, 'w'))


def guide_from_lap(lap_path, bbox=None, log=print):
    """the lap as a guide line, 10 Hz. With a bbox each point moves onto the nearest OSM centerline (within 12 m)"""
    d = json.load(open(lap_path))
    guide = np.stack([d['position']['lat'], d['position']['lon']], 1)[::6]
    if bbox is None: return guide
    fr = Frame(*guide[0]); G = np.stack(fr.to_m(guide[:, 0], guide[:, 1]), 1)
    O = osm_points(overpass(bbox), fr, step=1.0)
    dd, idx = nearest(G, O); snap = np.where((dd < 12)[:, None], O[idx], G)
    # smooth by distance (+-5 m), not by time: a slow corner has many points and would be cut
    s = np.concatenate([[0], np.cumsum(np.hypot(*np.diff(snap, axis=0).T))]); d = np.arange(0, s[-1], 1.0)
    snap = np.stack([np.interp(d, s, snap[:, j]) for j in (0, 1)], 1)
    k = 5; pad = np.vstack([snap[-k:], snap, snap[:k]])     # jumps between OSM ways
    snap = np.stack([np.convolve(pad[:, j], np.ones(2 * k + 1) / (2 * k + 1), 'valid') for j in (0, 1)], 1)
    log(f'  guide on OSM: {np.mean(dd < 12):.0%} of lap points snapped, lap was {np.median(dd):.1f} m off OSM (median)')
    return np.stack(fr.to_ll(snap[:, 0], snap[:, 1]), 1)


if __name__ == '__main__':
    args = [a for a in sys.argv[1:] if a != '--constrain']; constrain = '--constrain' in sys.argv
    lap, src, z, out = args[0], args[1], int(args[2]), args[3]
    guide = guide_from_lap(lap, tuple(map(float, args[4].split(','))) if len(args) > 4 else None)
    os.makedirs(os.path.dirname(out) or '.', exist_ok=True)
    d = json.load(open(lap)); raw = np.stack([d['position']['lat'], d['position']['lon']], 1)[::3]
    res = measure(guide, src, z, laps=[raw] if constrain else None)
    tot = res['wl'] + res['wr']
    print(f'  width p10 {np.percentile(tot, 10):.1f}  median {np.median(tot):.1f}  p90 {np.percentile(tot, 90):.1f} m; '
          f'lap off the measured center: median {np.median(np.abs(res["wl"] - res["wr"]) / 2):.1f} m')
    geojson(res, out + '-edges.geojson')
    overlays(res, out)
