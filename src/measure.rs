//! Edges from the strips across the track. A port of spike/measure.py: same steps, same constants,
//! numpy's rounding and argmax ties, so the two can be compared on the same tiles.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::geo::{Frame, Xy, median, median_in_place, to_px};
use crate::osm::{self, Bbox};
use crate::{
    EdgesStore, Error, FORMAT_VERSION, Http, LatLon, Options, Progress, Request, Stage, Status,
    TrackEdges, guide, imagery, kerbs,
};

/// Meters between cross sections (profiles).
pub const STEP: f64 = 5.0;
/// Meters each side of the guide.
pub const HALF: f64 = 30.0;
/// Meters between samples across.
pub const DS: f64 = 0.25;
/// Samples each side of the guide; the guide is sample C of a row.
pub const K: usize = 120;
pub const C: usize = K;
/// Samples per row.
pub const ROW: usize = 2 * K + 1;

const LAM: f64 = 4.0; // smoothness: cost per sample of edge movement between profiles
const CAP: f64 = 3.0; // m over the usual width allowed where no painted line marks the edge
const GREY_SAT: f64 = 0.18;
const SHADE_SAT: f64 = 0.40; // in shadow (value under 0.3) colours are weak
const LAP_MARGIN: f64 = 0.0; // m the edge sits outside a lap
const KERB_MARGIN: f64 = -1.0; // m: on a kerb the car's center may be this far past the edge
const CORE: f64 = 2.0; // m either side of the guide that teach the asphalt colour
const WIN: f64 = 150.0; // m either side along the track for that
const FILL: usize = 3; // profiles each side a missing edge line is borrowed from
const TURN_EASE: f64 = 10.0; // in a turn of x rad per profile the edge is 1 + 10x times freer to move
const FREE: f64 = 4.0; // samples an edge may move between profiles at no cost
const STOP_W: f64 = 0.6; // an asphalt stop as edge evidence, against a line's 1
const LINE_W: f64 = 12.0; // reward for ending the edge just outside a white line
const NEAR: f64 = 0.05; // cost per sample of distance: of two lines, the nearer one
const DIFF: f64 = 0.10; // colour distance that makes "the other side looks different"
const G_ASPH: f64 = 0.5; // reward per asphalt sample inside the edge, up to the first edge line
const BAD: f64 = 1.0; // cost per sample inside that is neither asphalt nor a painted line
const ASPH_UP: f64 = 0.12;
const ASPH_DOWN: f64 = 0.15;
const ASPH_SAT: f64 = 0.08;
const SMOOTH: usize = 2; // profiles each side: median of 5, then a mean of 5
const TIGHT: f64 = 0.35; // rad of turn over +-2 profiles where widths are only median-of-3'ed
/// Width where there is no free imagery: the FIA grade 1 minimum.
pub const DEFAULT_W: f64 = 12.0;

/// Cross sections every STEP m along a closed guide line.
pub struct Profiles {
    pub c: Vec<Xy>,
    /// Left normals (unit).
    pub n: Vec<Xy>,
    /// Turn from the profile before, radians (absolute).
    pub turn: Vec<f64>,
}

