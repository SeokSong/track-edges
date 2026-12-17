//! OSM raceway centerlines from Overpass, cached through the store.
//!
//! Server: ovp.dresel.systems: free, no key, commercial use fine, at most 4 parallel queries per IP and
//! region, 429 = wait and retry. It has one database per region (Geofabrik extracts), no world one:
//! outside its region a query answers empty, not an error. So: the region the track is in first, then
//! the others, then a backup server. Data: ODbL, credit "© OpenStreetMap contributors".

use std::collections::HashMap;

use crate::fetch::with_retry;
use crate::geo::{Frame, Xy};
use crate::{EdgesStore, Error, Http, LatLon, Options};

const DRESEL: &str = "https://ovp.dresel.systems/api{}/interpreter";
const BACKUP: &str = "https://overpass.private.coffee/api/interpreter";

/// (endpoint suffix, lon0, lat0, lon1, lat1): roughly what each regional database holds.
const REGIONS: [(&str, f64, f64, f64, f64); 7] = [
    ("", -25.0, 34.0, 45.0, 72.0),
    ("-na", -170.0, 14.0, -50.0, 84.0),
    ("-ca", -120.0, 5.0, -60.0, 23.0),
    ("-sa", -82.0, -56.0, -34.0, 13.0),
    ("-as", 25.0, -12.0, 180.0, 82.0),
    ("-af", -26.0, -35.0, 52.0, 38.0),
    ("-oc", 110.0, -50.0, 180.0, 0.0),
];

/// Overpass endpoints to try, most likely first.
pub fn servers(at: LatLon) -> Vec<String> {
    let inside = |r: &&(&str, f64, f64, f64, f64)| {
        at.lon >= r.1 && at.lat >= r.2 && at.lon <= r.3 && at.lat <= r.4
    };
    let mut out: Vec<String> = REGIONS
        .iter()
        .filter(inside)
        .map(|r| DRESEL.replace("{}", r.0))
        .collect();
    for r in REGIONS.iter().filter(|r| !inside(r)) {
        out.push(DRESEL.replace("{}", r.0));
    }
    out.push(BACKUP.to_string());
    out
}

/// South, west, north, east, degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bbox {
    pub s: f64,
    pub w: f64,
    pub n: f64,
    pub e: f64,
}

impl Bbox {
    /// Around these points, `margin` meters wider on every side.
    pub fn around(points: &[LatLon], margin: f64) -> Bbox {
        let (mut s, mut w, mut n, mut e) = (90.0f64, 180.0f64, -90.0f64, -180.0f64);
        for p in points {
            s = s.min(p.lat);
            n = n.max(p.lat);
            w = w.min(p.lon);
            e = e.max(p.lon);
        }
        let dlat = margin / 111_195.0;
        let dlon = margin / (111_195.0 * ((s + n) / 2.0).to_radians().cos());
        // rounded out to 1e-4 degree so the query text is short and stable
        let r = |v: f64, up: bool| {
            if up {
                (v * 1e4).ceil() / 1e4
            } else {
                (v * 1e4).floor() / 1e4
            }
        };
        Bbox {
            s: r(s - dlat, false),
            w: r(w - dlon, false),
            n: r(n + dlat, true),
            e: r(e + dlon, true),
        }
    }
    pub fn center(&self) -> LatLon {
        LatLon {
            lat: (self.s + self.n) / 2.0,
            lon: (self.w + self.e) / 2.0,
        }
    }
}

pub fn query(b: &Bbox) -> String {
    let bb = format!("{},{},{},{}", b.s, b.w, b.n, b.e);
    format!(
        "[out:xml][timeout:60];(way[\"highway\"=\"raceway\"]({bb});relation[\"highway\"=\"raceway\"]({bb}););(._;>;);out body;"
    )
}

/// `application/x-www-form-urlencoded` value.
pub fn form_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// The Overpass answer for the track: from the store, or downloaded (and then stored).
pub fn fetch(
    track_id: u32,
    bbox: &Bbox,
    http: &dyn Http,
    store: &dyn EdgesStore,
    opts: &Options,
) -> Result<Vec<u8>, Error> {
    if let Some(xml) = store.get_osm(track_id).map_err(Error::Store)? {
        return Ok(xml);
    }
    let body = format!("data={}", form_encode(&query(bbox)));
    let mut tried = Vec::new();
    for url in servers(bbox.center()) {
        match with_retry(opts, || http.post_form(&url, &body)) {
            Ok(xml) if has_raceways(&xml) => {
                store.put_osm(track_id, &xml).map_err(Error::Store)?;
                return Ok(xml);
            }
            Ok(_) => tried.push(format!("{url}: no raceways")),
            Err(e) => tried.push(format!("{url}: {e}")),
        }
    }
    Err(Error::Osm(tried.join("; ")))
}

