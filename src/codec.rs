//! TrackEdges as bytes, for the store. Little endian:
//!
//! ```text
//! "TEDG" layout:u8                      the byte layout (1); format_version is the method's version
//! format_version:u16 track_id:u32 config_label:str built_at:u64 status:u8
//! n:u32 centerline[n] left[n] right[n]  points: lat, lon as i32 in 1e-7 degree
//! left_ok, right_ok                     n bits each, ceil(n / 8) bytes
//! kerbs:u32 { side:u8 width_m:f32 m:u32 points[m] }
//! source:str credit:str median_width_m:f32
//! ```
//!
//! str = len:u32 then UTF-8.

use std::fmt;

use crate::{Kerb, LatLon, Side, Status, TrackEdges};

const MAGIC: &[u8; 4] = b"TEDG";
const LAYOUT: u8 = 1;
const SCALE: f64 = 1e7;

/// Why stored bytes are not edges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// Not edges at all.
    BadMagic,
    /// Written by a newer track-edges with another byte layout.
    UnknownLayout(u8),
    /// Ends early.
    Truncated,
    /// A value that cannot be (bad UTF-8, an unknown enum value, bytes left over).
    Invalid(&'static str),
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DecodeError::BadMagic => write!(f, "not track edges"),
            DecodeError::UnknownLayout(l) => write!(f, "unknown byte layout {l}"),
            DecodeError::Truncated => write!(f, "truncated"),
            DecodeError::Invalid(what) => write!(f, "invalid {what}"),
        }
    }
}

impl std::error::Error for DecodeError {}

pub fn encode(e: &TrackEdges) -> Vec<u8> {
    let n = e.centerline.len();
    let mut out = Vec::with_capacity(
        64 + n * 25
            + e.kerbs
                .iter()
                .map(|k| 9 + k.points.len() * 8)
                .sum::<usize>(),
    );
    out.extend_from_slice(MAGIC);
    out.push(LAYOUT);
    out.extend_from_slice(&e.format_version.to_le_bytes());
    out.extend_from_slice(&e.iracing_track_id.to_le_bytes());
    put_str(&mut out, &e.config_label);
    out.extend_from_slice(&e.built_at.to_le_bytes());
    out.push(match e.status {
        Status::Measured => 0,
        Status::Default => 1,
    });
    put_len(&mut out, n);
    for line in [&e.centerline, &e.left, &e.right] {
        debug_assert_eq!(line.len(), n);
        put_points(&mut out, &line[..n.min(line.len())]);
        // a short line (a bug upstream) is padded so the layout stays readable
        for _ in line.len()..n {
            put_points(&mut out, &[LatLon { lat: 0.0, lon: 0.0 }]);
        }
    }
    for ok in [&e.left_ok, &e.right_ok] {
        let mut bits = vec![0u8; n.div_ceil(8)];
        for (i, _) in ok.iter().take(n).enumerate().filter(|(_, b)| **b) {
            bits[i / 8] |= 1 << (i % 8);
        }
        out.extend_from_slice(&bits);
    }
    put_len(&mut out, e.kerbs.len());
    for k in &e.kerbs {
        out.push(match k.side {
            Side::Left => 0,
            Side::Right => 1,
        });
        out.extend_from_slice(&k.width_m.to_le_bytes());
        put_len(&mut out, k.points.len());
        put_points(&mut out, &k.points);
    }
    put_str(&mut out, &e.source);
    put_str(&mut out, &e.credit);
    out.extend_from_slice(&e.median_width_m.to_le_bytes());
    out
}

fn put_len(out: &mut Vec<u8>, n: usize) {
    out.extend_from_slice(
        &u32::try_from(n)
            .expect("fewer than 2^32 items")
            .to_le_bytes(),
    );
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    put_len(out, s.len());
    out.extend_from_slice(s.as_bytes());
}