impl Profiles {
    pub fn new(guide: &[Xy]) -> Profiles {
        let mut p = guide.to_vec();
        if p.len() >= 2 && p[p.len() - 1].dist2(p[0]) > 0.0 {
            p.push(p[0]);
        }
        let mut s = vec![0.0];
        for w in p.windows(2) {
            s.push(s.last().unwrap() + w[1].sub(w[0]).len());
        }
        let total = *s.last().unwrap();
        let at = |d: f64| -> Xy {
            let d = d.rem_euclid(total);
            let j = s.partition_point(|&v| v <= d).clamp(1, s.len() - 1) - 1;
            let seg = s[j + 1] - s[j];
            let t = if seg > 0.0 { (d - s[j]) / seg } else { 0.0 };
            p[j].add(p[j + 1].sub(p[j]).scale(t))
        };
        let count = (total / STEP).ceil() as usize;
        let ss: Vec<f64> = (0..count)
            .map(|i| i as f64 * STEP)
            .filter(|&d| d < total)
            .collect();
        let c: Vec<Xy> = ss.iter().map(|&d| at(d)).collect();
        let h: Vec<Xy> = ss
            .iter()
            .map(|&d| {
                let v = at(d + 15.0).sub(at(d - 15.0));
                v.scale(1.0 / v.len())
            })
            .collect();
        let n: Vec<Xy> = h.iter().map(|v| Xy::new(-v.y, v.x)).collect();
        // turn: like np.abs(np.diff(np.unwrap(angle), prepend=...)), the loop's last angle brought next to the first
        let mut a: Vec<f64> = h.iter().map(|v| v.y.atan2(v.x)).collect();
        for i in 1..a.len() {
            let d = a[i] - a[i - 1];
            a[i] -= std::f64::consts::TAU * (d / std::f64::consts::TAU).round();
        }
        let last = a[a.len() - 1];
        let before = last - std::f64::consts::TAU * ((last - a[0]) / std::f64::consts::TAU).round();
        let turn = (0..a.len())
            .map(|i| (a[i] - if i == 0 { before } else { a[i - 1] }).abs())
            .collect();
        Profiles { c, n, turn }
    }

    pub fn len(&self) -> usize {
        self.c.len()
    }

    /// The sample point j (0..ROW) of profile i.
    pub fn point(&self, i: usize, j: usize) -> Xy {
        let off = -HALF + j as f64 * DS;
        self.c[i].add(self.n[i].scale(off))
    }
}

/// value (max channel) and saturation of a colour.
fn vs(p: [f32; 3]) -> (f64, f64) {
    let v = f64::from(p[0].max(p[1]).max(p[2]));
    let mn = f64::from(p[0].min(p[1]).min(p[2]));
    (v, (v - mn) / v.max(1e-3))
}

/// White-line score per sample: brighter than its +-1.5 m surroundings, and not coloured.
pub fn lines(rgb: &[[f32; 3]], n: usize) -> Vec<f64> {
    let k = (1.5 / DS) as usize;
    let mut out = vec![0.0; n * ROW];
    let mut win = vec![0.0; 2 * k + 1];
    for i in 0..n {
        let row: Vec<(f64, f64)> = rgb[i * ROW..(i + 1) * ROW].iter().map(|&p| vs(p)).collect();
        for j in 0..ROW {
            for (w, slot) in win.iter_mut().enumerate() {
                let jj = (j + w).saturating_sub(k).min(ROW - 1);
                *slot = row[jj].0;
            }
            let top = row[j].0 - median_in_place(&mut win);
            out[i * ROW + j] =
                ((top - 0.06) / 0.10).clamp(0.0, 1.0) * if row[j].1 < 0.25 { 1.0 } else { 0.0 };
        }
    }
    out
}

/// Track surface: close to the colour along the guide (learned per +-WIN m), darker allowed (rubber,
/// shade), lighter only a little (concrete runoff is lighter). 1 or 0 per sample.
pub fn asphalt(rgb: &[[f32; 3]], n: usize) -> Vec<f64> {
    let k = (CORE / DS) as usize;
    let win = (WIN / STEP) as usize;
    let vsat: Vec<(f64, f64)> = rgb.iter().map(|&p| vs(p)).collect();
    let mut cv = vec![0.0; n];
    let mut cs = vec![0.0; n];
    for i in 0..n {
        let core = &vsat[i * ROW + C - k..=i * ROW + C + k];
        cv[i] = median(&core.iter().map(|p| p.0).collect::<Vec<_>>());
        cs[i] = median(&core.iter().map(|p| p.1).collect::<Vec<_>>());
    }
    let around = |a: &[f64], i: usize| -> f64 {
        let mut w: Vec<f64> = (0..=2 * win)
            .map(|d| a[(i + n * (win / n + 1) + d - win) % n])
            .collect();
        median_in_place(&mut w)
    };
    let mut out = vec![0.0; n * ROW];
    for i in 0..n {
        let (mv, ms) = (around(&cv, i), around(&cs, i));
        for j in 0..ROW {
            let (v, s) = vsat[i * ROW + j];
            let ok = v < mv + ASPH_UP && v > mv - ASPH_DOWN && s < (ms + ASPH_SAT).max(GREY_SAT);
            let shade = v <= 0.30 && s < SHADE_SAT;
            out[i * ROW + j] = if ok || shade { 1.0 } else { 0.0 };
        }
    }
    out
}

