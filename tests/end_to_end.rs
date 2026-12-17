//! A whole build against a made-up world: a 150 m radius circuit, 12 m of asphalt between two white
//! lines, grass outside and a red / white kerb along a quarter of the outer edge. The fake server
//! renders it as JPEG tiles (basemap.at's URL scheme: the circuit sits in Austria) and answers the
//! Overpass query with the circle as a raceway.

use std::collections::HashMap;
use std::f64::consts::{PI, TAU};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use track_edges::{
    EdgesStore, Error, Http, HttpError, LatLon, Options, Progress, Request, Side, Stage, Status,
    StoreError, TrackEdges,
};

const R: f64 = 150.0;
const HALF: f64 = 6.0; // the white lines' middles
const LINE: f64 = 0.3;
const KERB: f64 = 1.0;
const M_PER_DEG: f64 = 111_195.0;

struct World {
    center: LatLon,
}

impl World {
    fn xy(&self, p: LatLon) -> (f64, f64) {
        let kx = M_PER_DEG * self.center.lat.to_radians().cos();
        (
            (p.lon - self.center.lon) * kx,
            (p.lat - self.center.lat) * M_PER_DEG,
        )
    }
    fn ll(&self, x: f64, y: f64) -> LatLon {
        let kx = M_PER_DEG * self.center.lat.to_radians().cos();
        LatLon {
            lat: self.center.lat + y / M_PER_DEG,
            lon: self.center.lon + x / kx,
        }
    }
    /// The ground's colour.
    fn colour(&self, p: LatLon) -> [u8; 3] {
        let (x, y) = self.xy(p);
        let d = x.hypot(y) - R; // + outside
        let a = y.atan2(x).rem_euclid(TAU);
        if d.abs() < HALF - LINE / 2.0 {
            [107, 110, 115]
        } else if d.abs() < HALF + LINE / 2.0 {
            [235, 235, 235]
        } else if d > 0.0 && d < HALF + LINE / 2.0 + KERB && a < PI / 2.0 {
            // 1 m blocks along the track
            if ((a * (R + HALF)) as i64) % 2 == 0 {
                [215, 60, 60]
            } else {
                [240, 240, 240]
            }
        } else {
            [64, 107, 46]
        }
    }
    fn lap(&self, r: f64, n: usize) -> Vec<LatLon> {
        (0..n)
            .map(|i| {
                let a = i as f64 / n as f64 * TAU;
                self.ll(r * a.cos(), r * a.sin())
            })
            .collect()
    }
}

fn from_px(px: f64, py: f64, z: u8) -> LatLon {
    let n = 256.0 * f64::from(1u32 << z);
    LatLon {
        lat: (PI * (1.0 - 2.0 * py / n)).sinh().atan().to_degrees(),
        lon: px / n * 360.0 - 180.0,
    }
}

struct FakeHttp {
    world: World,
    gets: AtomicUsize,
    posts: AtomicUsize,
    /// Answer the first Overpass query with 429.
    busy_once: AtomicUsize,
}

impl FakeHttp {
    fn tile(&self, z: u8, x: u32, y: u32) -> Vec<u8> {
        let mut px = Vec::with_capacity(256 * 256 * 3);
        for j in 0..256 {
            for i in 0..256 {
                let p = from_px(
                    f64::from(x * 256 + i) + 0.5,
                    f64::from(y * 256 + j) + 0.5,
                    z,
                );
                px.extend_from_slice(&self.world.colour(p));
            }
        }
        let mut out = Vec::new();
        jpeg_encoder::Encoder::new(&mut out, 92)
            .encode(&px, 256, 256, jpeg_encoder::ColorType::Rgb)
            .unwrap();
        out
    }
    fn osm(&self) -> Vec<u8> {
        let pts = self.world.lap(R, 360);
        let mut s =
            String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<osm version=\"0.6\">\n");
        for (i, p) in pts.iter().enumerate() {
            s += &format!(
                " <node id=\"{}\" lat=\"{:.7}\" lon=\"{:.7}\"/>\n",
                i + 1,
                p.lat,
                p.lon
            );
        }
        s += " <way id=\"1\">";
        for i in (0..pts.len()).chain([0]) {
            s += &format!("<nd ref=\"{}\"/>", i + 1);
        }
        s += "<tag k=\"highway\" v=\"raceway\"/><tag k=\"name\" v=\"Ring\"/></way>\n</osm>\n";
        s.into_bytes()
    }
}

