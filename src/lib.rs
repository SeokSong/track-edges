//! Track edges for lsm-kv: the centerline, the left and right edge and the kerbs of a race track,
//! measured from OpenStreetMap and free aerial imagery, with no person in the loop.
//!
//! lsm-kv passes the user's laps (they pick the layout) and two things it owns: an [`Http`] client
//! (all downloads go through it) and an [`EdgesStore`] (the result, plus a cache of imagery tiles
//! and OSM answers). [`build`] does the rest:
//!
//! 1. guide line: the fastest lap, moved onto the nearest OSM raceway centerline
//! 2. every 5 m a 60 m strip across the track from a free orthophoto (zoom 19, ~0.25 m)
//! 3. each edge: the first painted line outward with a different surface beyond it (kerb, grass,
//!    paint, concrete), or where the asphalt stops; smooth along the track, free to move in hairpins
//! 4. the laps must fit inside (a car on a kerb may sit 1 m past the edge)
//! 5. kerbs: red / white or blue / white bands just outside the edges
//!
//! No free imagery at the track: a default 12 m band, [`Status::Default`], low confidence throughout.
//! Every site's rules are kept: at most 4 requests at a time, retries back off, everything is cached
//! through the store, and [`TrackEdges::credit`] must be shown with "© OpenStreetMap contributors".

mod codec;
mod fetch;
mod geo;
mod guide;
mod imagery;
mod kerbs;
mod measure;
mod osm;

use std::error::Error as StdError;
use std::fmt;
use std::time::Duration;

pub use codec::DecodeError;

/// Bumped whenever the method changes enough that stored edges should be rebuilt.
/// Stored edges carry the version they were built with ([`TrackEdges::format_version`]).
pub const FORMAT_VERSION: u16 = 1;

/// The credit OSM data needs wherever edges are shown (ODbL).
pub const OSM_CREDIT: &str = "© OpenStreetMap contributors";

/// A point on the earth, degrees (WGS 84).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LatLon {
    pub lat: f64,
    pub lon: f64,
}

/// What lsm-kv asks for.
#[derive(Debug, Clone)]
pub struct Request {
    /// iRacing's track id: one per layout (Spa GP = 523). Edges are stored under it.
    pub iracing_track_id: u32,
    /// iRacing's track_config name, kept as a label only.
    pub config_label: String,
    /// Complete sim laps, fastest first, as driven (any rate, ~60 Hz is fine). The first one is
    /// the guide; the edges must contain all of them. At least one.
    pub laps: Vec<Vec<LatLon>>,
}

/// Which side of the track, looking in the driving direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// A kerb along one edge.
#[derive(Debug, Clone, PartialEq)]
pub struct Kerb {
    pub side: Side,
    /// The kerb's middle line, in driving order.
    pub points: Vec<LatLon>,
    /// Its width across the track, meters.
    pub width_m: f32,
}

/// Measured from imagery, or a default width where there is no free imagery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Measured,
    Default,
}

/// The result: closed lines, index aligned (point i of each line is on the same cross section),
/// one cross section every 5 m along the guide. The first point is not repeated at the end.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackEdges {
    pub format_version: u16,
    pub iracing_track_id: u32,
    pub config_label: String,
    /// Unix seconds.
    pub built_at: u64,
    pub status: Status,
    pub centerline: Vec<LatLon>,
    pub left: Vec<LatLon>,
    pub right: Vec<LatLon>,
    /// Per point: a painted line was seen at the edge. false = low confidence (dev mode colours it).
    pub left_ok: Vec<bool>,
    pub right_ok: Vec<bool>,
    pub kerbs: Vec<Kerb>,
    /// Imagery source id ("wal", "basemap", ...), "none" for [`Status::Default`].
    pub source: String,
    /// Shown with the map, next to [`OSM_CREDIT`].
    pub credit: String,
    pub median_width_m: f32,
}

impl TrackEdges {
    /// A compact binary form for storing. Points are 1e-7 degree integers (about 1 cm).
    pub fn to_bytes(&self) -> Vec<u8> {
        codec::encode(self)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<TrackEdges, DecodeError> {
        codec::decode(bytes)
    }
}

/// How a download failed. lsm-kv's [`Http`] maps its client's errors onto these.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpError {
    /// 404 (and other "this will not change" answers): not retried.
    NotFound,
    /// 429 or 503: the server is busy. Retried after `retry_after` seconds, or a growing wait.
    RateLimited { retry_after: Option<u64> },
    /// Anything else: retried a few times.
    Other(String),
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HttpError::NotFound => write!(f, "not found"),
            HttpError::RateLimited { retry_after } => {
                write!(f, "rate limited (retry after {retry_after:?} s)")
            }
            HttpError::Other(s) => write!(f, "{s}"),
        }
    }
}

