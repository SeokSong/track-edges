# how a driven lap (lat/lon) sits against track edges: sideways offset from the centerline per
# sample, and how often it's outside the edges. usage: lap_vs_edges.py <edges.geojson> <lap.json>...
# from the session that tested TUM's Spa edges (Dec 16). Laps come from lsm-kv's export example
# (lsm-kv/prototype/data, git ignored): they hold the user's name, never copy them into this repo.
# pass rule (proposed): under 2 % of samples outside, those under ~1.5 m past the edge (curbs),
# no 100 m bin with 30 %+ outside, smooth edges through hairpins.
# known limit: projects onto the nearest centerline segment within ~50 m, so where the track passes
# close to itself it can pick the wrong stretch.
import json, math, sys
g = {f["properties"]["name"]: f["geometry"]["coordinates"] for f in json.load(open(sys.argv[1]))["features"]}
lon0, lat0 = g["centerline"][0]
kx = math.radians(1) * 6371008.8 * math.cos(math.radians(lat0)); ky = math.radians(1) * 6371008.8
m = lambda lo, la: ((lo - lon0) * kx, (la - lat0) * ky)
C = [m(*p) for p in g["centerline"]]; L = [m(*p) for p in g["left_edge"]]; R = [m(*p) for p in g["right_edge"]]
G = 25; grid = {}
for i in range(len(C) - 1):
    grid.setdefault((int(C[i][0] // G), int(C[i][1] // G)), []).append(i)

def project(p):
    best = None
    cx, cy = int(p[0] // G), int(p[1] // G)
    for dx in (-2, -1, 0, 1, 2):
        for dy in (-2, -1, 0, 1, 2):
            for i in grid.get((cx + dx, cy + dy), ()):
                a, b = C[i], C[i + 1]
                vx, vy = b[0] - a[0], b[1] - a[1]; ll = vx * vx + vy * vy or 1e-9
                t = max(0, min(1, ((p[0] - a[0]) * vx + (p[1] - a[1]) * vy) / ll))
                q = (a[0] + t * vx, a[1] + t * vy)
                d = math.dist(p, q)
                if best is None or d < best[0]:
                    side = vx * (p[1] - a[1]) - vy * (p[0] - a[0])  # > 0: left of travel
                    best = (d, i, t, 1 if side > 0 else -1, q)
    return best

for path in sys.argv[2:]:
    lap = json.load(open(path))
    pts = [m(lo, la) for la, lo in zip(lap["position"]["lat"], lap["position"]["lon"])]
    out = 0; offs = []; shifts = []; far = 0; over = []
    for p in pts:
        r = project(p)
        if r is None or r[0] > 40: far += 1; continue
        d, i, t, side, q = r
        half_l = math.dist(C[i], L[i]); half_r = math.dist(C[i], R[i])
        lim = half_l if side > 0 else half_r
        offs.append(side * d)
        if d > lim: out += 1; over.append(d - lim)
        shifts.append((p[0] - q[0], p[1] - q[1]))
    n = len(offs); s = sorted(abs(o) for o in offs)
    mx = sum(x for x, _ in shifts) / len(shifts); my = sum(y for _, y in shifts) / len(shifts)
    over.sort()
    print(f"{lap['label'].split(',')[1].strip()}: lap time {lap['lap']['lap_time']:.3f} s, {len(pts)} samples, {far} more than 40 m away")
    print(f"  distance from centerline: median {s[n//2]:.1f} m, 90% {s[int(n*.9)]:.1f} m, max {s[-1]:.1f} m")
    print(f"  outside the edges: {100*out/n:.1f} % of samples" + (f", by median {over[len(over)//2]:.1f} m, max {over[-1]:.1f} m" if over else ""))
    far = sum(1 for o in over if o > 1.0)   # the car's center 1 m past the edge = wheels on the kerb, still on track
    print(f"  more than 1 m outside: {100*far/n:.1f} % of samples")
    print(f"  average shift (a constant offset would show here): east {mx:+.1f} m, north {my:+.1f} m")

# where along the lap the samples outside the edges are, in 100 m bins (last lap given)
along = [0.0]
for a, b in zip(C, C[1:]): along.append(along[-1] + math.dist(a, b))
bins = {}
for p in pts:
    r = project(p)
    if r is None or r[0] > 40: continue
    d, i, t, side, q = r
    lim = math.dist(C[i], L[i]) if side > 0 else math.dist(C[i], R[i])
    b = int(along[i] // 100)
    tot, o, worst = bins.get(b, (0, 0, 0.0))
    bins[b] = (tot + 1, o + (d > lim), max(worst, d - lim))
print("bins with 30 %+ outside (from m: share, worst m past the edge):")
print("  " + ", ".join(f"{b*100}: {100*o//tot}% {w:.1f}" for b, (tot, o, w) in sorted(bins.items()) if o / tot >= 0.3))
