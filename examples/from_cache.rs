//! Build edges from the prototype's download cache, to compare with spike/from_lap.py.
//!
//! usage: cargo run --release --example from_cache -- <cache dir> <osm.xml> <out.geojson> <lap.json>... [--net]
//!
//! - tiles come from the prototype's cache (`<src>-<z>-<x>-<y>.jpg`). Wallonia is cached there already
//!   reprojected, so its raw blocks are downloaded again (only with --net, through curl, 4 at a time)
//!   and kept as `rust-wal-...` next to them
//! - the first lap is the guide, every lap must fit inside. Lap files are lsm-kv's exports and hold the
//!   user's name: they are read where they are, never copied
//! - writes left_edge, right_edge, centerline like from_lap.py (for lap_vs_edges.py) and the kerbs

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use track_edges::{
    EdgesStore, Http, HttpError, LatLon, Options, Progress, Request, Side, Stage, StoreError,
    TrackEdges,
};

struct CacheStore {
    dir: PathBuf,
    osm: PathBuf,
}

impl CacheStore {
    fn ours(&self, s: &str, z: u8, x: u32, y: u32) -> PathBuf {
        self.dir.join(format!("rust-{s}-{z}-{x}-{y}.jpg"))
    }
}

impl EdgesStore for CacheStore {
    fn get_edges(&self, _: u32) -> Result<Option<TrackEdges>, StoreError> {
        Ok(None)
    }
    fn put_edges(&self, _: &TrackEdges) -> Result<(), StoreError> {
        Ok(())
    }
    fn get_tile(&self, s: &str, z: u8, x: u32, y: u32) -> Result<Option<Vec<u8>>, StoreError> {
        let mut paths = vec![self.ours(s, z, x, y)];
        if s != "wal" {
            paths.push(self.dir.join(format!("{s}-{z}-{x}-{y}.jpg")));
        }
        Ok(paths
            .into_iter()
            .find(|p| p.exists())
            .map(std::fs::read)
            .transpose()?)
    }
    fn put_tile(&self, s: &str, z: u8, x: u32, y: u32, b: &[u8]) -> Result<(), StoreError> {
        Ok(std::fs::write(self.ours(s, z, x, y), b)?)
    }
    fn get_osm(&self, _: u32) -> Result<Option<Vec<u8>>, StoreError> {
        Ok(Some(std::fs::read(&self.osm)?))
    }
    fn put_osm(&self, _: u32, _: &[u8]) -> Result<(), StoreError> {
        Ok(())
    }
}

/// curl, with the prototype's User-Agent; offline unless --net.
struct Curl {
    net: bool,
}

impl Http for Curl {
    fn get(&self, url: &str) -> Result<Vec<u8>, HttpError> {
        if !self.net {
            return Err(HttpError::Other(format!("offline (not cached): {url}")));
        }
        let out = Command::new("curl")
            .args([
                "-sS",
                "-f",
                "-L",
                "--max-time",
                "60",
                "-A",
                "track-edges/0.1",
                url,
            ])
            .output()
            .map_err(|e| HttpError::Other(e.to_string()))?;
        match out.status.code() {
            Some(0) => Ok(out.stdout),
            _ => Err(HttpError::Other(
                String::from_utf8_lossy(&out.stderr).trim().to_string(),
            )),
        }
    }
    fn post_form(&self, url: &str, _: &str) -> Result<Vec<u8>, HttpError> {
        Err(HttpError::Other(format!(
            "OSM comes from the file, not {url}"
        )))
    }
}

fn read_lap(path: &Path) -> Vec<LatLon> {
    let v: serde_json::Value =
        serde_json::from_slice(&std::fs::read(path).expect("lap file")).expect("lap JSON");
    let col = |k: &str| -> Vec<f64> {
        v["position"][k]
            .as_array()
            .expect("position.lat / lon")
            .iter()
            .map(|x| x.as_f64().unwrap())
            .collect()
    };
    col("lat")
        .into_iter()
        .zip(col("lon"))
        .map(|(lat, lon)| LatLon { lat, lon })
        .collect()
}