impl Http for FakeHttp {
    fn get(&self, url: &str) -> Result<Vec<u8>, HttpError> {
        self.gets.fetch_add(1, Ordering::SeqCst);
        // .../google3857/{z}/{y}/{x}.jpeg
        let tail: Vec<&str> = url.trim_end_matches(".jpeg").rsplit('/').take(3).collect();
        if !url.contains("basemap") || tail.len() != 3 {
            return Err(HttpError::NotFound);
        }
        let (x, y, z) = (
            tail[0].parse().unwrap(),
            tail[1].parse().unwrap(),
            tail[2].parse().unwrap(),
        );
        Ok(self.tile(z, x, y))
    }
    fn post_form(&self, url: &str, body: &str) -> Result<Vec<u8>, HttpError> {
        self.posts.fetch_add(1, Ordering::SeqCst);
        assert!(body.starts_with("data=%5Bout%3Axml%5D"), "{body}");
        if self.busy_once.fetch_add(1, Ordering::SeqCst) == 0 {
            return Err(HttpError::RateLimited {
                retry_after: Some(0),
            });
        }
        // Europe's database first (Austria): it has the track
        assert_eq!(url, "https://ovp.dresel.systems/api/interpreter");
        Ok(self.osm())
    }
}

/// (source, z, x, y)
type TileKey = (String, u8, u32, u32);

#[derive(Default)]
struct FakeStore {
    edges: Mutex<HashMap<u32, Vec<u8>>>,
    tiles: Mutex<HashMap<TileKey, Vec<u8>>>,
    osm: Mutex<HashMap<u32, Vec<u8>>>,
}

impl EdgesStore for FakeStore {
    fn get_edges(&self, id: u32) -> Result<Option<TrackEdges>, StoreError> {
        match self.edges.lock().unwrap().get(&id) {
            Some(b) => Ok(Some(TrackEdges::from_bytes(b)?)),
            None => Ok(None),
        }
    }
    fn put_edges(&self, e: &TrackEdges) -> Result<(), StoreError> {
        self.edges
            .lock()
            .unwrap()
            .insert(e.iracing_track_id, e.to_bytes());
        Ok(())
    }
    fn get_tile(&self, s: &str, z: u8, x: u32, y: u32) -> Result<Option<Vec<u8>>, StoreError> {
        Ok(self
            .tiles
            .lock()
            .unwrap()
            .get(&(s.to_string(), z, x, y))
            .cloned())
    }
    fn put_tile(&self, s: &str, z: u8, x: u32, y: u32, b: &[u8]) -> Result<(), StoreError> {
        self.tiles
            .lock()
            .unwrap()
            .insert((s.to_string(), z, x, y), b.to_vec());
        Ok(())
    }
    fn get_osm(&self, id: u32) -> Result<Option<Vec<u8>>, StoreError> {
        Ok(self.osm.lock().unwrap().get(&id).cloned())
    }
    fn put_osm(&self, id: u32, xml: &[u8]) -> Result<(), StoreError> {
        self.osm.lock().unwrap().insert(id, xml.to_vec());
        Ok(())
    }
}

fn fake(center: LatLon) -> FakeHttp {
    FakeHttp {
        world: World { center },
        gets: 0.into(),
        posts: 0.into(),
        busy_once: 0.into(),
    }
}

fn opts() -> Options {
    Options {
        backoff: Duration::from_millis(1),
        ..Options::default()
    }
}

/// Distance from the circuit's middle line, meters (+ outside).
fn off(w: &World, p: LatLon) -> f64 {
    let (x, y) = w.xy(p);
    x.hypot(y) - R
}

