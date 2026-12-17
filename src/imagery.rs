//! Free aerial imagery: which source covers a track, fetching tiles (through the store's cache),
//! and sampling the strips across the track. Each source's rules: md-notes/sources.md in the repo.

use std::collections::{HashMap, HashSet};

use crate::fetch::{parallel, with_retry};
use crate::geo::{R_MERC, from_px, lambert2008, to_px};
use crate::{EdgesStore, Error, Http, LatLon, Options, Progress, Stage};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A URL template with {z} {x} {y}.
    Xyz,
    /// WMS 1.1.1 GetMap in EPSG:3857, one 256 px image per tile.
    Wms,
    /// WMS in EPSG:3812 (Belgian Lambert 2008), a 4 x 4 tile block per request, turned into
    /// web-mercator tiles here: Wallonia's own EPSG:3857 output is shifted ~50 m at high zoom.
    Wms3812,
}

#[derive(Debug)]
pub struct Source {
    pub id: &'static str,
    pub kind: Kind,
    pub url: &'static str,
    /// WMS layers ("" for xyz).
    pub layers: &'static str,
    pub zoom: u8,
    /// (lon0, lat0, lon1, lat1) boxes it covers, roughly: the first tile is checked anyway.
    pub covers: &'static [(f64, f64, f64, f64)],
    pub credit: &'static str,
}

/// Most specific first: where boxes overlap, the first source with real imagery at the track wins.
pub const SOURCES: &[Source] = &[
    Source {
        id: "wal",
        kind: Kind::Wms3812,
        url: "https://geoservices.wallonie.be/arcgis/services/FDC/ORTHO_LAST/MapServer/WMSServer",
        layers: "0",
        zoom: 19,
        covers: &[(2.8, 49.45, 6.45, 50.85)],
        credit: "Source : Service public de Wallonie (SPW) - Orthophotos - Vues aériennes les plus récentes, CC BY 4.0",
    },
    Source {
        id: "pdok",
        kind: Kind::Xyz,
        url: "https://service.pdok.nl/hwh/luchtfotorgb/wmts/v1_0/Actueel_orthoHR/EPSG:3857/{z}/{x}/{y}.jpeg",
        layers: "",
        zoom: 19,
        covers: &[(3.2, 50.7, 7.3, 53.6)],
        credit: "PDOK Luchtfoto CC-BY",
    },
    Source {
        id: "nrw",
        kind: Kind::Wms,
        url: "https://www.wms.nrw.de/geobasis/wms_nw_dop",
        layers: "nw_dop_rgb",
        zoom: 19,
        covers: &[(5.8, 50.3, 9.5, 52.55)],
        credit: "Geobasis NRW",
    },
    Source {
        id: "rlp",
        kind: Kind::Wms,
        url: "https://geo4.service24.rlp.de/wms/rp_dop20.fcgi",
        layers: "rp_dop20",
        zoom: 19,
        covers: &[(6.1, 48.95, 8.55, 51.0)],
        credit: "©GeoBasis-DE / LVermGeoRP, dl-de/by-2-0",
    },
    Source {
        id: "bw",
        kind: Kind::Wms,
        url: "https://owsproxy.lgl-bw.de/owsproxy/ows/WMS_LGL-BW_ATKIS_DOP_20_C",
        layers: "IMAGES_DOP_20_RGB",
        zoom: 19,
        covers: &[(7.5, 47.5, 10.5, 49.8)],
        credit: "LGL-BW, dl-de/by-2-0",
    },
    Source {
        id: "sn",
        kind: Kind::Wms,
        url: "https://geodienste.sachsen.de/wms_geosn_dop-rgb/guest",
        layers: "sn_dop_020",
        zoom: 19,
        covers: &[(11.85, 50.15, 15.05, 51.7)],
        credit: "GeoSN, dl-de/by-2-0",
    },
    Source {
        id: "basemap",
        kind: Kind::Xyz,
        url: "https://mapsneu.wien.gv.at/basemap/bmaporthofoto30cm/normal/google3857/{z}/{y}/{x}.jpeg",
        layers: "",
        zoom: 19,
        covers: &[(9.5, 46.35, 17.2, 49.05)],
        credit: "Datenquelle: basemap.at",
    },
    Source {
        id: "ign",
        kind: Kind::Xyz,
        url: "https://data.geopf.fr/wmts?SERVICE=WMTS&REQUEST=GetTile&VERSION=1.0.0&LAYER=ORTHOIMAGERY.ORTHOPHOTOS&STYLE=normal&TILEMATRIXSET=PM&TILEMATRIX={z}&TILEROW={y}&TILECOL={x}&FORMAT=image/jpeg",
        layers: "",
        zoom: 19,
        covers: &[(-5.2, 41.3, 9.6, 51.1)],
        credit: "IGN Géoplateforme",
    },
    Source {
        id: "pnoa",
        kind: Kind::Xyz,
        url: "https://www.ign.es/wmts/pnoa-ma?SERVICE=WMTS&REQUEST=GetTile&VERSION=1.0.0&LAYER=OI.OrthoimageCoverage&STYLE=default&TILEMATRIXSET=GoogleMapsCompatible&TILEMATRIX={z}&TILEROW={y}&TILECOL={x}&FORMAT=image/jpeg",
        layers: "",
        zoom: 19,
        covers: &[(-9.4, 35.9, 4.4, 43.85), (-18.2, 27.6, -13.4, 29.5)],
        credit: "PNOA CC BY 4.0 scne.es",
    },
    Source {
        id: "gsi",
        kind: Kind::Xyz,
        url: "https://cyberjapandata.gsi.go.jp/xyz/seamlessphoto/{z}/{x}/{y}.jpg",
        layers: "",
        zoom: 18,
        covers: &[(122.9, 24.0, 146.0, 45.6)],
        credit: "地理院タイル",
    },
    Source {
        id: "nys",
        kind: Kind::Wms,
        url: "https://orthos.its.ny.gov/arcgis/services/wms/Latest/MapServer/WMSServer",
        // years 2025 .. 2022: the newest drawn last, on top
        layers: "3,2,1,0",
        zoom: 19,
        covers: &[(-79.8, 40.45, -71.8, 45.05)],
        credit: "NYS ITS Geospatial Services",
    },
];

