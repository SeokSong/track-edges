"""Track width from aerial imagery along a guide line (any closed loop on the track: an OSM layout,
the user's lap). No person in the loop. Method: md-notes/paul-ricard.md"""
import time, concurrent.futures as cf
import numpy as np
from PIL import Image, ImageDraw
from common import tile, lonlat_to_px, Frame, THREADS

STEP = 5.0      # m between profiles
HALF = 30.0     # m each side of the guide line
DS = 0.25       # m between samples on a profile
LAM = 4.0       # DP penalty per 0.25 m of edge change between profiles
CAP = 3.0       # m above the learned width allowed
USE_LINES = True
GREY_SAT = 0.18  # saturation below which a surface counts as track-like
SHADE_SAT = 0.40 # in shadow (value under 0.3) colours are weak: a looser limit
LAP_MARGIN = 0.0 # m: an edge sits at least this far outside every constraining lap (the car's center)
KERB_MARGIN = -1.0 # m: where the lap runs over something that isn't asphalt (a kerb), its center may be this far
                   # past the edge: the inner wheels are still on track
CORE = 2.0      # m either side of the guide line used to learn the asphalt colour
WIN = 150.0     # m either side used to learn the asphalt colour


class Profiles:
    def __init__(self, guide_ll, z):
        g = np.asarray(guide_ll, float)
        self.f = Frame(*g[0]); self.z = z
        P = np.stack(self.f.to_m(g[:, 0], g[:, 1]), 1)
        if np.hypot(*(P[-1] - P[0])) > 1: P = np.vstack([P, P[:1]])
        s = np.concatenate([[0], np.cumsum(np.hypot(*np.diff(P, axis=0).T))]); self.L = L = s[-1]
        def at(d):
            d = d % L; return np.stack([np.interp(d, s, P[:, 0]), np.interp(d, s, P[:, 1])], 1)
        self.ss = np.arange(0, L, STEP); self.C = at(self.ss)
        H = at(self.ss + 15) - at(self.ss - 15); H /= np.hypot(*H.T)[:, None]
        self.N = np.stack([-H[:, 1], H[:, 0]], 1)  # left normal
        a = np.unwrap(np.arctan2(H[:, 1], H[:, 0])); self.turn = np.abs(np.diff(a, prepend=a[-1] - 2 * np.pi * round((a[-1] - a[0]) / (2 * np.pi))))  # rad from the profile before
        self.offs = np.arange(-HALF, HALF + DS, DS)

    def px(self, X, Y):
        lat, lon = self.f.to_ll(X, Y); return lonlat_to_px(lon, lat, self.z)

    def grid_px(self):
        o = self.offs[None]
        return self.px(self.C[:, None, 0] + self.N[:, None, 0] * o, self.C[:, None, 1] + self.N[:, None, 1] * o)