impl StdError for HttpError {}

/// Downloads, done by lsm-kv. Its implementation sets one User-Agent naming the app for every request.
/// track-edges calls it from at most [`Options::workers`] threads at a time and keeps each site's limits.
pub trait Http: Send + Sync {
    /// GET, the body as bytes.
    fn get(&self, url: &str) -> Result<Vec<u8>, HttpError>;
    /// POST with `Content-Type: application/x-www-form-urlencoded`; `body` is already encoded.
    fn post_form(&self, url: &str, body: &str) -> Result<Vec<u8>, HttpError>;
}

/// The store's own error, whatever it is.
pub type StoreError = Box<dyn StdError + Send + Sync>;

/// Storage, done by lsm-kv (any database can implement it). Edges are kept; tiles and OSM answers
/// are a cache that may be dropped at any time (a rebuild downloads them again). Values can be bigger
/// than one LSM-KV value: chunking is the store's business.
pub trait EdgesStore: Send + Sync {
    fn get_edges(&self, iracing_track_id: u32) -> Result<Option<TrackEdges>, StoreError>;
    fn put_edges(&self, edges: &TrackEdges) -> Result<(), StoreError>;
    /// An imagery tile as the server sent it. For most sources (z, x, y) is a web-mercator tile;
    /// for "wal" it is a 4 x 4 tile block, (x, y) its top-left tile.
    ///
    /// Stable limits a store may build its keys on (lsm-kv packs them into 16 bytes):
    /// `source` is at most 7 ASCII characters and never changes for a source; z is at most 24,
    /// so x and y are below 2^24.
    fn get_tile(&self, source: &str, z: u8, x: u32, y: u32) -> Result<Option<Vec<u8>>, StoreError>;
    /// Called from the download workers only (at most [`Options::workers`] at a time).
    fn put_tile(&self, source: &str, z: u8, x: u32, y: u32, bytes: &[u8])
    -> Result<(), StoreError>;
    /// The Overpass answer (XML) for the track's area.
    fn get_osm(&self, iracing_track_id: u32) -> Result<Option<Vec<u8>>, StoreError>;
    fn put_osm(&self, iracing_track_id: u32, xml: &[u8]) -> Result<(), StoreError>;
}

/// Where a build is, for a progress line in the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Osm,
    Imagery,
    Measuring,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub stage: Stage,
    pub done: usize,
    pub total: usize,
}

#[derive(Debug)]
pub enum Error {
    /// The request has no lap, or the first lap has too few points.
    NoLaps,
    /// No Overpass server answered, or none had raceways near the lap.
    Osm(String),
    /// An imagery download failed after its retries. Nothing is stored.
    Imagery(String),
    /// The store failed.
    Store(StoreError),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NoLaps => write!(f, "no usable lap in the request"),
            Error::Osm(s) => write!(f, "OSM: {s}"),
            Error::Imagery(s) => write!(f, "imagery: {s}"),
            Error::Store(e) => write!(f, "store: {e}"),
        }
    }
}

impl StdError for Error {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Error::Store(e) => Some(e.as_ref()),
            _ => None,
        }
    }
}

/// Knobs; the defaults are what the sites' rules allow.
#[derive(Debug, Clone)]
pub struct Options {
    /// Parallel downloads (4: the lowest limit among the sites used).
    pub workers: usize,
    /// First wait after a failed or rate-limited request; doubles each retry.
    pub backoff: Duration,
    /// Tries per request.
    pub tries: u32,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            workers: 4,
            backoff: Duration::from_secs(2),
            tries: 4,
        }
    }
}

/// Measure a track and store the result with [`EdgesStore::put_edges`]. Blocking: run it on a
/// background thread. A failed build stores no edges (downloaded tiles stay cached).
pub fn build(
    req: &Request,
    http: &dyn Http,
    store: &dyn EdgesStore,
    progress: &dyn Fn(Progress),
) -> Result<TrackEdges, Error> {
    build_with(req, http, store, progress, &Options::default())
}

/// [`build`] with other [`Options`].
pub fn build_with(
    req: &Request,
    http: &dyn Http,
    store: &dyn EdgesStore,
    progress: &dyn Fn(Progress),
    opts: &Options,
) -> Result<TrackEdges, Error> {
    let edges = measure::run(req, http, store, progress, opts)?;
    store.put_edges(&edges).map_err(Error::Store)?;
    progress(Progress {
        stage: Stage::Done,
        done: 1,
        total: 1,
    });
    Ok(edges)
}