#[test]
fn measures_the_circuit_and_caches_everything() {
    let center = LatLon {
        lat: 47.2197,
        lon: 14.7647,
    };
    let http = fake(center);
    let store = FakeStore::default();
    // two laps: the guide 1 m inside the middle, the other 3 m outside it; counter-clockwise, so the
    // left edge is the inner one
    let req = Request {
        iracing_track_id: 9001,
        config_label: "Ring".into(),
        laps: vec![http.world.lap(R - 1.0, 4000), http.world.lap(R + 3.0, 4000)],
    };
    let stages = Mutex::new(Vec::new());
    let progress = |p: Progress| stages.lock().unwrap().push(p.stage);
    let e = track_edges::build_with(&req, &http, &store, &progress, &opts()).unwrap();

    assert_eq!(e.status, Status::Measured);
    assert_eq!(e.source, "basemap");
    assert_eq!(e.credit, "Datenquelle: basemap.at");
    assert_eq!(e.format_version, track_edges::FORMAT_VERSION);
    let n = e.centerline.len();
    assert!((185..=190).contains(&n), "{n} cross sections"); // 942 m / 5
    assert!(
        e.left.len() == n && e.right.len() == n && e.left_ok.len() == n && e.right_ok.len() == n
    );

    // each edge sits on the far side of its white line: 6.15 m from the middle
    let w = &http.world;
    let near = |v: &[LatLon], want: f64| {
        v.iter()
            .filter(|p| (off(w, **p) - want).abs() < 0.5)
            .count()
    };
    assert!(
        near(&e.left, -(HALF + LINE / 2.0)) >= n * 95 / 100,
        "left {}",
        near(&e.left, -6.15)
    );
    assert!(
        near(&e.right, HALF + LINE / 2.0) >= n * 95 / 100,
        "right {}",
        near(&e.right, 6.15)
    );
    assert!(
        (e.median_width_m - 12.3).abs() < 0.5,
        "{}",
        e.median_width_m
    );
    assert!(e.centerline.iter().all(|p| off(w, *p).abs() < 0.5));
    // painted lines everywhere: confident everywhere
    assert!(e.left_ok.iter().filter(|b| **b).count() >= n * 95 / 100);
    assert!(e.right_ok.iter().filter(|b| **b).count() >= n * 95 / 100);

    // the kerb: outside (right), a quarter of the lap, about 1 m wide
    assert_eq!(
        e.kerbs.len(),
        1,
        "{:?}",
        e.kerbs
            .iter()
            .map(|k| (k.side, k.points.len()))
            .collect::<Vec<_>>()
    );
    let k = &e.kerbs[0];
    assert_eq!(k.side, Side::Right);
    let len = k.points.len() as f64 * 5.0;
    assert!((len - (R + 6.0) * PI / 2.0).abs() < 25.0, "{len} m");
    assert!((k.width_m - 1.0).abs() < 0.35, "{}", k.width_m);
    assert!(k.points.iter().all(|p| (off(w, *p) - 6.65).abs() < 0.5));

    // stored, and readable
    let stored = store.get_edges(9001).unwrap().unwrap();
    assert_eq!(stored.to_bytes(), e.to_bytes());
    assert_eq!(stored.kerbs.len(), 1);
    let st = stages.lock().unwrap().clone();
    assert_eq!(st.first(), Some(&Stage::Osm));
    assert_eq!(st.last(), Some(&Stage::Done));
    assert!(st.contains(&Stage::Imagery) && st.contains(&Stage::Measuring));

    // OSM was retried once after the 429
    assert_eq!(http.posts.load(Ordering::SeqCst), 2);
    let gets = http.gets.load(Ordering::SeqCst);
    assert!(gets > 10, "{gets}");
    assert_eq!(store.tiles.lock().unwrap().len(), gets);

    // a rebuild downloads nothing
    let again = track_edges::build_with(&req, &http, &store, &|_| {}, &opts()).unwrap();
    assert_eq!(http.gets.load(Ordering::SeqCst), gets);
    assert_eq!(http.posts.load(Ordering::SeqCst), 2);
    assert_eq!(again.left, e.left);
}

#[test]
fn no_free_imagery_gives_the_default_width() {
    // Lusail: no free orthophoto covers it
    let center = LatLon {
        lat: 25.49,
        lon: 51.454,
    };
    let http = FakeHttp {
        busy_once: 1.into(),
        ..fake(center)
    };
    let store = FakeStore::default();
    let req = Request {
        iracing_track_id: 7,
        config_label: String::new(),
        laps: vec![http.world.lap(R, 2000)],
    };
    // Asia's database first there: the fake only knows Europe's, so it answers on the next try
    struct Any(FakeHttp);
    impl Http for Any {
        fn get(&self, url: &str) -> Result<Vec<u8>, HttpError> {
            self.0.get(url)
        }
        fn post_form(&self, _url: &str, _body: &str) -> Result<Vec<u8>, HttpError> {
            self.0.posts.fetch_add(1, Ordering::SeqCst);
            Ok(self.0.osm())
        }
    }
    let http = Any(http);
    let e = track_edges::build_with(&req, &http, &store, &|_| {}, &opts()).unwrap();
    assert_eq!(e.status, Status::Default);
    assert_eq!(e.source, "none");
    assert_eq!(http.0.gets.load(Ordering::SeqCst), 0);
    assert!((e.median_width_m - 12.0).abs() < 0.01);
    assert!(e.kerbs.is_empty() && e.left_ok.iter().all(|b| !b));
}

#[test]
fn no_laps_no_build() {
    let http = fake(LatLon {
        lat: 47.2,
        lon: 14.7,
    });
    let store = FakeStore::default();
    let req = Request {
        iracing_track_id: 1,
        config_label: String::new(),
        laps: vec![],
    };
    assert!(matches!(
        track_edges::build(&req, &http, &store, &|_| {}),
        Err(Error::NoLaps)
    ));
    assert_eq!(http.posts.load(Ordering::SeqCst), 0);
    assert!(store.get_edges(1).unwrap().is_none());
}