def sample(prof, src):
    """every profile point's colour, bilinear between pixels (thin lines survive), from a stitched mosaic"""
    PX, PY = prof.grid_px()
    tx = (PX // 256).astype(int); ty = (PY // 256).astype(int)
    keys = sorted(set(zip(tx.ravel(), ty.ravel())) | set(zip((tx + 1).ravel(), (ty + 1).ravel())))
    t = time.time()
    with cf.ThreadPoolExecutor(THREADS) as ex:
        img = dict(zip(keys, ex.map(lambda k: tile(src, prof.z, *k), keys)))
    t_img = time.time() - t
    x0 = min(k[0] for k in keys); y0 = min(k[1] for k in keys)
    W = (max(k[0] for k in keys) - x0 + 1) * 256; H = (max(k[1] for k in keys) - y0 + 1) * 256
    mos = np.zeros((H, W, 3), np.uint8)
    for (x, y), a in img.items(): mos[(y - y0) * 256:(y - y0 + 1) * 256, (x - x0) * 256:(x - x0 + 1) * 256] = (a * 255).astype(np.uint8)
    fx = np.clip(PX - x0 * 256 - 0.5, 0, W - 2); fy = np.clip(PY - y0 * 256 - 0.5, 0, H - 2)
    ix = fx.astype(int); iy = fy.astype(int); ax = (fx - ix)[..., None]; ay = (fy - iy)[..., None]
    g = lambda yy, xx: mos[yy, xx].astype(np.float32) / 255
    rgb = (g(iy, ix) * (1 - ax) * (1 - ay) + g(iy, ix + 1) * ax * (1 - ay) + g(iy + 1, ix) * (1 - ax) * ay + g(iy + 1, ix + 1) * ax * ay)
    return rgb, len(img), t_img


def lines(rgb):
    """white-line score per profile sample: brighter than its +-1.5 m surroundings, and not coloured"""
    v = rgb.max(-1); sat = (v - rgb.min(-1)) / np.maximum(v, 1e-3)
    k = int(1.5 / DS); pad = np.pad(v, ((0, 0), (k, k)), mode='edge')
    win = np.stack([pad[:, i:i + v.shape[1]] for i in range(2 * k + 1)], -1)
    top = v - np.median(win, -1)
    return np.clip((top - 0.06) / 0.10, 0, 1) * (sat < 0.25)


def classify(rgb, offs):
    """asphalt = within 3 robust sigmas of the colour along the guide line, per window"""
    c = len(offs) // 2; k = int(CORE / DS); core = rgb[:, c - k:c + k + 1]
    win = int(WIN / STEP); out = np.zeros(rgb.shape[:2], np.float32)
    for i in range(len(rgb)):
        ref = core[np.arange(i - win, i + win + 1) % len(rgb)].reshape(-1, 3)
        med = np.median(ref, 0); spread = np.median(np.abs(ref - med), 0) * 1.4826 + 0.02
        out[i] = np.sqrt(((np.abs(rgb[i] - med) / spread) ** 2).mean(-1)) < 3.0
    return out


def grey(rgb):
    """track-like surface: not coloured (grass, gravel, kerbs and painted runoff are), not black, not glare"""
    v = rgb.max(-1); sat = (v - rgb.min(-1)) / np.maximum(v, 1e-3)
    lit = (sat < GREY_SAT) & (v > 0.15) & (v < 0.92)
    shade = (v <= 0.30) & (sat < SHADE_SAT)        # asphalt in tree shadow: dark, a bit blue from the sky
    return (lit | shade).astype(np.float32)


FILL = 3        # profiles each side a missing edge line is borrowed from
TURN_EASE = 10.0  # in a turn of x rad per profile the edge is 1 + 10x times freer to move (apex kerbs are sharp)
FREE = 4        # samples (1 m) an edge may move between profiles at no cost: tracks widen fast at hairpins


def dp(sc, lam, turn=None):
    """per profile pick k maximising sum sc[t, k_t] - lam * max(0, |k_t - k_t-1| - free_t).
    free_t: FREE, plus how far a point k samples out moves sideways when the guide turns (hairpins fan out)"""
    n, K1 = sc.shape; kk = np.arange(K1); best = sc[0].copy(); back = np.zeros(sc.shape, int)
    d = np.abs(kk[:, None] - kk[None, :]); far = np.maximum(kk[:, None], kk[None, :])
    turn = np.zeros(n) if turn is None else turn
    for t in range(1, n):
        prev = best[None, :] - lam / (1 + TURN_EASE * turn[t]) * np.maximum(0, d - FREE - turn[t] * far)
        back[t] = prev.argmax(1); best = sc[t] + prev.max(1)
    path = np.zeros(n, int); path[-1] = best.argmax()
    for t in range(n - 1, 0, -1): path[t - 1] = back[t][path[t]]
    return path


STOP_W = 0.6    # an asphalt stop as edge evidence, against a line's 1
LINE_W = 12.0   # reward for ending the edge just outside a white line
NONASPH = 1.0   # cost per non-track sample inside the edge
NEAR = 0.05     # cost per sample of distance: of two lines, the nearer one


DIFF = 0.10     # colour distance (0..1 per channel, mean) that makes "the other side looks different"


def differs(rgb_side):
    """per sample k: 1 when the 0.5-1.5 m beyond k looks unlike the 0.75-2 m inside k (kerb, grass, paint,
    light concrete), 0 when it's the same asphalt both sides (grid boxes, pit exit lines)"""
    n, K1, _ = rgb_side.shape
    cum = np.concatenate([np.zeros((n, 1, 3)), np.cumsum(rgb_side, axis=1)], 1)
    def mean(a, b):   # mean over samples [k+a, k+b), clipped to the strip
        lo = np.clip(np.arange(K1) + a, 0, K1); hi = np.clip(np.arange(K1) + b, 0, K1)
        cnt = np.maximum(hi - lo, 1)[None, :, None]
        return (cum[:, hi] - cum[:, lo]) / cnt
    inside = mean(-int(2 / DS), -int(0.75 / DS)); outside = mean(int(0.5 / DS), int(1.5 / DS))
    d = np.abs(inside - outside).mean(-1)
    return np.clip((d - DIFF / 2) / (DIFF / 2), 0, 1)


G_ASPH = 0.5    # reward per asphalt sample inside the edge, until the first edge line (no line: out to the asphalt's end)
BAD = 1.0       # cost per sample inside the edge that is neither asphalt nor a painted line
ASPH_UP, ASPH_DOWN = 0.12, 0.15   # brightness band around the local asphalt (light concrete runoff is out)
ASPH_SAT = 0.08                   # saturation above the local asphalt's


def asphalt(rgb, offs):
    """track surface: close to the colour along the guide line (learned per +-WIN m, so it follows each
    photo's tint), darker allowed (rubber, shade), lighter only a little (concrete runoff is lighter)"""
    v = rgb.max(-1); sat = (v - rgb.min(-1)) / np.maximum(v, 1e-3)
    c = len(offs) // 2; k = int(CORE / DS); n = len(rgb); win = int(WIN / STEP)
    cv = np.median(v[:, c - k:c + k + 1], 1); cs = np.median(sat[:, c - k:c + k + 1], 1)
    idx = lambda i: np.arange(i - win, i + win + 1) % n
    mv = np.array([np.median(cv[idx(i)]) for i in range(n)])[:, None]
    ms = np.array([np.median(cs[idx(i)]) for i in range(n)])[:, None]
    ok = (v < mv + ASPH_UP) & (v > mv - ASPH_DOWN) & (sat < np.maximum(ms + ASPH_SAT, GREY_SAT))
    shade = (v <= 0.30) & (sat < SHADE_SAT)
    return (ok | shade).astype(np.float32)


def edges(track, offs, log=print, line=None, rgb=None, need=None, turn=None):
    """per side: the edge = the first line outward with a different surface beyond it (kerb, grass, paint,
    concrete); with no such line, where the asphalt ends. Lines inside the laps (need) don't count."""
    c = len(offs) // 2; K = c; n = len(track); kk = np.arange(K + 1)[None, :]
    sides = [track[:, c:c + K + 1], track[:, c::-1][:, :K + 1]]
    ls = [line[:, c:c + K + 1], line[:, c::-1][:, :K + 1]]
    cs = [rgb[:, c:c + K + 1], rgb[:, c::-1][:, :K + 1]]
    nd = need if need is not None else (np.zeros(n, int), np.zeros(n, int))
    firsts, ats, bylines = [], [], []
    for i in (0, 1):
        l = ls[i]; at_line = np.maximum(np.roll(l, 1, 1), np.roll(l, 2, 1)); at_line[:, :2] = 0
        at_edge = at_line * differs(cs[i])
        # or where the asphalt stops: 0.75 m of asphalt, then 1 m of something else that isn't a painted line
        # (a kerb, grass, gravel, concrete, painted runoff)
        a = sides[i]; other = (1 - a) * (l < 0.3)
        ca = np.concatenate([np.zeros((n, 1)), np.cumsum(a, 1)], 1); co = np.concatenate([np.zeros((n, 1)), np.cumsum(other, 1)], 1)
        w_in, w_out = int(0.75 / DS), int(1.0 / DS)
        lo = np.clip(kk[0] - w_in + 1, 0, K + 1); hi = np.clip(kk[0] + 1 + w_out, 0, K + 1)
        stop = ((ca[:, kk[0] + 1] - ca[:, lo]) >= w_in - 0.5) & ((co[:, hi] - co[:, kk[0] + 1]) >= w_out - 0.5)
        beyond = kk >= nd[i][:, None]
        pl = (at_edge > 0.5) & beyond; ps = stop & beyond
        fl = np.where(pl.any(1), pl.argmax(1), K + 1); fs = np.where(ps.any(1), ps.argmax(1), K + 1)
        first = np.minimum(fl, fs).astype(float); first[first > K] = np.nan
        firsts.append(first); ats.append(np.maximum(at_edge, STOP_W * stop)); bylines.append(fl <= fs)
    # a profile that misses the line (a gap in the paint, a car on it) takes its neighbours' line
    fill = []
    for i in (0, 1):
        f = firsts[i]; g = f.copy()
        for t in np.where(np.isnan(f))[0]:
            nb = f[np.arange(t - FILL, t + FILL + 1) % n]; nb = nb[~np.isnan(nb)]
            if len(nb) >= 2: g[t] = max(np.median(nb), nd[i][t])
        fill.append(g)
    found = [~np.isnan(g) for g in fill]
    both = ~np.isnan(firsts[0]) & ~np.isnan(firsts[1]) & bylines[0] & bylines[1]
    W0 = np.median((firsts[0] + firsts[1])[both]) * DS if both.sum() > 20 else 12.0
    scs = []
    for i in (0, 1):
        g = np.where(found[i], fill[i], K + 1)
        before = kk <= g[:, None]                        # up to the edge line, or everywhere when there is none
        gain = np.where(before, G_ASPH * sides[i], 0) - BAD * (1 - sides[i]) * (1 - ls[i])
        sc = np.cumsum(gain, 1) + LINE_W * ats[i] - NEAR * kk
        sc = sc - 1e4 * (kk < nd[i][:, None])            # the track is at least as wide as where the laps drove
        scs.append(sc)
    paths = [dp(sc, LAM, turn) for sc in scs]
    # where no painted line marks the edge, not further out than the usual width
    for _ in range(2):
        for i in (0, 1):
            other = paths[1 - i] * DS
            other = np.where(found[1 - i] & bylines[1 - i], np.minimum(other, W0 / 2), other)  # a line-wide side
            cap = np.clip(((W0 + CAP) - other) / DS, 0, K).astype(int)                       # doesn't squeeze this one
            cap = np.maximum(cap, nd[i])
            pen = np.maximum(0, kk - cap[:, None]) * 2.0 * (~(found[i] & bylines[i]))[:, None]   # only a line may go wider
            paths[i] = dp(scs[i] - pen, LAM, turn)
    log(f'  usual width {W0:.1f} m; an edge line found left {found[0].mean():.0%}, right {found[1].mean():.0%}')
    return paths[0] * DS, paths[1] * DS, both


SMOOTH = 2      # profiles each side: median of 5, then a mean of 5 (about 25 m)


TIGHT = 0.35    # rad of turn over +-2 profiles (about 20 deg in 25 m) where widths are not smoothed


def smooth(w, turn=None):
    """median of 5 then mean of 5 along the track; in tight corners (the edge changes fast there) a median of 3"""
    n = len(w); idx = lambda i: np.arange(i - SMOOTH, i + SMOOTH + 1) % n
    med = np.array([np.median(w[idx(i)]) for i in range(n)])
    out = np.array([med[idx(i)].mean() for i in range(n)])
    if turn is not None:
        tight = np.array([turn[idx(i)].sum() for i in range(n)]) > TIGHT
        med3 = np.array([np.median(w[np.arange(i - 1, i + 2) % n]) for i in range(n)])
        out[tight] = med3[tight]                         # only a median of 3: drops single-profile wobbles
    return out


def lap_need(prof, laps, margin=None):
    """per side, per profile: the sample index the edge must reach so every lap fits inside (+ LAP_MARGIN).
    laps: list of (n, 2) lat, lon. Several laps: the less extreme of them (an off on one lap doesn't widen it)"""
    n = len(prof.ss); c = len(prof.offs) // 2; per = []
    for lap in laps:
        P = np.stack(prof.f.to_m(lap[:, 0], lap[:, 1]), 1)
        d2 = ((P[:, None, :] - prof.C[None, :, :]) ** 2).sum(-1); idx = d2.argmin(1)
        off = ((P - prof.C[idx]) * prof.N[idx]).sum(1)
        ok = np.sqrt(d2[np.arange(len(P)), idx]) < HALF
        L = np.zeros(n); R = np.zeros(n)
        np.maximum.at(L, idx[ok], np.maximum(off[ok], 0)); np.maximum.at(R, idx[ok], np.maximum(-off[ok], 0))
        per.append((L, R))
    L = np.min([p[0] for p in per], 0); R = np.min([p[1] for p in per], 0)
    mg = LAP_MARGIN if margin is None else margin
    to_k = lambda m: np.clip(np.ceil((m + mg * (m > 0)) / DS), 0, c).astype(int)
    return to_k(L), to_k(R)


def measure(guide_ll, src, z=18, log=print, laps=None):
    """guide_ll: (n, 2) lat, lon along the track. laps: driven laps the edges must contain (optional).
    Returns a dict, everything per profile (every STEP m)"""
    t0 = time.time()
    prof = Profiles(guide_ll, z)
    rgb, ntiles, t_img = sample(prof, src)
    t1 = time.time()
    line = lines(rgb) if USE_LINES else None
    track = asphalt(rgb, prof.offs)
    need = lap_need(prof, laps) if laps else None
    if need is not None:   # on a kerb the car's center may be past the edge
        loose = lap_need(prof, laps, KERB_MARGIN); c = len(prof.offs) // 2; n = len(rgb); h = int(0.5 / DS)
        sides = (track[:, c:], track[:, c::-1])
        for i in (0, 1):
            k = np.clip(need[i][:, None] + np.arange(-h, h + 1)[None, :], 0, c)
            on_kerb = (need[i] > 0) & (sides[i][np.arange(n)[:, None], k].mean(1) < 0.5)
            need[i][on_kerb] = loose[i][on_kerb]
    wl, wr, conf = edges(track, prof.offs, log, line=line, rgb=rgb, need=need, turn=prof.turn)
    wl, wr = smooth(wl, prof.turn), smooth(wr, prof.turn)
    if need is not None:   # smoothing must not pull an edge back inside a lap
        wl = np.maximum(wl, need[0] * DS); wr = np.maximum(wr, need[1] * DS)
    LE = prof.C + prof.N * wl[:, None]; RE = prof.C - prof.N * wr[:, None]
    log(f'  {ntiles} tiles ({t_img:.1f} s), measuring {time.time() - t1:.1f} s, total {time.time() - t0:.1f} s')
    return dict(prof=prof, wl=wl, wr=wr, conf=conf, left=LE, right=RE, center=(LE + RE) / 2, src=src, rgb=rgb, line=line)


DEFAULT_W = 12.0   # m: no free imagery: the FIA grade 1 minimum width, centered on the guide, all low confidence


def default_width(guide_ll, width=DEFAULT_W, z=19):
    """fallback (c): a fixed width around the guide line, no measuring"""
    prof = Profiles(guide_ll, z); n = len(prof.ss)
    wl = np.full(n, width / 2); wr = np.full(n, width / 2)
    LE = prof.C + prof.N * wl[:, None]; RE = prof.C - prof.N * wr[:, None]
    return dict(prof=prof, wl=wl, wr=wr, conf=np.zeros(n, bool), left=LE, right=RE, center=prof.C, src='none', rgb=None, line=None)


def overlays(res, out, extra=(), fracs=(0.1, 0.2, 0.3, 0.4, 0.5, 0.65, 0.8, 0.9)):
    """pictures: yellow left, green right, magenta guide, extra = [(points in the frame, colour)]"""
    prof = res['prof']
    for frac in fracs:
        i = int(len(prof.ss) * frac); cx, cy = prof.px(prof.C[i, 0], prof.C[i, 1])
        x0, y0 = int(cx // 256) - 1, int(cy // 256) - 1
        canvas = Image.new('RGB', (768, 768))
        for a in range(3):
            for b in range(3):
                try: canvas.paste(Image.fromarray((tile(res['src'], prof.z, x0 + a, y0 + b) * 255).astype(np.uint8)), (256 * a, 256 * b))
                except Exception: pass
        d = ImageDraw.Draw(canvas)
        for E, col in list(extra) + [(res['left'], (255, 255, 0)), (res['right'], (0, 255, 0)), (prof.C, (255, 0, 255))]:
            px, py = prof.px(E[:, 0], E[:, 1]); d.line(list(zip(px - x0 * 256, py - y0 * 256)), fill=col, width=2)
        canvas.save(f'{out}-at{int(frac * 100)}.png')