/// One side of a row, outward from the guide: sample k of side 0 (left) is column C + k, of side 1 C - k.
fn col(side: usize, k: usize) -> usize {
    if side == 0 { C + k } else { C - k }
}

/// Per sample k (one side, n x (K+1)): 1 when 0.5-1.5 m beyond k looks unlike 0.75-2 m inside k.
fn differs(rgb: &[[f32; 3]], n: usize, side: usize) -> Vec<f64> {
    let k1 = K + 1;
    let mut out = vec![0.0; n * k1];
    let mut cum = vec![[0.0f64; 3]; k1 + 1];
    for i in 0..n {
        for k in 0..k1 {
            let p = rgb[i * ROW + col(side, k)];
            for c in 0..3 {
                cum[k + 1][c] = cum[k][c] + f64::from(p[c]);
            }
        }
        let mean = |k: usize, a: i64, b: i64| -> [f64; 3] {
            let lo = (k as i64 + a).clamp(0, k1 as i64) as usize;
            let hi = (k as i64 + b).clamp(0, k1 as i64) as usize;
            let cnt = (hi.saturating_sub(lo)).max(1) as f64;
            [0, 1, 2].map(|c| (cum[hi.max(lo)][c] - cum[lo][c]) / cnt)
        };
        let (ia, ib) = (-((2.0 / DS) as i64), -((0.75 / DS) as i64));
        let (oa, ob) = ((0.5 / DS) as i64, (1.5 / DS) as i64);
        for k in 0..k1 {
            let (inn, out_) = (mean(k, ia, ib), mean(k, oa, ob));
            let d = (0..3).map(|c| (inn[c] - out_[c]).abs()).sum::<f64>() / 3.0;
            out[i * k1 + k] = ((d - DIFF / 2.0) / (DIFF / 2.0)).clamp(0.0, 1.0);
        }
    }
    out
}

/// Per profile pick k maximising sum sc[t][k_t] - penalty(k_t-1, k_t); the penalty is free for FREE
/// samples plus what a turn moves a point k samples out, and eased in turns. Ties: the lowest k (argmax).
fn dp(sc: &[Vec<f64>], turn: &[f64]) -> Vec<usize> {
    let n = sc.len();
    let k1 = sc[0].len();
    let mut best = sc[0].clone();
    let mut back = vec![vec![0usize; k1]; n];
    let mut next = vec![0.0; k1];
    for t in 1..n {
        let lam = LAM / (1.0 + TURN_EASE * turn[t]);
        for i in 0..k1 {
            let (mut bv, mut bj) = (f64::NEG_INFINITY, 0);
            for (j, &b) in best.iter().enumerate() {
                let far = i.max(j) as f64;
                let d = (i as f64 - j as f64).abs();
                let v = b - lam * (d - FREE - turn[t] * far).max(0.0);
                if v > bv {
                    bv = v;
                    bj = j;
                }
            }
            back[t][i] = bj;
            next[i] = sc[t][i] + bv;
        }
        std::mem::swap(&mut best, &mut next);
    }
    let mut path = vec![0usize; n];
    let mut bv = f64::NEG_INFINITY;
    for (k, &v) in best.iter().enumerate() {
        if v > bv {
            bv = v;
            path[n - 1] = k;
        }
    }
    for t in (1..n).rev() {
        path[t - 1] = back[t][path[t]];
    }
    path
}