impl Source {
    pub fn covers(&self, p: LatLon) -> bool {
        self.covers
            .iter()
            .any(|&(a, b, c, d)| p.lon >= a && p.lon <= c && p.lat >= b && p.lat <= d)
    }
}

/// The URL for a tile (xyz, wms) or a 4 x 4 block whose top-left tile is (x, y) (wms3812).
pub fn url(src: &Source, z: u8, x: u32, y: u32) -> String {
    match src.kind {
        Kind::Xyz => src
            .url
            .replace("{z}", &z.to_string())
            .replace("{x}", &x.to_string())
            .replace("{y}", &y.to_string()),
        Kind::Wms => {
            let size = 2.0 * R_MERC / f64::from(1u32 << z);
            let minx = -R_MERC + f64::from(x) * size;
            let maxy = R_MERC - f64::from(y) * size;
            wms(
                src,
                "EPSG:3857",
                (minx, maxy - size, minx + size, maxy),
                256,
                256,
            )
        }
        Kind::Wms3812 => {
            let b = block_3812(z, x, y);
            wms(src, "EPSG:3812", (b.x0, b.y0, b.x1, b.y1), b.w, b.h)
        }
    }
}

fn wms(
    src: &Source,
    srs: &str,
    (x0, y0, x1, y1): (f64, f64, f64, f64),
    w: usize,
    h: usize,
) -> String {
    let layers = crate::osm::form_encode(src.layers);
    let srs = crate::osm::form_encode(srs);
    format!(
        "{}?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&LAYERS={layers}&STYLES=&SRS={srs}&BBOX={x0},{y0},{x1},{y1}&WIDTH={w}&HEIGHT={h}&FORMAT=image%2Fjpeg",
        src.url
    )
}

/// The EPSG:3812 box (and pixel size) fetched for the 4 x 4 tile block at (bx, by).
#[derive(Debug, Clone, Copy)]
struct Block3812 {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    w: usize,
    h: usize,
}

/// The block's pixel centers in Lambert 2008, row by row (1024 x 1024).
fn block_lambert(z: u8, bx: u32, by: u32) -> Vec<(f64, f64)> {
    let mut out = Vec::with_capacity(1024 * 1024);
    for py in 0..1024u32 {
        for px in 0..1024u32 {
            let ll = from_px(
                f64::from(bx * 256 + px) + 0.5,
                f64::from(by * 256 + py) + 0.5,
                z,
            );
            out.push(lambert2008(ll));
        }
    }
    out
}

