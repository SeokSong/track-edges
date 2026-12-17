//! The guide line: the lap picks the layout, OSM centers it.

use std::collections::HashMap;

use crate::LatLon;
use crate::geo::{Frame, Xy};

/// A lap point closer than this to an OSM centerline moves onto it.
const SNAP: f64 = 12.0;
/// Lap points closer together than this are skipped (the lap comes at ~60 Hz).
const MIN_GAP: f64 = 2.0;
/// Smoothing: a mean over +-5 points of the 1 m resampled line.
const SMOOTH_K: usize = 5;

/// Nearest-point lookup in a grid of SNAP-sized cells.
pub struct Grid {
    cells: HashMap<(i64, i64), Vec<Xy>>,
    size: f64,
}

impl Grid {
    pub fn new(pts: &[Xy], size: f64) -> Grid {
        let mut cells: HashMap<(i64, i64), Vec<Xy>> = HashMap::new();
        for p in pts {
            cells.entry(Self::key(*p, size)).or_default().push(*p);
        }
        Grid { cells, size }
    }
    fn key(p: Xy, size: f64) -> (i64, i64) {
        ((p.x / size).floor() as i64, (p.y / size).floor() as i64)
    }
    /// The nearest point within `size` meters (it may miss a point further than that).
    pub fn nearest(&self, p: Xy) -> Option<(Xy, f64)> {
        let (cx, cy) = Self::key(p, self.size);
        let mut best: Option<(Xy, f64)> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for q in self.cells.get(&(cx + dx, cy + dy)).into_iter().flatten() {
                    let d = q.dist2(p);
                    if best.is_none_or(|(_, b)| d < b) {
                        best = Some((*q, d));
                    }
                }
            }
        }
        best.map(|(q, d)| (q, d.sqrt()))
    }
}

/// The lap as a closed guide line in the frame: each point moved onto the nearest OSM centerline (within
/// 12 m), resampled every 1 m, smoothed over +-5 m. Returns the line and the share of points snapped.
pub fn from_lap(lap: &[LatLon], frame: &Frame, osm: &[Xy]) -> (Vec<Xy>, f64) {
    let mut pts: Vec<Xy> = Vec::new();
    for p in lap {
        let q = frame.to_xy(*p);
        if pts.last().is_none_or(|l| l.dist2(q) >= MIN_GAP * MIN_GAP) {
            pts.push(q);
        }
    }
    let grid = Grid::new(osm, SNAP);
    let mut snapped = 0usize;
    let snap: Vec<Xy> = pts
        .iter()
        .map(|&p| match grid.nearest(p) {
            Some((q, d)) if d < SNAP => {
                snapped += 1;
                q
            }
            _ => p,
        })
        .collect();
    let share = if pts.is_empty() {
        0.0
    } else {
        snapped as f64 / pts.len() as f64
    };
    // a lap ends where it started: close the loop so smoothing does not jump at the line
    let mut snap = snap;
    if let (Some(&a), Some(&b)) = (snap.first(), snap.last())
        && a.dist2(b) > 0.0
    {
        snap.push(a);
    }
    (smooth_closed(&resample(&snap, 1.0)), share)
}

/// Points every `step` meters along the polyline.
pub fn resample(p: &[Xy], step: f64) -> Vec<Xy> {
    if p.len() < 2 {
        return p.to_vec();
    }
    let mut s = vec![0.0];
    for w in p.windows(2) {
        s.push(s.last().unwrap() + w[1].sub(w[0]).len());
    }
    let total = *s.last().unwrap();
    let mut out = Vec::new();
    let mut j = 0;
    let mut d = 0.0;
    while d < total {
        while j + 2 < s.len() && s[j + 1] < d {
            j += 1;
        }
        let seg = s[j + 1] - s[j];
        let t = if seg > 0.0 {
            ((d - s[j]) / seg).clamp(0.0, 1.0)
        } else {
            0.0
        };
        out.push(p[j].add(p[j + 1].sub(p[j]).scale(t)));
        d += step;
    }
    out
}

/// A running mean over +-SMOOTH_K points, wrapping around (the line is a loop).
fn smooth_closed(p: &[Xy]) -> Vec<Xy> {
    let n = p.len();
    if n <= 2 * SMOOTH_K {
        return p.to_vec();
    }
    (0..n)
        .map(|i| {
            let mut acc = Xy::default();
            for k in 0..=2 * SMOOTH_K {
                acc = acc.add(p[(i + n + k - SMOOTH_K) % n]);
            }
            acc.scale(1.0 / (2 * SMOOTH_K + 1) as f64)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_finds_the_nearest() {
        let pts: Vec<Xy> = (0..100).map(|i| Xy::new(f64::from(i), 0.0)).collect();
        let g = Grid::new(&pts, 12.0);
        let (q, d) = g.nearest(Xy::new(40.3, 5.0)).unwrap();
        assert_eq!(q, Xy::new(40.0, 0.0));
        assert!((d - (0.09f64 + 25.0).sqrt()).abs() < 1e-12);
        assert!(g.nearest(Xy::new(40.0, 40.0)).is_none());
    }

    #[test]
    fn lap_snaps_onto_osm_and_closes() {
        // a 100 m radius circle on OSM; the lap drives 3 m inside it
        let f = Frame::new(LatLon {
            lat: 50.0,
            lon: 6.0,
        });
        let circle = |r: f64, n: usize| -> Vec<Xy> {
            (0..n)
                .map(|i| {
                    let a = i as f64 / n as f64 * std::f64::consts::TAU;
                    Xy::new(r * a.cos(), r * a.sin())
                })
                .collect()
        };
        let osm = circle(100.0, 700);
        let lap: Vec<LatLon> = circle(97.0, 3000).into_iter().map(|p| f.to_ll(p)).collect();
        let (g, share) = from_lap(&lap, &f, &osm);
        assert_eq!(share, 1.0);
        // smoothing over +-5 m pulls a 100 m circle in by r * (1 - mean cos) = 5 cm; chords add a few mm
        for p in &g {
            assert!((p.len() - 99.95).abs() < 0.01, "{}", p.len());
        }
        assert!((g.len() as f64 - 628.0).abs() < 3.0, "{}", g.len());
    }

    #[test]
    fn resample_spacing() {
        let r = resample(
            &[Xy::new(0.0, 0.0), Xy::new(10.0, 0.0), Xy::new(10.0, 5.0)],
            1.0,
        );
        assert_eq!(r.len(), 15);
        assert_eq!(r[12], Xy::new(10.0, 2.0));
    }
}