/// Edges per side in samples from the guide (left, right), and per profile whether both ends were
/// marked by a painted line.
fn edges(
    track: &[f64],
    line: &[f64],
    rgb: &[[f32; 3]],
    n: usize,
    need: &[Vec<usize>; 2],
    turn: &[f64],
) -> [Vec<usize>; 2] {
    let k1 = K + 1;
    let side = |a: &[f64], s: usize| -> Vec<f64> {
        let mut out = vec![0.0; n * k1];
        for i in 0..n {
            for k in 0..k1 {
                out[i * k1 + k] = a[i * ROW + col(s, k)];
            }
        }
        out
    };
    let sides = [side(track, 0), side(track, 1)];
    let ls = [side(line, 0), side(line, 1)];
    let mut firsts = [vec![f64::NAN; n], vec![f64::NAN; n]];
    let mut bylines = [vec![false; n], vec![false; n]];
    let mut ats = [vec![0.0; n * k1], vec![0.0; n * k1]];
    let (w_in, w_out) = ((0.75 / DS) as usize, (1.0 / DS) as usize);
    for s in 0..2 {
        let dif = differs(rgb, n, s);
        let (a, l) = (&sides[s], &ls[s]);
        for i in 0..n {
            let r = i * k1;
            let mut ca = vec![0.0; k1 + 1];
            let mut co = vec![0.0; k1 + 1];
            for k in 0..k1 {
                ca[k + 1] = ca[k] + a[r + k];
                let other = (1.0 - a[r + k]) * if l[r + k] < 0.3 { 1.0 } else { 0.0 };
                co[k + 1] = co[k] + other;
            }
            let (mut fl, mut fs) = (k1, k1);
            for k in 0..k1 {
                let at_line = if k >= 2 {
                    l[r + k - 1].max(l[r + k - 2])
                } else {
                    0.0
                };
                let at_edge = at_line * dif[r + k];
                let lo = (k + 1).saturating_sub(w_in);
                let hi = (k + 1 + w_out).min(k1);
                let stop = ca[k + 1] - ca[lo] >= w_in as f64 - 0.5
                    && co[hi] - co[k + 1] >= w_out as f64 - 0.5;
                ats[s][r + k] = at_edge.max(if stop { STOP_W } else { 0.0 });
                if k >= need[s][i] {
                    if at_edge > 0.5 && fl == k1 {
                        fl = k;
                    }
                    if stop && fs == k1 {
                        fs = k;
                    }
                }
            }
            let first = fl.min(fs);
            firsts[s][i] = if first <= K { first as f64 } else { f64::NAN };
            bylines[s][i] = fl <= fs;
        }
    }
    // a profile that misses the line (a gap in the paint, a car on it) takes its neighbours' line
    let mut fill = [firsts[0].clone(), firsts[1].clone()];
    for s in 0..2 {
        for t in 0..n {
            if !firsts[s][t].is_nan() {
                continue;
            }
            let nb: Vec<f64> = (0..=2 * FILL)
                .map(|d| firsts[s][(t + n * (FILL / n + 1) + d - FILL) % n])
                .filter(|v| !v.is_nan())
                .collect();
            if nb.len() >= 2 {
                fill[s][t] = median(&nb).max(need[s][t] as f64);
            }
        }
    }
    let found = [
        fill[0].iter().map(|v| !v.is_nan()).collect::<Vec<_>>(),
        fill[1].iter().map(|v| !v.is_nan()).collect::<Vec<_>>(),
    ];
    let both: Vec<f64> = (0..n)
        .filter(|&t| {
            !firsts[0][t].is_nan() && !firsts[1][t].is_nan() && bylines[0][t] && bylines[1][t]
        })
        .map(|t| firsts[0][t] + firsts[1][t])
        .collect();
    let w0 = if both.len() > 20 {
        median(&both) * DS
    } else {
        12.0
    };
    let mut scs: [Vec<Vec<f64>>; 2] = [Vec::new(), Vec::new()];
    for s in 0..2 {
        for t in 0..n {
            let r = t * k1;
            let g = if found[s][t] {
                fill[s][t]
            } else {
                (K + 1) as f64
            };
            let mut acc = 0.0;
            let row: Vec<f64> = (0..k1)
                .map(|k| {
                    let a = sides[s][r + k];
                    let before = (k as f64) <= g;
                    acc += if before { G_ASPH * a } else { 0.0 }
                        - BAD * (1.0 - a) * (1.0 - ls[s][r + k]);
                    let mut v = acc + LINE_W * ats[s][r + k] - NEAR * k as f64;
                    if k < need[s][t] {
                        v -= 1e4;
                    }
                    v
                })
                .collect();
            scs[s].push(row);
        }
    }
    let mut paths = [dp(&scs[0], turn), dp(&scs[1], turn)];
    // where no painted line marks the edge, not further out than the usual width; a side marked by a
    // line (it may be wider than usual) doesn't squeeze the other one
    for _ in 0..2 {
        for s in 0..2 {
            let o = 1 - s;
            let pen_rows: Vec<Vec<f64>> = (0..n)
                .map(|t| {
                    let mut other = paths[o][t] as f64 * DS;
                    if found[o][t] && bylines[o][t] {
                        other = other.min(w0 / 2.0);
                    }
                    let cap = (((w0 + CAP) - other) / DS).clamp(0.0, K as f64) as usize;
                    let cap = cap.max(need[s][t]);
                    let free = found[s][t] && bylines[s][t];
                    (0..k1)
                        .map(|k| {
                            scs[s][t][k]
                                - if free {
                                    0.0
                                } else {
                                    k.saturating_sub(cap) as f64 * 2.0
                                }
                        })
                        .collect()
                })
                .collect();
            paths[s] = dp(&pen_rows, turn);
        }
    }
    paths
}

