"""Kerbs from the aerial strips: just outside each edge, a band of red (or blue) and white blocks.

Per profile and side:
  band  = samples from the edge outward that are kerb-coloured (red, blue or white), gaps up to 0.25 m,
          at most MAX_W m (wider painted areas are runoff, not kerbs)
  kerb  = band at least MIN_W m wide, and coloured blocks in it along +-15 m of track (the white blocks
          alone look like the edge line)
Then short pieces (under MIN_LEN m) are dropped and small gaps closed.
"""
import numpy as np
from measure import DS, STEP

MIN_W, MAX_W = 0.6, 2.0      # m. A band still going at MAX_W is painted runoff, not a kerb
MIN_LEN, GAP = 12.0, 8.0     # m along the track
COLOR_SHARE = 0.15           # share of coloured samples in the band, over +-15 m


def colours(rgb):
    r, g, b = rgb[..., 0], rgb[..., 1], rgb[..., 2]
    v = rgb.max(-1); sat = (v - rgb.min(-1)) / np.maximum(v, 1e-3)
    red = (r - np.maximum(g, b) > 0.08) & (sat > 0.16)          # the photos wash kerb red out to pink
    blue = (b - np.maximum(r, g) > 0.06) & (sat > 0.16) & (b > 0.35)
    white = (v > 0.66) & (sat < 0.20)
    return red | blue, white


INSIDE = 1.5   # m inside the edge where a kerb may start (the edge line can be the kerb's outer side)


def side_kerbs(rgb, offs, edge_m, sign):
    """sign +1: left side (positive offsets), -1: right side.
    Returns per profile the kerb's inner and outer offset from the edge, m (outer - inner = 0: none)"""
    col, white = colours(rgb)
    c = len(offs) // 2; n = len(edge_m)
    inner = np.zeros(n); outer = np.zeros(n); share = np.zeros(n)
    for i in range(n):
        e = c + sign * int(round(edge_m[i] / DS))
        ks = [e + sign * j for j in range(-int(INSIDE / DS), int(MAX_W / DS) + 1) if 0 <= e + sign * j < len(offs)]
        best = None; cur = None; gap = 0
        for k in ks + [None]:
            on = k is not None and (col[i, k] or white[i, k])
            if on:
                if cur is None: cur = [k, k, 0, 0]
                cur[1] = k; cur[2] += col[i, k]; cur[3] += 1; gap = 0
            elif cur is not None:
                gap += 1
                if k is None or gap * DS > 0.25:
                    if cur[2] > 0 and (best is None or abs(cur[0] - e) < abs(best[0] - e)): best = cur
                    cur = None; gap = 0
        if best and abs(best[1] - e) * DS >= MAX_W - DS:
            best = None                     # runs on: painted runoff
        if best:
            a, b = sorted(((best[0] - e) * sign * DS, (best[1] - e) * sign * DS))
            inner[i], outer[i] = a, b + DS; share[i] = best[2] / best[3]
    w = int(15 / STEP)
    sh = np.array([share[np.arange(i - w, i + w + 1) % n].mean() for i in range(n)])
    wd = outer - inner
    wdm = np.array([np.median(wd[np.arange(i - 1, i + 2) % n]) for i in range(n)])
    on = (wdm >= MIN_W) & (wdm <= MAX_W) & (sh >= COLOR_SHARE)
    on = clean(on, int(MIN_LEN / STEP), int(GAP / STEP))
    # a closed gap has no measurement: borrow the neighbours'
    for arr in (inner, outer):
        good = on & (outer - inner >= MIN_W)
        if good.any():
            idx = np.arange(n); arr[~good] = np.interp(idx[~good], idx[good], arr[good], period=n)
    inner[~on] = 0; outer[~on] = 0
    return inner, outer


def clean(on, min_len, gap):
    """close gaps up to `gap` profiles, then drop runs shorter than `min_len` (the lap wraps)"""
    n = len(on); on = on.copy()
    def runs(a, val):
        out = []; i = 0
        start = next((j for j in range(n) if a[j] != val), None)
        if start is None: return [(0, n)] if a[0] == val else []
        i = start
        while i < start + n:
            if a[i % n] == val:
                j = i
                while j < start + n and a[j % n] == val: j += 1
                out.append((i % n, j - i)); i = j
            else: i += 1
        return out
    for s, l in runs(on, False):
        if l <= gap: on[[(s + t) % n for t in range(l)]] = True
    for s, l in runs(on, True):
        if l < min_len: on[[(s + t) % n for t in range(l)]] = False
    return on


def kerbs(res):
    """kerb widths per profile, left and right, beyond the edges in res (from measure.measure)"""
    offs = res['prof'].offs
    return side_kerbs(res['rgb'], offs, res['wl'], +1), side_kerbs(res['rgb'], offs, res['wr'], -1)  # (inner, outer) each


def edge_confidence(res, thr=0.3):
    """per side: was there a white line at the edge we picked"""
    line = res['line']; c = len(res['prof'].offs) // 2; out = []
    for w, sign in ((res['wl'], 1), (res['wr'], -1)):
        k = c + sign * np.round(w / DS).astype(int)
        vals = np.stack([line[np.arange(len(k)), np.clip(k - sign * j, 0, line.shape[1] - 1)] for j in (1, 2, 3)], 1).max(1)
        out.append(vals >= thr)
    return out
