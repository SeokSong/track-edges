//! Coordinates: a local flat-earth frame in meters (private to track-edges: lsm-kv gets lat / lon),
//! web-mercator pixels, and Belgian Lambert 2008 for the Wallonia imagery.

use crate::LatLon;

/// Meters east / north of (lat0, lon0) on a flat earth. Fine over a race track (a few km).
#[derive(Debug, Clone, Copy)]
pub struct Frame {
    lat0: f64,
    lon0: f64,
    kx: f64,
    ky: f64,
}

/// A point in a [`Frame`], meters.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Xy {
    pub x: f64,
    pub y: f64,
}

impl Xy {
    pub fn new(x: f64, y: f64) -> Xy {
        Xy { x, y }
    }
    pub fn sub(self, o: Xy) -> Xy {
        Xy::new(self.x - o.x, self.y - o.y)
    }
    pub fn add(self, o: Xy) -> Xy {
        Xy::new(self.x + o.x, self.y + o.y)
    }
    pub fn scale(self, k: f64) -> Xy {
        Xy::new(self.x * k, self.y * k)
    }
    pub fn dot(self, o: Xy) -> f64 {
        self.x * o.x + self.y * o.y
    }
    pub fn len(self) -> f64 {
        self.x.hypot(self.y)
    }
    pub fn dist2(self, o: Xy) -> f64 {
        let d = self.sub(o);
        d.dot(d)
    }
}

impl Frame {
    pub fn new(origin: LatLon) -> Frame {
        let ky = 111_195.0;
        Frame {
            lat0: origin.lat,
            lon0: origin.lon,
            kx: ky * origin.lat.to_radians().cos(),
            ky,
        }
    }
    pub fn to_xy(self, p: LatLon) -> Xy {
        Xy::new((p.lon - self.lon0) * self.kx, (p.lat - self.lat0) * self.ky)
    }
    pub fn to_ll(self, p: Xy) -> LatLon {
        LatLon {
            lat: self.lat0 + p.y / self.ky,
            lon: self.lon0 + p.x / self.kx,
        }
    }
}

/// Global web-mercator pixel at zoom z (tile = pixel / 256).
pub fn to_px(p: LatLon, z: u8) -> (f64, f64) {
    let n = 256.0 * f64::from(1u32 << z);
    let x = (p.lon + 180.0) / 360.0 * n;
    let y = (1.0 - p.lat.to_radians().tan().asinh() / std::f64::consts::PI) / 2.0 * n;
    (x, y)
}

/// Inverse of [`to_px`].
pub fn from_px(x: f64, y: f64, z: u8) -> LatLon {
    let n = 256.0 * f64::from(1u32 << z);
    let lat = (std::f64::consts::PI * (1.0 - 2.0 * y / n))
        .sinh()
        .atan()
        .to_degrees();
    LatLon {
        lat,
        lon: x / n * 360.0 - 180.0,
    }
}

/// Half the web-mercator world width, meters (EPSG:3857).
pub const R_MERC: f64 = 20_037_508.342_789_244;

/// EPSG:3812 Belgian Lambert 2008 (Lambert conformal conic, 2 standard parallels, GRS80): (x, y) meters.
pub fn lambert2008(p: LatLon) -> (f64, f64) {
    let a = 6_378_137.0f64;
    let f = 1.0f64 / 298.257_222_101;
    let e = (2.0 * f - f * f).sqrt();
    let (p1, p2, p0, l0) = (
        49.833_333_333_3f64.to_radians(),
        51.166_666_666_7f64.to_radians(),
        50.797_815f64.to_radians(),
        4.359_215_833f64.to_radians(),
    );
    let m = |p: f64| p.cos() / (1.0 - (e * p.sin()).powi(2)).sqrt();
    let t = |p: f64| {
        (std::f64::consts::FRAC_PI_4 - p / 2.0).tan()
            / ((1.0 - e * p.sin()) / (1.0 + e * p.sin())).powf(e / 2.0)
    };
    let n = (m(p1).ln() - m(p2).ln()) / (t(p1).ln() - t(p2).ln());
    let big_f = m(p1) / (n * t(p1).powf(n));
    let r0 = a * big_f * t(p0).powf(n);
    let r = a * big_f * t(p.lat.to_radians()).powf(n);
    let th = n * (p.lon.to_radians() - l0);
    (649_328.0 + r * th.sin(), 665_262.0 + r0 - r * th.cos())
}

/// Median of a slice (the mean of the two middle values for an even count, like numpy). Sorts a copy.
pub fn median(v: &[f64]) -> f64 {
    let mut s: Vec<f64> = v.to_vec();
    median_in_place(&mut s)
}

/// Median, sorting the given buffer.
pub fn median_in_place(s: &mut [f64]) -> f64 {
    if s.is_empty() {
        return f64::NAN;
    }
    s.sort_by(|a, b| a.total_cmp(b));
    let n = s.len();
    if n % 2 == 1 {
        s[n / 2]
    } else {
        (s[n / 2 - 1] + s[n / 2]) / 2.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPA: LatLon = LatLon {
        lat: 50.44,
        lon: 5.97,
    };

    #[test]
    fn frame_round_trip() {
        let f = Frame::new(SPA);
        let p = LatLon {
            lat: 50.4432,
            lon: 5.9611,
        };
        let q = f.to_ll(f.to_xy(p));
        assert!((p.lat - q.lat).abs() < 1e-12 && (p.lon - q.lon).abs() < 1e-12);
        // 0.001 degree north is 111.195 m
        let d = f.to_xy(LatLon {
            lat: SPA.lat + 0.001,
            lon: SPA.lon,
        });
        assert!((d.y - 111.195).abs() < 1e-9 && d.x.abs() < 1e-9);
    }

    #[test]
    fn mercator_matches_the_prototype() {
        // values from spike/common.py lonlat_to_px(5.97, 50.44, 19)
        let (x, y) = to_px(SPA, 19);
        assert!((x - 69_334_641.322_666_66).abs() < 1e-4, "{x}");
        assert!((y - 45_262_856.584_179_58).abs() < 1e-4, "{y}");
        let back = from_px(x, y, 19);
        assert!((back.lat - SPA.lat).abs() < 1e-10 && (back.lon - SPA.lon).abs() < 1e-10);
    }

    #[test]
    fn lambert_matches_the_prototype() {
        // spike/common.py lambert2008(50.44, 5.97)
        let (x, y) = lambert2008(SPA);
        assert!((x - 763_740.327_714_575_6).abs() < 1e-3, "{x}");
        assert!((y - 626_701.905_392_880_6).abs() < 1e-3, "{y}");
    }

    #[test]
    fn median_like_numpy() {
        assert_eq!(median(&[3.0, 1.0, 2.0]), 2.0);
        assert_eq!(median(&[4.0, 1.0, 2.0, 3.0]), 2.5);
        assert!(median(&[]).is_nan());
    }
}