/// Median of 5 then mean of 5 along the track; in tight corners only a median of 3.
fn smooth(w: &[f64], turn: &[f64]) -> Vec<f64> {
    let n = w.len();
    let idx = |i: usize, r: usize| (0..=2 * r).map(move |d| (i + n * (r / n + 1) + d - r) % n);
    let med: Vec<f64> = (0..n)
        .map(|i| median(&idx(i, SMOOTH).map(|j| w[j]).collect::<Vec<_>>()))
        .collect();
    (0..n)
        .map(|i| {
            let tight = idx(i, SMOOTH).map(|j| turn[j]).sum::<f64>() > TIGHT;
            if tight {
                median(&idx(i, 1).map(|j| w[j]).collect::<Vec<_>>())
            } else {
                idx(i, SMOOTH).map(|j| med[j]).sum::<f64>() / (2 * SMOOTH + 1) as f64
            }
        })
        .collect()
}

/// Per side, per profile: the sample index the edge must reach so every lap fits (the less extreme
/// lap where they differ: an off on one lap doesn't widen the track).
fn lap_need(prof: &Profiles, laps: &[Vec<Xy>], margin: f64) -> [Vec<usize>; 2] {
    let n = prof.len();
    let grid_pts: Vec<Xy> = prof.c.clone();
    let mut out: [Vec<f64>; 2] = [vec![f64::INFINITY; n], vec![f64::INFINITY; n]];
    for lap in laps {
        let (mut l, mut r) = (vec![0.0f64; n], vec![0.0f64; n]);
        for p in lap {
            let (mut bi, mut bd) = (0, f64::INFINITY);
            for (i, c) in grid_pts.iter().enumerate() {
                let d = c.dist2(*p);
                if d < bd {
                    bd = d;
                    bi = i;
                }
            }
            if bd.sqrt() >= HALF {
                continue;
            }
            let off = p.sub(prof.c[bi]).dot(prof.n[bi]);
            l[bi] = l[bi].max(off.max(0.0));
            r[bi] = r[bi].max((-off).max(0.0));
        }
        for i in 0..n {
            out[0][i] = out[0][i].min(l[i]);
            out[1][i] = out[1][i].min(r[i]);
        }
    }
    let to_k = |m: f64| -> usize {
        let m = if m.is_finite() { m } else { 0.0 };
        let v = ((m + if m > 0.0 { margin } else { 0.0 }) / DS).ceil();
        v.clamp(0.0, K as f64) as usize
    };
    [
        out[0].iter().map(|&m| to_k(m)).collect(),
        out[1].iter().map(|&m| to_k(m)).collect(),
    ]
}