fn put_points(out: &mut Vec<u8>, pts: &[LatLon]) {
    for p in pts {
        out.extend_from_slice(&((p.lat * SCALE).round() as i32).to_le_bytes());
        out.extend_from_slice(&((p.lon * SCALE).round() as i32).to_le_bytes());
    }
}

struct Reader<'a> {
    b: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], DecodeError> {
        if self.b.len() < n {
            return Err(DecodeError::Truncated);
        }
        let (head, rest) = self.b.split_at(n);
        self.b = rest;
        Ok(head)
    }
    fn arr<const N: usize>(&mut self) -> Result<[u8; N], DecodeError> {
        Ok(self.take(N)?.try_into().expect("N bytes"))
    }
    fn u8(&mut self) -> Result<u8, DecodeError> {
        Ok(self.arr::<1>()?[0])
    }
    fn u16(&mut self) -> Result<u16, DecodeError> {
        Ok(u16::from_le_bytes(self.arr()?))
    }
    fn u32(&mut self) -> Result<u32, DecodeError> {
        Ok(u32::from_le_bytes(self.arr()?))
    }
    fn u64(&mut self) -> Result<u64, DecodeError> {
        Ok(u64::from_le_bytes(self.arr()?))
    }
    fn f32(&mut self) -> Result<f32, DecodeError> {
        Ok(f32::from_le_bytes(self.arr()?))
    }
    /// A count of items at least `each` bytes long: checked against what is left before allocating.
    fn len(&mut self, each: usize) -> Result<usize, DecodeError> {
        let n = self.u32()? as usize;
        if n.saturating_mul(each) > self.b.len() {
            return Err(DecodeError::Truncated);
        }
        Ok(n)
    }
    fn str(&mut self) -> Result<String, DecodeError> {
        let n = self.len(1)?;
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| DecodeError::Invalid("UTF-8"))
    }
    fn points(&mut self, n: usize) -> Result<Vec<LatLon>, DecodeError> {
        let raw = self.take(n * 8)?;
        Ok(raw
            .as_chunks::<8>()
            .0
            .iter()
            .map(|c| LatLon {
                lat: f64::from(i32::from_le_bytes(c[..4].try_into().expect("4 bytes"))) / SCALE,
                lon: f64::from(i32::from_le_bytes(c[4..].try_into().expect("4 bytes"))) / SCALE,
            })
            .collect())
    }
    fn bits(&mut self, n: usize) -> Result<Vec<bool>, DecodeError> {
        let raw = self.take(n.div_ceil(8))?;
        Ok((0..n).map(|i| raw[i / 8] >> (i % 8) & 1 == 1).collect())
    }
}