fn feature(name: &str, pts: &[LatLon], close: bool) -> serde_json::Value {
    let mut c: Vec<[f64; 2]> = pts
        .iter()
        .map(|p| [(p.lon * 1e7).round() / 1e7, (p.lat * 1e7).round() / 1e7])
        .collect();
    if close && let Some(&f) = c.first() {
        c.push(f);
    }
    serde_json::json!({"type": "Feature", "properties": {"name": name},
                       "geometry": {"type": "LineString", "coordinates": c}})
}

fn pct(v: &[f32], q: f64) -> f32 {
    let mut s = v.to_vec();
    s.sort_by(f32::total_cmp);
    s[((s.len() - 1) as f64 * q).round() as usize]
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).filter(|a| a != "--net").collect();
    let net = std::env::args().any(|a| a == "--net");
    if args.len() < 4 {
        eprintln!("usage: from_cache <cache dir> <osm.xml> <out.geojson> <lap.json>... [--net]");
        std::process::exit(2);
    }
    let store = CacheStore {
        dir: args[0].clone().into(),
        osm: args[1].clone().into(),
    };
    let laps: Vec<Vec<LatLon>> = args[3..].iter().map(|p| read_lap(Path::new(p))).collect();
    let req = Request {
        iracing_track_id: 1,
        config_label: String::new(),
        laps,
    };
    let t = Instant::now();
    let last = std::sync::Mutex::new(Stage::Osm);
    let progress = |p: Progress| {
        let mut l = last.lock().unwrap();
        if *l != p.stage {
            eprintln!("  {:?} ({:.1} s)", p.stage, t.elapsed().as_secs_f64());
            *l = p.stage;
        }
    };
    let e = match track_edges::build_with(
        &req,
        &Curl { net },
        &store,
        &progress,
        &Options::default(),
    ) {
        Ok(e) => e,
        Err(err) => {
            eprintln!("failed: {err}");
            std::process::exit(1);
        }
    };
    let n = e.centerline.len();
    let w: Vec<f32> = (0..n)
        .map(|i| {
            let (l, r) = (e.left[i], e.right[i]);
            let ky = 111_195.0;
            let kx = ky * l.lat.to_radians().cos();
            (((l.lon - r.lon) * kx).hypot((l.lat - r.lat) * ky)) as f32
        })
        .collect();
    let ok = |v: &[bool]| v.iter().filter(|b| **b).count() as f64 / n as f64 * 100.0;
    println!(
        "{:?} from {} in {:.1} s: {n} cross sections, width p10 {:.1} median {:.1} p90 {:.1} m; line seen left {:.0} % right {:.0} %",
        e.status,
        e.source,
        t.elapsed().as_secs_f64(),
        pct(&w, 0.1),
        e.median_width_m,
        pct(&w, 0.9),
        ok(&e.left_ok),
        ok(&e.right_ok)
    );
    for side in [Side::Left, Side::Right] {
        let ks: Vec<_> = e.kerbs.iter().filter(|k| k.side == side).collect();
        let len: usize = ks.iter().map(|k| k.points.len() * 5).sum();
        println!("  kerbs {side:?}: {} pieces, {len} m", ks.len());
    }
    let mut feats = vec![
        feature("left_edge", &e.left, true),
        feature("right_edge", &e.right, true),
        feature("centerline", &e.centerline, true),
    ];
    for k in &e.kerbs {
        feats.push(feature(
            if k.side == Side::Left {
                "kerb_left"
            } else {
                "kerb_right"
            },
            &k.points,
            false,
        ));
    }
    let doc = serde_json::json!({"type": "FeatureCollection",
        "properties": {"source": e.source, "credit": e.credit, "status": format!("{:?}", e.status)},
        "features": feats});
    std::fs::write(&args[2], serde_json::to_vec(&doc).unwrap()).expect("write geojson");
}