/// Everything measured, per profile.
pub struct Measured {
    pub prof: Profiles,
    pub wl: Vec<f64>,
    pub wr: Vec<f64>,
    pub rgb: Vec<[f32; 3]>,
    pub line: Vec<f64>,
}

/// The edges from sampled strips. `laps` in the frame; the edges must contain them.
pub fn measure_strips(prof: Profiles, rgb: Vec<[f32; 3]>, laps: &[Vec<Xy>]) -> Measured {
    let n = prof.len();
    let line = lines(&rgb, n);
    let track = asphalt(&rgb, n);
    let mut need = if laps.is_empty() {
        [vec![0; n], vec![0; n]]
    } else {
        lap_need(&prof, laps, LAP_MARGIN)
    };
    if !laps.is_empty() {
        // on a kerb (no asphalt under the lap) the car's center may be past the edge
        let loose = lap_need(&prof, laps, KERB_MARGIN);
        let h = (0.5 / DS) as i64;
        for s in 0..2 {
            for t in 0..n {
                if need[s][t] == 0 {
                    continue;
                }
                let mean = (-h..=h)
                    .map(|d| {
                        let k = (need[s][t] as i64 + d).clamp(0, K as i64) as usize;
                        track[t * ROW + col(s, k)]
                    })
                    .sum::<f64>()
                    / (2 * h + 1) as f64;
                if mean < 0.5 {
                    need[s][t] = loose[s][t];
                }
            }
        }
    }
    let paths = edges(&track, &line, &rgb, n, &need, &prof.turn);
    let mut w = [0, 1].map(|s| {
        smooth(
            &paths[s].iter().map(|&k| k as f64 * DS).collect::<Vec<_>>(),
            &prof.turn,
        )
    });
    for s in 0..2 {
        for t in 0..n {
            w[s][t] = w[s][t].max(need[s][t] as f64 * DS);
        }
    }
    let [wl, wr] = w;
    Measured {
        prof,
        wl,
        wr,
        rgb,
        line,
    }
}