fn block_3812(z: u8, x: u32, y: u32) -> Block3812 {
    let (bx, by) = (x / 4 * 4, y / 4 * 4);
    // the corners and edge midpoints bound the block well (the projection bends little over 200 m)
    let mut pts = Vec::new();
    for i in 0..=8u32 {
        for j in [0u32, 1024] {
            pts.push((bx * 256 + i * 128, by * 256 + j));
            pts.push((bx * 256 + j, by * 256 + i * 128));
        }
    }
    let (mut x0, mut x1, mut y0, mut y1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for (px, py) in pts {
        let (lx, ly) = lambert2008(from_px(f64::from(px), f64::from(py), z));
        x0 = x0.min(lx);
        x1 = x1.max(lx);
        y0 = y0.min(ly);
        y1 = y1.max(ly);
    }
    let pad = 5.0;
    let (x0, x1, y0, y1) = (x0 - pad, x1 + pad, y0 - pad, y1 + pad);
    let w = 1100;
    let h = ((y1 - y0) / (x1 - x0) * 1100.0).round() as usize;
    Block3812 {
        x0,
        y0,
        x1,
        y1,
        w,
        h,
    }
}

/// A decoded 256 x 256 RGB tile, bytes.
pub type Tile = Vec<u8>;

/// A tile and its web-mercator (x, y).
type Placed = ((u32, u32), Tile);

fn decode_jpeg(bytes: &[u8]) -> Result<(Vec<u8>, usize, usize), String> {
    if bytes.len() < 3 || bytes[..3] != [0xff, 0xd8, 0xff] {
        let head = String::from_utf8_lossy(&bytes[..bytes.len().min(120)]).into_owned();
        return Err(format!("not a JPEG: {head:?}"));
    }
    let opts = zune_jpeg::zune_core::options::DecoderOptions::default()
        .jpeg_set_out_colorspace(zune_jpeg::zune_core::colorspace::ColorSpace::RGB);
    let mut d = zune_jpeg::JpegDecoder::new_with_options(bytes, opts);
    let px = d.decode().map_err(|e| format!("JPEG: {e:?}"))?;
    let (w, h) = d.dimensions().ok_or("JPEG without a size")?;
    Ok((px, w, h))
}

/// Server bytes for (z, x, y) (a block for wms3812): from the store, or downloaded and stored.
fn raw(
    src: &Source,
    z: u8,
    x: u32,
    y: u32,
    http: &dyn Http,
    store: &dyn EdgesStore,
    opts: &Options,
) -> Result<Vec<u8>, Error> {
    if let Some(b) = store.get_tile(src.id, z, x, y).map_err(Error::Store)? {
        return Ok(b);
    }
    let u = url(src, z, x, y);
    let b = with_retry(opts, || http.get(&u))
        .map_err(|e| Error::Imagery(format!("{} {z}/{x}/{y}: {e}", src.id)))?;
    // only real images are cached: an error page must not stick
    decode_jpeg(&b).map_err(|e| Error::Imagery(format!("{} {z}/{x}/{y}: {e}", src.id)))?;
    store.put_tile(src.id, z, x, y, &b).map_err(Error::Store)?;
    Ok(b)
}

/// Web-mercator tiles from one fetch unit: one tile, or the 16 tiles of a wms3812 block.
fn tiles_of(src: &Source, z: u8, x: u32, y: u32, bytes: &[u8]) -> Result<Vec<Placed>, Error> {
    let (px, w, h) =
        decode_jpeg(bytes).map_err(|e| Error::Imagery(format!("{} {z}/{x}/{y}: {e}", src.id)))?;
    if src.kind != Kind::Wms3812 {
        if w != 256 || h != 256 {
            return Err(Error::Imagery(format!(
                "{} {z}/{x}/{y}: {w} x {h} px, not 256",
                src.id
            )));
        }
        return Ok(vec![((x, y), px)]);
    }
    let b = block_3812(z, x, y);
    let (bx, by) = (x / 4 * 4, y / 4 * 4);
    let lam = block_lambert(z, bx, by);
    let mut out: Vec<((u32, u32), Tile)> = (0..16)
        .map(|i| ((bx + i % 4, by + i / 4), vec![0u8; 256 * 256 * 3]))
        .collect();
    let at = |xx: usize, yy: usize, c: usize| f64::from(px[(yy * w + xx) * 3 + c]);
    for py in 0..1024usize {
        for qx in 0..1024usize {
            let (lx, ly) = lam[py * 1024 + qx];
            let fx = ((lx - b.x0) / (b.x1 - b.x0) * w as f64 - 0.5).clamp(0.0, (w - 2) as f64);
            let fy = ((b.y1 - ly) / (b.y1 - b.y0) * h as f64 - 0.5).clamp(0.0, (h - 2) as f64);
            let (ix, iy) = (fx as usize, fy as usize);
            let (ax, ay) = (fx - ix as f64, fy - iy as f64);
            let t = &mut out[(py / 256) * 4 + qx / 256].1;
            for c in 0..3 {
                let v = at(ix, iy, c) * (1.0 - ax) * (1.0 - ay)
                    + at(ix + 1, iy, c) * ax * (1.0 - ay)
                    + at(ix, iy + 1, c) * (1.0 - ax) * ay
                    + at(ix + 1, iy + 1, c) * ax * ay;
                t[((py % 256) * 256 + qx % 256) * 3 + c] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    Ok(out)
}

/// The tile under a point, decoded: used to check that a source really has imagery there.
pub fn has_imagery(
    src: &Source,
    at: LatLon,
    http: &dyn Http,
    store: &dyn EdgesStore,
    opts: &Options,
) -> Result<bool, Error> {
    let (px, py) = to_px(at, src.zoom);
    let (x, y) = ((px / 256.0) as u32, (py / 256.0) as u32);
    let (fx, fy) = match src.kind {
        Kind::Wms3812 => (x / 4 * 4, y / 4 * 4),
        _ => (x, y),
    };
    let bytes = match raw(src, src.zoom, fx, fy, http, store, opts) {
        Ok(b) => b,
        Err(Error::Imagery(_)) => return Ok(false), // no tile there (404, error page): not this source
        Err(e) => return Err(e),
    };
    let tiles = tiles_of(src, src.zoom, fx, fy, &bytes)?;
    let t = &tiles
        .iter()
        .find(|(k, _)| *k == (x, y))
        .ok_or(Error::Imagery("tile missing from its block".into()))?
        .1;
    Ok(looks_real(t))
}

/// Outside coverage the servers answer white, black or one flat colour: a real photo varies.
pub fn looks_real(t: &[u8]) -> bool {
    let v: Vec<f64> = t
        .chunks(3)
        .map(|p| f64::from(*p.iter().max().unwrap_or(&0)) / 255.0)
        .collect();
    let mean = v.iter().sum::<f64>() / v.len() as f64;
    let var = v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / v.len() as f64;
    var.sqrt() > 0.02 && mean < 0.97 && mean > 0.03
}

/// The first source that covers the point and has a real photo there.
pub fn choose(
    at: LatLon,
    http: &dyn Http,
    store: &dyn EdgesStore,
    opts: &Options,
) -> Result<Option<&'static Source>, Error> {
    for s in SOURCES.iter().filter(|s| s.covers(at)) {
        if has_imagery(s, at, http, store, opts)? {
            return Ok(Some(s));
        }
    }
    Ok(None)
}

/// Colours at global web-mercator pixel positions (bilinear), RGB 0..1, fetching the tiles they need.
pub fn sample(
    src: &Source,
    pts: &[(f64, f64)],
    http: &dyn Http,
    store: &dyn EdgesStore,
    opts: &Options,
    progress: &dyn Fn(Progress),
) -> Result<Vec<[f32; 3]>, Error> {
    let z = src.zoom;
    let mut need: HashSet<(u32, u32)> = HashSet::new();
    for &(px, py) in pts {
        let (ix, iy) = (
            (px - 0.5).floor().max(0.0) as u32,
            (py - 0.5).floor().max(0.0) as u32,
        );
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            need.insert(((ix + dx) / 256, (iy + dy) / 256));
        }
    }
    // fetch units: tiles, or 4 x 4 blocks for wms3812
    let mut units: Vec<(u32, u32)> = match src.kind {
        Kind::Wms3812 => need
            .iter()
            .map(|&(x, y)| (x / 4 * 4, y / 4 * 4))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect(),
        _ => need.iter().copied().collect(),
    };
    units.sort_unstable();
    let total = units.len();
    progress(Progress {
        stage: Stage::Imagery,
        done: 0,
        total,
    });
    let got = parallel(
        &units,
        opts.workers,
        |&(x, y)| {
            let b = raw(src, z, x, y, http, store, opts)?;
            let mut t = tiles_of(src, z, x, y, &b)?;
            t.retain(|(k, _)| need.contains(k));
            Ok::<_, Error>(t)
        },
        |done| {
            progress(Progress {
                stage: Stage::Imagery,
                done,
                total,
            })
        },
    )?;
    let tiles: HashMap<(u32, u32), Tile> = got.into_iter().flatten().collect();
    let pixel = |x: u32, y: u32| -> [f32; 3] {
        match tiles.get(&(x / 256, y / 256)) {
            Some(t) => {
                let i = (((y % 256) * 256 + x % 256) * 3) as usize;
                [
                    f32::from(t[i]) / 255.0,
                    f32::from(t[i + 1]) / 255.0,
                    f32::from(t[i + 2]) / 255.0,
                ]
            }
            None => [0.0; 3],
        }
    };
    Ok(pts
        .iter()
        .map(|&(px, py)| {
            let (fx, fy) = ((px - 0.5).max(0.0), (py - 0.5).max(0.0));
            let (ix, iy) = (fx.floor() as u32, fy.floor() as u32);
            let (ax, ay) = ((fx - f64::from(ix)) as f32, (fy - f64::from(iy)) as f32);
            let (a, b, c, d) = (
                pixel(ix, iy),
                pixel(ix + 1, iy),
                pixel(ix, iy + 1),
                pixel(ix + 1, iy + 1),
            );
            let mut out = [0f32; 3];
            for k in 0..3 {
                out[k] = a[k] * (1.0 - ax) * (1.0 - ay)
                    + b[k] * ax * (1.0 - ay)
                    + c[k] * (1.0 - ax) * ay
                    + d[k] * ax * ay;
            }
            out
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_match_the_prototype() {
        let ign = SOURCES.iter().find(|s| s.id == "ign").unwrap();
        assert!(url(ign, 19, 10, 20).contains("TILEMATRIX=19&TILEROW=20&TILECOL=10&"));
        let bm = SOURCES.iter().find(|s| s.id == "basemap").unwrap();
        assert!(url(bm, 19, 10, 20).ends_with("/google3857/19/20/10.jpeg"));
        let nys = SOURCES.iter().find(|s| s.id == "nys").unwrap();
        let u = url(nys, 19, 0, 0);
        assert!(
            u.contains("LAYERS=3%2C2%2C1%2C0&")
                && u.contains("SRS=EPSG%3A3857&")
                && u.contains("WIDTH=256&HEIGHT=256")
        );
        assert!(u.contains(&format!(
            "BBOX={},{},{},{}",
            -R_MERC,
            R_MERC - 2.0 * R_MERC / 524_288.0,
            -R_MERC + 2.0 * R_MERC / 524_288.0,
            R_MERC
        )));
    }

    #[test]
    fn wallonia_block_is_about_200_m_and_1100_px() {
        let wal = &SOURCES[0];
        let (px, py) = to_px(
            LatLon {
                lat: 50.44,
                lon: 5.97,
            },
            19,
        );
        let (x, y) = ((px / 256.0) as u32, (py / 256.0) as u32);
        let b = block_3812(19, x, y);
        assert_eq!(b.w, 1100);
        // 1024 px at zoom 19 and 50.44 N is 194.8 m; Lambert's grid turns 1.2 deg against the meridian at
        // 5.97 E, which widens the box by 194.8 * sin(1.2 deg) = 4.2 m; plus 5 m pad each side
        assert!((b.x1 - b.x0 - 209.0).abs() < 1.0, "{}", b.x1 - b.x0);
        assert!(b.h > 1000 && b.h < 1200);
        assert!(url(wal, 19, x, y).contains("SRS=EPSG%3A3812&"));
    }

    #[test]
    fn ids_and_zooms_fit_the_store_keys() {
        // promised in EdgesStore::get_tile: lsm-kv's 16-byte tile keys depend on it
        for s in SOURCES.iter() {
            assert!(
                !s.id.is_empty() && s.id.len() <= 7 && s.id.is_ascii(),
                "{}",
                s.id
            );
            assert!(s.zoom <= 24, "{} zoom {}", s.id, s.zoom);
        }
    }

    #[test]
    fn coverage_boxes() {
        let at = |lat, lon| {
            SOURCES
                .iter()
                .filter(|s| s.covers(LatLon { lat, lon }))
                .map(|s| s.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(at(50.44, 5.97)[0], "wal"); // Spa
        assert_eq!(at(47.22, 14.76), vec!["basemap"]); // Red Bull Ring
        assert_eq!(at(42.34, -76.93), vec!["nys"]); // Watkins Glen
        assert!(at(25.49, 51.45).is_empty()); // Lusail
    }

    #[test]
    fn flat_tiles_are_not_real() {
        assert!(!looks_real(&vec![255u8; 256 * 256 * 3]));
        assert!(!looks_real(&vec![0u8; 256 * 256 * 3]));
        let noisy: Vec<u8> = (0..256 * 256 * 3)
            .map(|i| ((i * 7919) % 200) as u8)
            .collect();
        assert!(looks_real(&noisy));
    }
}