fn has_raceways(xml: &[u8]) -> bool {
    let head = &xml[..xml.len().min(500)];
    contains(head, b"<osm") && contains(xml, b"<way")
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// One OSM way: its tags and its points.
#[derive(Debug, Clone)]
pub struct Way {
    pub tags: HashMap<String, String>,
    pub points: Vec<LatLon>,
}

pub fn parse(xml: &[u8]) -> Result<Vec<Way>, Error> {
    let text = std::str::from_utf8(xml).map_err(|e| Error::Osm(format!("not UTF-8: {e}")))?;
    let doc = roxmltree::Document::parse(text).map_err(|e| Error::Osm(format!("bad XML: {e}")))?;
    let mut nodes: HashMap<&str, LatLon> = HashMap::new();
    for n in doc.descendants().filter(|n| n.has_tag_name("node")) {
        let (Some(id), Some(lat), Some(lon)) =
            (n.attribute("id"), n.attribute("lat"), n.attribute("lon"))
        else {
            continue;
        };
        if let (Ok(lat), Ok(lon)) = (lat.parse(), lon.parse()) {
            nodes.insert(id, LatLon { lat, lon });
        }
    }
    let mut ways = Vec::new();
    for w in doc.descendants().filter(|n| n.has_tag_name("way")) {
        let mut tags = HashMap::new();
        let mut points = Vec::new();
        for c in w.children() {
            if c.has_tag_name("tag") {
                if let (Some(k), Some(v)) = (c.attribute("k"), c.attribute("v")) {
                    tags.insert(k.to_string(), v.to_string());
                }
            } else if c.has_tag_name("nd")
                && let Some(p) = c.attribute("ref").and_then(|r| nodes.get(r))
            {
                points.push(*p);
            }
        }
        ways.push(Way { tags, points });
    }
    Ok(ways)
}

/// Names of raceway ways that are not the racing line: the guide never snaps onto them.
const NOT_TRACK: [&str; 4] = ["pit", "boxen", "stand", "kart"];

/// Motor raceway centerlines (no pit lanes, karting, motocross ...), a point every `step` meters.
pub fn raceway_points(ways: &[Way], frame: &Frame, step: f64) -> Vec<Xy> {
    let mut out = Vec::new();
    for w in ways {
        let t = |k: &str| w.tags.get(k).map(String::as_str);
        if t("highway") != Some("raceway")
            || matches!(
                t("sport"),
                Some("karting" | "motocross" | "cycling" | "horse_racing")
            )
        {
            continue;
        }
        let name = t("name").unwrap_or("").to_lowercase();
        if NOT_TRACK.iter().any(|k| name.contains(k)) {
            continue;
        }
        let pts: Vec<Xy> = w.points.iter().map(|p| frame.to_xy(*p)).collect();
        for pair in pts.windows(2) {
            let d = pair[1].sub(pair[0]);
            let n = (d.len() / step).ceil().max(1.0) as usize;
            for i in 0..n {
                out.push(pair[0].add(d.scale(i as f64 / n as f64)));
            }
        }
        if let Some(last) = pts.last() {
            out.push(*last);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_first() {
        let spa = servers(LatLon {
            lat: 50.44,
            lon: 5.97,
        });
        assert_eq!(spa[0], "https://ovp.dresel.systems/api/interpreter");
        let glen = servers(LatLon {
            lat: 42.34,
            lon: -76.93,
        });
        assert_eq!(glen[0], "https://ovp.dresel.systems/api-na/interpreter");
        let lusail = servers(LatLon {
            lat: 25.49,
            lon: 51.45,
        });
        assert!(lusail[..2].contains(&"https://ovp.dresel.systems/api-as/interpreter".to_string()));
        assert_eq!(lusail.len(), 8);
        assert_eq!(lusail.last().unwrap(), BACKUP);
    }

    #[test]
    fn bbox_margin_and_query() {
        let b = Bbox::around(
            &[
                LatLon {
                    lat: 50.0,
                    lon: 6.0,
                },
                LatLon {
                    lat: 50.01,
                    lon: 6.02,
                },
            ],
            300.0,
        );
        assert!(b.s < 50.0 - 0.0026 && b.n > 50.01 + 0.0026);
        assert!(b.w < 6.0 - 0.0041 && b.e > 6.02 + 0.0041);
        let q = query(&b);
        assert!(q.starts_with("[out:xml][timeout:60];(way[\"highway\"=\"raceway\"]("));
        assert_eq!(form_encode("a b[\"c\"]"), "a+b%5B%22c%22%5D");
    }

    const XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<osm version="0.6">
 <node id="1" lat="50.0" lon="6.0"/>
 <node id="2" lat="50.0" lon="6.001"/>
 <node id="3" lat="50.001" lon="6.001"/>
 <way id="10"><nd ref="1"/><nd ref="2"/><nd ref="3"/><tag k="highway" v="raceway"/><tag k="name" v="Main"/></way>
 <way id="11"><nd ref="2"/><nd ref="3"/><tag k="highway" v="raceway"/><tag k="name" v="Pit Lane"/></way>
 <way id="12"><nd ref="1"/><nd ref="3"/><tag k="highway" v="raceway"/><tag k="sport" v="karting"/></way>
</osm>"#;

    #[test]
    fn parses_and_keeps_only_the_racing_line() {
        let ways = parse(XML.as_bytes()).unwrap();
        assert_eq!(ways.len(), 3);
        assert_eq!(ways[0].points.len(), 3);
        let f = Frame::new(LatLon {
            lat: 50.0,
            lon: 6.0,
        });
        let pts = raceway_points(&ways, &f, 1.0);
        // way 10 only: about 71.5 m + 111.2 m at one point per meter, plus the end point
        assert!((180..=186).contains(&pts.len()), "{}", pts.len());
        assert!(has_raceways(XML.as_bytes()));
        assert!(!has_raceways(b"<?xml version=\"1.0\"?><osm></osm>"));
    }
}