/// The whole build: OSM, guide, imagery, edges, kerbs.
pub fn run(
    req: &Request,
    http: &dyn Http,
    store: &dyn EdgesStore,
    progress: &dyn Fn(Progress),
    opts: &Options,
) -> Result<TrackEdges, Error> {
    let first = req
        .laps
        .first()
        .filter(|l| l.len() >= 50)
        .ok_or(Error::NoLaps)?;
    let frame = Frame::new(first[0]);
    let bbox = Bbox::around(first, 300.0);
    progress(Progress {
        stage: Stage::Osm,
        done: 0,
        total: 1,
    });
    let xml = osm::fetch(req.iracing_track_id, &bbox, http, store, opts)?;
    let ways = osm::parse(&xml)?;
    let osm_pts = osm::raceway_points(&ways, &frame, 1.0);
    if osm_pts.is_empty() {
        return Err(Error::Osm("no raceway near the lap".into()));
    }
    progress(Progress {
        stage: Stage::Osm,
        done: 1,
        total: 1,
    });
    let (guide, _snapped) = guide::from_lap(first, &frame, &osm_pts);
    let prof = Profiles::new(&guide);
    let n = prof.len();
    let laps: Vec<Vec<Xy>> = req
        .laps
        .iter()
        .map(|l| l.iter().step_by(3).map(|p| frame.to_xy(*p)).collect())
        .collect();
    let center = frame.to_ll(prof.c[0]);
    let source = imagery::choose(center, http, store, opts)?;
    let Some(src) = source else {
        let need = lap_need(&prof, &laps, LAP_MARGIN);
        let wl: Vec<f64> = (0..n)
            .map(|t| (DEFAULT_W / 2.0).max(need[0][t] as f64 * DS))
            .collect();
        let wr: Vec<f64> = (0..n)
            .map(|t| (DEFAULT_W / 2.0).max(need[1][t] as f64 * DS))
            .collect();
        let credit = format!(
            "no free aerial imagery here: a default {DEFAULT_W:.0} m width around the OSM line, not measured"
        );
        return Ok(finish(
            req,
            &frame,
            &prof,
            &wl,
            &wr,
            None,
            Status::Default,
            "none",
            &credit,
        ));
    };
    let pts: Vec<(f64, f64)> = (0..n)
        .flat_map(|i| (0..ROW).map(move |j| (i, j)))
        .map(|(i, j)| to_px(frame.to_ll(prof.point(i, j)), src.zoom))
        .collect();
    let rgb = imagery::sample(src, &pts, http, store, opts, progress)?;
    progress(Progress {
        stage: Stage::Measuring,
        done: 0,
        total: 1,
    });
    let m = measure_strips(prof, rgb, &laps);
    Ok(finish(
        req,
        &frame,
        &m.prof,
        &m.wl,
        &m.wr,
        Some(&m),
        Status::Measured,
        src.id,
        src.credit,
    ))
}