pub fn decode(bytes: &[u8]) -> Result<TrackEdges, DecodeError> {
    let mut r = Reader { b: bytes };
    if r.take(4).map_err(|_| DecodeError::BadMagic)? != MAGIC {
        return Err(DecodeError::BadMagic);
    }
    match r.u8()? {
        LAYOUT => {}
        l => return Err(DecodeError::UnknownLayout(l)),
    }
    let format_version = r.u16()?;
    let iracing_track_id = r.u32()?;
    let config_label = r.str()?;
    let built_at = r.u64()?;
    let status = match r.u8()? {
        0 => Status::Measured,
        1 => Status::Default,
        _ => return Err(DecodeError::Invalid("status")),
    };
    let n = r.len(24)?;
    let centerline = r.points(n)?;
    let left = r.points(n)?;
    let right = r.points(n)?;
    let left_ok = r.bits(n)?;
    let right_ok = r.bits(n)?;
    let nk = r.len(9)?;
    let mut kerbs = Vec::with_capacity(nk);
    for _ in 0..nk {
        let side = match r.u8()? {
            0 => Side::Left,
            1 => Side::Right,
            _ => return Err(DecodeError::Invalid("kerb side")),
        };
        let width_m = r.f32()?;
        let m = r.len(8)?;
        kerbs.push(Kerb {
            side,
            points: r.points(m)?,
            width_m,
        });
    }
    let source = r.str()?;
    let credit = r.str()?;
    let median_width_m = r.f32()?;
    if !r.b.is_empty() {
        return Err(DecodeError::Invalid("trailing bytes"));
    }
    Ok(TrackEdges {
        format_version,
        iracing_track_id,
        config_label,
        built_at,
        status,
        centerline,
        left,
        right,
        left_ok,
        right_ok,
        kerbs,
        source,
        credit,
        median_width_m,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> TrackEdges {
        let line = |d: f64| {
            (0..11)
                .map(|i| LatLon {
                    lat: 50.4 + d + f64::from(i) * 1e-5,
                    lon: 5.97 - f64::from(i) * 2e-5,
                })
                .collect()
        };
        TrackEdges {
            format_version: crate::FORMAT_VERSION,
            iracing_track_id: 523,
            config_label: "Grand Prix Pits".into(),
            built_at: 1_797_000_000,
            status: Status::Measured,
            centerline: line(0.0),
            left: line(5e-5),
            right: line(-5e-5),
            left_ok: (0..11).map(|i| i % 3 != 0).collect(),
            right_ok: (0..11).map(|i| i < 9).collect(),
            kerbs: vec![
                Kerb {
                    side: Side::Left,
                    points: line(6e-5)[2..6].to_vec(),
                    width_m: 1.25,
                },
                Kerb {
                    side: Side::Right,
                    points: line(-6e-5)[7..].to_vec(),
                    width_m: 0.9,
                },
            ],
            source: "wal".into(),
            credit: "SPW (Wallonie)".into(),
            median_width_m: 11.5,
        }
    }

    #[test]
    fn round_trip_to_a_centimeter() {
        let e = sample();
        let d = decode(&encode(&e)).unwrap();
        let close = |a: &[LatLon], b: &[LatLon]| {
            a.len() == b.len()
                && a.iter().zip(b).all(|(p, q)| {
                    (p.lat - q.lat).abs() <= 0.6e-7 && (p.lon - q.lon).abs() <= 0.6e-7
                })
        };
        assert!(
            close(&d.centerline, &e.centerline)
                && close(&d.left, &e.left)
                && close(&d.right, &e.right)
        );
        assert!(e.kerbs.iter().zip(&d.kerbs).all(|(a, b)| a.side == b.side
            && a.width_m == b.width_m
            && close(&a.points, &b.points)));
        assert_eq!(
            (d.left_ok, d.right_ok),
            (e.left_ok.clone(), e.right_ok.clone())
        );
        assert_eq!(
            (
                d.format_version,
                d.iracing_track_id,
                d.config_label,
                d.built_at
            ),
            (e.format_version, 523, e.config_label.clone(), e.built_at)
        );
        assert_eq!(
            (d.status, d.source, d.credit, d.median_width_m),
            (
                e.status,
                e.source.clone(),
                e.credit.clone(),
                e.median_width_m
            )
        );
        // a decoded value encodes to the same bytes
        let once = decode(&encode(&e)).unwrap();
        assert_eq!(encode(&once), encode(&decode(&encode(&once)).unwrap()));
    }

    #[test]
    fn rejects_bad_bytes() {
        let b = encode(&sample());
        assert_eq!(decode(b"nope"), Err(DecodeError::BadMagic));
        assert_eq!(decode(&b[..b.len() - 1]), Err(DecodeError::Truncated));
        let mut v = b.clone();
        v[4] = 9;
        assert_eq!(decode(&v), Err(DecodeError::UnknownLayout(9)));
        let mut v = b.clone();
        v.push(0);
        assert_eq!(decode(&v), Err(DecodeError::Invalid("trailing bytes")));
        // a huge count fails cleanly instead of allocating
        let mut v = b[..5 + 2 + 4].to_vec();
        v.extend_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(decode(&v), Err(DecodeError::Truncated));
        for cut in 0..b.len() {
            assert!(decode(&b[..cut]).is_err());
        }
    }
}
