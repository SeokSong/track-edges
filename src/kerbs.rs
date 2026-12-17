//! Kerbs: just outside each edge, a band of red (or blue) and white blocks. A port of spike/kerbs.py.

use crate::geo::{Frame, Xy, median};
use crate::measure::{DS, K, Profiles, ROW, STEP};
use crate::{Kerb, Side};

const MIN_W: f64 = 0.6; // m
const MAX_W: f64 = 2.0; // m: a band still going at 2 m is painted runoff, not a kerb
const MIN_LEN: f64 = 12.0; // m along the track
const GAP: f64 = 8.0; // m along the track
const COLOR_SHARE: f64 = 0.15; // share of coloured samples in the band, over +-15 m
const INSIDE: f64 = 1.5; // m inside the edge where a kerb may start

/// (coloured: red or blue, white) per sample. The photos wash kerb red out to pink.
fn colours(p: [f32; 3]) -> (bool, bool) {
    let (r, g, b) = (f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
    let v = r.max(g).max(b);
    let sat = (v - r.min(g).min(b)) / v.max(1e-3);
    let red = r - g.max(b) > 0.08 && sat > 0.16;
    let blue = b - r.max(g) > 0.06 && sat > 0.16 && b > 0.35;
    let white = v > 0.66 && sat < 0.20;
    (red || blue, white)
}

/// A run of kerb colours across a profile: [first sample, last sample, coloured samples, all samples].
type Run = [i64; 4];

/// Per profile the kerb's (inner, outer) offset from the edge, meters; (0, 0) = none.
/// sign +1: left side (positive offsets), -1: right side.
fn side_kerbs(rgb: &[[f32; 3]], n: usize, edge_m: &[f64], sign: i64) -> (Vec<f64>, Vec<f64>) {
    let mut inner = vec![0.0; n];
    let mut outer = vec![0.0; n];
    let mut share = vec![0.0; n];
    let back = (INSIDE / DS) as i64;
    let out = (MAX_W / DS) as i64;
    // per profile: the edge's sample, the run nearest the edge with colour in it, and the run nearest
    // the edge of any kerb colour (white blocks included)
    let mut found: Vec<(i64, Option<Run>, Option<Run>)> = Vec::with_capacity(n);
    for i in 0..n {
        let e = K as i64 + sign * (edge_m[i] / DS).round_ties_even() as i64;
        let ks: Vec<i64> = (-back..=out)
            .map(|j| e + sign * j)
            .filter(|&k| (0..ROW as i64).contains(&k))
            .collect();
        // runs of kerb colours, gaps up to 0.25 m: [first sample, last sample, coloured, all]
        let mut coloured: Option<[i64; 4]> = None;
        let mut any: Option<[i64; 4]> = None;
        let mut cur: Option<[i64; 4]> = None;
        let mut gap = 0i64;
        let nearer = |r: [i64; 4], b: Option<[i64; 4]>| {
            b.is_none_or(|b| (r[0] - e).abs() < (b[0] - e).abs())
        };
        for k in ks.iter().map(|&k| Some(k)).chain(std::iter::once(None)) {
            let on = k.map(|k| {
                let (c, w) = colours(rgb[i * ROW + k as usize]);
                (c, c || w)
            });
            match (k, on) {
                (Some(k), Some((c, true))) => {
                    let cc = cur.get_or_insert([k, k, 0, 0]);
                    cc[1] = k;
                    cc[2] += i64::from(c);
                    cc[3] += 1;
                    gap = 0;
                }
                _ => {
                    if let Some(cc) = cur {
                        gap += 1;
                        if k.is_none() || gap as f64 * DS > 0.25 {
                            if cc[2] > 0 && nearer(cc, coloured) {
                                coloured = Some(cc);
                            }
                            if nearer(cc, any) {
                                any = Some(cc);
                            }
                            cur = None;
                            gap = 0;
                        }
                    }
                }
            }
        }
        found.push((e, coloured, any));
    }
    for i in 0..n {
        let (e, coloured, any) = found[i];
        // kerbs alternate colour along the track and profiles are 5 m apart: a profile can land on white
        // blocks only. Next to a coloured profile its white band is the kerb too.
        let beside = found[(i + n - 1) % n].1.is_some() || found[(i + 1) % n].1.is_some();
        let Some(b) = coloured.or(if beside { any } else { None }) else {
            continue;
        };
        if ((b[1] - e).abs() as f64) * DS >= MAX_W - DS {
            continue; // runs on: painted runoff
        }
        let x = ((b[0] - e) * sign) as f64 * DS;
        let y = ((b[1] - e) * sign) as f64 * DS;
        inner[i] = x.min(y);
        outer[i] = x.max(y) + DS;
        share[i] = b[2] as f64 / b[3] as f64;
    }
    let w = (15.0 / STEP) as usize;
    let wrap = |i: usize, d: usize, r: usize| (i + n * (r / n + 1) + d - r) % n;
    let sh: Vec<f64> = (0..n)
        .map(|i| (0..=2 * w).map(|d| share[wrap(i, d, w)]).sum::<f64>() / (2 * w + 1) as f64)
        .collect();
    let wd: Vec<f64> = (0..n).map(|i| outer[i] - inner[i]).collect();
    let wdm: Vec<f64> = (0..n)
        .map(|i| median(&(0..3).map(|d| wd[wrap(i, d, 1)]).collect::<Vec<_>>()))
        .collect();
    let on: Vec<bool> = (0..n)
        .map(|i| wdm[i] >= MIN_W && wdm[i] <= MAX_W && sh[i] >= COLOR_SHARE)
        .collect();
    let on = clean(&on, (MIN_LEN / STEP) as usize, (GAP / STEP) as usize);
    // a closed gap has no measurement: borrow the neighbours' (periodic linear interpolation)
    let good: Vec<usize> = (0..n)
        .filter(|&i| on[i] && outer[i] - inner[i] >= MIN_W)
        .collect();
    if !good.is_empty() {
        for arr in [&mut inner, &mut outer] {
            let known: Vec<(usize, f64)> = good.iter().map(|&i| (i, arr[i])).collect();
            for (i, v) in arr.iter_mut().enumerate() {
                if good.binary_search(&i).is_err() {
                    *v = interp_periodic(i, &known, n);
                }
            }
        }
    }
    for i in 0..n {
        if !on[i] {
            inner[i] = 0.0;
            outer[i] = 0.0;
        }
    }
    (inner, outer)
}

/// np.interp(x, xp, fp, period=n) for sorted xp.
fn interp_periodic(x: usize, known: &[(usize, f64)], n: usize) -> f64 {
    let after = known.partition_point(|&(i, _)| i < x);
    let (a, b) = if after == 0 || after == known.len() {
        let (l, f) = (known[known.len() - 1], known[0]);
        (
            (l.0 as f64 - if after == 0 { n as f64 } else { 0.0 }, l.1),
            (f.0 as f64 + if after == 0 { 0.0 } else { n as f64 }, f.1),
        )
    } else {
        let (l, r) = (known[after - 1], known[after]);
        ((l.0 as f64, l.1), (r.0 as f64, r.1))
    };
    if (b.0 - a.0).abs() < 1e-12 {
        return a.1;
    }
    a.1 + (b.1 - a.1) * (x as f64 - a.0) / (b.0 - a.0)
}

/// Runs of `val` as (start, length), the lap wrapping around (like the prototype's runs()).
fn runs(a: &[bool], val: bool) -> Vec<(usize, usize)> {
    let n = a.len();
    let Some(start) = (0..n).find(|&j| a[j] != val) else {
        return if n > 0 && a[0] == val {
            vec![(0, n)]
        } else {
            vec![]
        };
    };
    let mut out = Vec::new();
    let mut i = start;
    while i < start + n {
        if a[i % n] == val {
            let mut j = i;
            while j < start + n && a[j % n] == val {
                j += 1;
            }
            out.push((i % n, j - i));
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

/// Close gaps up to `gap` profiles, then drop runs shorter than `min_len`.
fn clean(on: &[bool], min_len: usize, gap: usize) -> Vec<bool> {
    let n = on.len();
    let mut on = on.to_vec();
    for (s, l) in runs(&on, false) {
        if l <= gap {
            for t in 0..l {
                on[(s + t) % n] = true;
            }
        }
    }
    for (s, l) in runs(&on, true) {
        if l < min_len {
            for t in 0..l {
                on[(s + t) % n] = false;
            }
        }
    }
    on
}

/// Index runs where mask is true, wrapping (a run over the lap's start stays whole).
fn index_runs(mask: &[bool]) -> Vec<Vec<usize>> {
    let n = mask.len();
    if mask.iter().all(|&m| m) {
        let mut all: Vec<usize> = (0..n).collect();
        all.push(0);
        return vec![all];
    }
    let start = mask.iter().position(|&m| !m).unwrap_or(0);
    let mut out = Vec::new();
    let mut cur = Vec::new();
    for t in start..=start + n {
        let i = t % n;
        if mask[i] {
            cur.push(i);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The kerbs along both edges, as lines in lat / lon.
pub fn kerbs(
    rgb: &[[f32; 3]],
    prof: &Profiles,
    wl: &[f64],
    wr: &[f64],
    frame: &Frame,
    left: &[Xy],
    right: &[Xy],
) -> Vec<Kerb> {
    let n = prof.len();
    let mut out = Vec::new();
    for (side, w, edge, sign) in [(Side::Left, wl, left, 1.0), (Side::Right, wr, right, -1.0)] {
        let (ki, ko) = side_kerbs(rgb, n, w, sign as i64);
        let mask: Vec<bool> = (0..n).map(|i| ko[i] - ki[i] > 0.0).collect();
        for run in index_runs(&mask) {
            let width = median(&run.iter().map(|&i| ko[i] - ki[i]).collect::<Vec<_>>());
            let points = run
                .iter()
                .map(|&i| frame.to_ll(edge[i].add(prof.n[i].scale(sign * (ki[i] + ko[i]) / 2.0))))
                .collect();
            out.push(Kerb {
                side,
                points,
                width_m: width as f32,
            });
        }
    }
    out
}

/// Per side, per profile: was there a white line at the edge we picked.
pub fn confidence(line: &[f64], n: usize, wl: &[f64], wr: &[f64]) -> [Vec<bool>; 2] {
    [(wl, 1i64), (wr, -1i64)].map(|(w, sign)| {
        (0..n)
            .map(|i| {
                let k = K as i64 + sign * (w[i] / DS).round_ties_even() as i64;
                (1..=3)
                    .map(|j| line[i * ROW + (k - sign * j).clamp(0, ROW as i64 - 1) as usize])
                    .fold(f64::MIN, f64::max)
                    >= 0.3
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_closes_small_gaps_and_drops_short_runs() {
        let on = [
            true, true, true, false, true, true, false, false, false, true, false, false,
        ];
        // the gap at 3 closes; the lone true at 9 is too short; the run 0..6 stays
        let c = clean(&on, 2, 1);
        assert_eq!(
            c,
            vec![
                true, true, true, true, true, true, false, false, false, false, false, false
            ]
        );
    }

    #[test]
    fn runs_wrap_around_the_lap() {
        let r = index_runs(&[true, false, false, true, true]);
        assert_eq!(r, vec![vec![3, 4, 0]]);
        assert_eq!(index_runs(&[true, true]), vec![vec![0, 1, 0]]);
    }

    #[test]
    fn periodic_interp_like_numpy() {
        let known = [(2usize, 10.0), (6usize, 30.0)];
        assert_eq!(interp_periodic(4, &known, 8), 20.0);
        // 7 sits between 6 (30) and 2 + 8 = 10 (10)
        assert_eq!(interp_periodic(7, &known, 8), 25.0);
        // 0 sits halfway between 6 - 8 = -2 (30) and 2 (10)
        assert_eq!(interp_periodic(0, &known, 8), 20.0);
    }

    #[test]
    fn finds_a_red_white_kerb_beyond_the_edge() {
        // 60 profiles, edge 5 m left; a 1 m red/white kerb right beyond it, then grass. Kerb blocks are
        // about 1 m long; profiles 5 m apart land on red or white, sometimes white twice in a row
        let n = 60;
        let mut rgb = vec![[0.25f32, 0.42, 0.18]; n * ROW];
        for i in 0..n {
            for j in 0..ROW {
                let off = -30.0 + j as f64 * DS;
                if off < 5.0 {
                    rgb[i * ROW + j] = [0.42, 0.43, 0.45];
                } else if off < 6.0 {
                    rgb[i * ROW + j] = if i % 2 == 0 {
                        [0.85, 0.25, 0.25]
                    } else {
                        [0.95, 0.95, 0.95]
                    };
                }
            }
        }
        let (ki, ko) = side_kerbs(&rgb, n, &vec![5.0; n], 1);
        assert!(
            (0..n).all(|i| (ki[i] - 0.0).abs() < 0.3 && (ko[i] - 1.0).abs() < 0.3),
            "{:?} {:?}",
            &ki[..4],
            &ko[..4]
        );
    }

    #[test]
    fn a_wide_painted_area_is_not_a_kerb() {
        let n = 60;
        let mut rgb = vec![[0.42f32, 0.43, 0.45]; n * ROW];
        for i in 0..n {
            for j in 0..ROW {
                if -30.0 + j as f64 * DS >= 5.0 {
                    rgb[i * ROW + j] = [0.85, 0.25, 0.25];
                }
            }
        }
        let (_, ko) = side_kerbs(&rgb, n, &vec![5.0; n], 1);
        assert!(ko.iter().all(|&v| v == 0.0));
    }
}