#[allow(clippy::too_many_arguments)]
fn finish(
    req: &Request,
    frame: &Frame,
    prof: &Profiles,
    wl: &[f64],
    wr: &[f64],
    m: Option<&Measured>,
    status: Status,
    source: &str,
    credit: &str,
) -> TrackEdges {
    let n = prof.len();
    let left: Vec<Xy> = (0..n)
        .map(|i| prof.c[i].add(prof.n[i].scale(wl[i])))
        .collect();
    let right: Vec<Xy> = (0..n)
        .map(|i| prof.c[i].sub(prof.n[i].scale(wr[i])))
        .collect();
    let center: Vec<Xy> = (0..n).map(|i| left[i].add(right[i]).scale(0.5)).collect();
    let (left_ok, right_ok, kerbs) = match m {
        Some(m) => {
            let [l, r] = kerbs::confidence(&m.line, n, wl, wr);
            (
                l,
                r,
                kerbs::kerbs(&m.rgb, prof, wl, wr, frame, &left, &right),
            )
        }
        None => (vec![false; n], vec![false; n], Vec::new()),
    };
    let ll = |v: &[Xy]| v.iter().map(|p| frame.to_ll(*p)).collect::<Vec<LatLon>>();
    let widths: Vec<f64> = (0..n).map(|i| wl[i] + wr[i]).collect();
    TrackEdges {
        format_version: FORMAT_VERSION,
        iracing_track_id: req.iracing_track_id,
        config_label: req.config_label.clone(),
        built_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        status,
        centerline: ll(&center),
        left: ll(&left),
        right: ll(&right),
        left_ok,
        right_ok,
        kerbs,
        source: source.to_string(),
        credit: credit.to_string(),
        median_width_m: median(&widths) as f32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A straight 2 km out-and-back loop is awkward; a big circle is a fine test track.
    fn circle(r: f64, n: usize) -> Vec<Xy> {
        (0..n)
            .map(|i| {
                let a = i as f64 / n as f64 * std::f64::consts::TAU;
                Xy::new(r * a.cos(), r * a.sin())
            })
            .collect()
    }

    /// Strips for a track `half_l` / `half_r` meters each side: asphalt, a white line at the edge, grass.
    fn strips(n: usize, half_l: f64, half_r: f64) -> Vec<[f32; 3]> {
        let mut rgb = vec![[0.0f32; 3]; n * ROW];
        for i in 0..n {
            for j in 0..ROW {
                let off = -HALF + j as f64 * DS;
                let e = if off >= 0.0 { half_l } else { half_r };
                let a = off.abs();
                rgb[i * ROW + j] = if a < e - 0.15 {
                    [0.42, 0.43, 0.45] // asphalt
                } else if a < e + 0.15 {
                    [0.92, 0.92, 0.92] // white line
                } else {
                    [0.25, 0.42, 0.18] // grass
                };
            }
        }
        rgb
    }

    #[test]
    fn profiles_on_a_circle() {
        let p = Profiles::new(&circle(200.0, 2000));
        assert_eq!(p.len(), 252); // 1256.6 m / 5
        // left normal of a counter-clockwise circle points inward
        assert!((p.n[0].dot(p.c[0].scale(-1.0 / 200.0)) - 1.0).abs() < 1e-3);
        let per = 5.0 / 200.0;
        // profile 0 follows the loop's last, shorter step (1.6 m here): the prototype does the same
        let bad: Vec<_> = p
            .turn
            .iter()
            .enumerate()
            .skip(1)
            .filter(|(_, t)| (*t - per).abs() >= 1e-3)
            .collect();
        assert!(bad.is_empty(), "{bad:?}");
        assert!(p.turn[0] < per);
    }

    #[test]
    fn measures_a_painted_track() {
        let prof = Profiles::new(&circle(200.0, 2000));
        let n = prof.len();
        let m = measure_strips(prof, strips(n, 6.0, 5.0), &[]);
        let ml = median(&m.wl);
        let mr = median(&m.wr);
        // the edge sits just outside the white line (its far side)
        assert!((ml - 6.25).abs() <= 0.25, "left {ml}");
        assert!((mr - 5.25).abs() <= 0.25, "right {mr}");
    }

    #[test]
    fn asphalt_without_a_line_ends_at_the_grass() {
        let prof = Profiles::new(&circle(200.0, 2000));
        let n = prof.len();
        let mut rgb = strips(n, 6.0, 6.0);
        for p in rgb.iter_mut() {
            if *p == [0.92, 0.92, 0.92] {
                *p = [0.42, 0.43, 0.45]; // no paint: asphalt runs straight into the grass
            }
        }
        let m = measure_strips(prof, rgb, &[]);
        assert!((median(&m.wl) - 6.0).abs() <= 0.5, "{}", median(&m.wl));
    }

    #[test]
    fn laps_must_fit_inside() {
        let prof = Profiles::new(&circle(200.0, 2000));
        let n = prof.len();
        // the lap runs 7 m left of the guide on asphalt; the painted edge is at 6 m and grass beyond
        let mut rgb = strips(n, 6.0, 5.0);
        for i in 0..n {
            for j in 0..ROW {
                let off = -HALF + j as f64 * DS;
                if (6.2..9.0).contains(&off) {
                    rgb[i * ROW + j] = [0.42, 0.43, 0.45];
                }
            }
        }
        let lap: Vec<Xy> = circle(193.0, 3000); // 7 m inside the circle = 7 m left
        let m = measure_strips(prof, rgb, &[lap]);
        assert!(
            m.wl.iter().all(|&w| w >= 7.0),
            "{}",
            m.wl.iter().cloned().fold(f64::MAX, f64::min)
        );
    }

    #[test]
    fn dp_prefers_the_steady_line() {
        // one profile has a stray peak far out: the path stays on the steady column
        let mut sc = vec![vec![0.0; 41]; 10];
        for row in sc.iter_mut() {
            row[20] = 5.0;
        }
        sc[5][40] = 30.0;
        let p = dp(&sc, &[0.0; 10]);
        assert!(p.iter().all(|&k| k == 20), "{p:?}");
    }
}
