"""Downloads (cached, polite) and the imagery sources. Rules per source: md-notes/sources.md"""
import io, math, os, sys, time, urllib.request, urllib.parse
import numpy as np
from PIL import Image

UA = {'User-Agent': 'track-edges/0.1'}
CACHE = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), 'cache')
THREADS = 4  # parallel downloads per server, the lowest limit we found (dresel.systems)
# dresel.systems has one database per region (Geofabrik extracts), no world one: outside its region a query
# answers empty, not an error. Order: the region the bbox's center is likely in, then the others.
DRESEL = 'https://ovp.dresel.systems/api{}/interpreter'
REGIONS = {'': (-25, 34, 45, 72), '-na': (-170, 14, -50, 84), '-ca': (-120, 5, -60, 23), '-sa': (-82, -56, -34, 13),
           '-as': (25, -12, 180, 82), '-af': (-26, -35, 52, 38), '-oc': (110, -50, 180, 0)}   # lon0, lat0, lon1, lat1
BACKUP = ['https://overpass.private.coffee/api/interpreter']


def overpass_servers(lat, lon):
    inside = [r for r, (a, b, c, d) in REGIONS.items() if a <= lon <= c and b <= lat <= d]
    return [DRESEL.format(r) for r in inside + [r for r in REGIONS if r not in inside]] + BACKUP
R_MERC = 20037508.342789244

# kind 'xyz': a URL template with {z} {x} {y}. kind 'wms': GetMap in EPSG:3857, one 256 px image per tile
SOURCES = {
    'ign': ('xyz', 'https://data.geopf.fr/wmts?SERVICE=WMTS&REQUEST=GetTile&VERSION=1.0.0&LAYER=ORTHOIMAGERY.ORTHOPHOTOS'
                   '&STYLE=normal&TILEMATRIXSET=PM&TILEMATRIX={z}&TILEROW={y}&TILECOL={x}&FORMAT=image/jpeg'),
    'pnoa': ('xyz', 'https://www.ign.es/wmts/pnoa-ma?SERVICE=WMTS&REQUEST=GetTile&VERSION=1.0.0&LAYER=OI.OrthoimageCoverage'
                    '&STYLE=default&TILEMATRIXSET=GoogleMapsCompatible&TILEMATRIX={z}&TILEROW={y}&TILECOL={x}&FORMAT=image/jpeg'),
    'pdok': ('xyz', 'https://service.pdok.nl/hwh/luchtfotorgb/wmts/v1_0/Actueel_orthoHR/EPSG:3857/{z}/{x}/{y}.jpeg'),
    'basemap': ('xyz', 'https://mapsneu.wien.gv.at/basemap/bmaporthofoto30cm/normal/google3857/{z}/{y}/{x}.jpeg'),
    'gsi': ('xyz', 'https://cyberjapandata.gsi.go.jp/xyz/seamlessphoto/{z}/{x}/{y}.jpg'),
    'rlp': ('wms', 'https://geo4.service24.rlp.de/wms/rp_dop20.fcgi', 'rp_dop20'),
    'bw': ('wms', 'https://owsproxy.lgl-bw.de/owsproxy/ows/WMS_LGL-BW_ATKIS_DOP_20_C', 'IMAGES_DOP_20_RGB'),
    'sn': ('wms', 'https://geodienste.sachsen.de/wms_geosn_dop-rgb/guest', 'sn_dop_020'),
    'nrw': ('wms', 'https://www.wms.nrw.de/geobasis/wms_nw_dop', 'nw_dop_rgb'),
    # Wallonia: the server's own EPSG:3857 output is shifted ~50 m at high zoom, its native Lambert 2008
    # (EPSG:3812) is right: fetched in 3812 and turned into web-mercator tiles here (lambert2008 below)
    # New York State: free web service for map applications, the licence is a disclaimer; credit NYS ITS Geospatial
    # Services. Layers are years (0 = 2025 ... 3 = 2022): newest drawn last, on top
    'nys': ('wms', 'https://orthos.its.ny.gov/arcgis/services/wms/Latest/MapServer/WMSServer', '3,2,1,0'),
    'wal': ('wms3812', 'https://geoservices.wallonie.be/arcgis/services/FDC/ORTHO_LAST/MapServer/WMSServer', '0'),
}


def get(url, data=None, timeout=60, tries=3):
    for i in range(tries):
        try:
            req = urllib.request.Request(url, data=data, headers=UA)
            return urllib.request.urlopen(req, timeout=timeout).read()
        except urllib.error.HTTPError as e:
            if e.code in (400, 401, 403, 404): raise  # permanent: don't hammer
            err = e
        except Exception as e:
            err = e
        time.sleep(2 * (i + 1))
    raise err


def overpass(bbox):
    """every highway=raceway way and relation in bbox (S,W,N,E), with their nodes. Cached."""
    s, w, n, e = bbox
    os.makedirs(CACHE, exist_ok=True)
    f = os.path.join(CACHE, f'osm-{s}-{w}-{n}-{e}.xml')
    if os.path.exists(f): return f
    q = (f'[out:xml][timeout:60];(way["highway"="raceway"]({s},{w},{n},{e});'
         f'relation["highway"="raceway"]({s},{w},{n},{e}););(._;>;);out body;')
    for url in overpass_servers((s + n) / 2, (w + e) / 2):
        try:
            body = get(url, urllib.parse.urlencode({'data': q}).encode(), timeout=90, tries=1)
            if b'<osm' in body[:500] and b'<way' in body:
                open(f, 'wb').write(body); return f
            if b'<osm' in body[:500]:
                print(f'  {url}: no raceways here (does this server cover the area?), next server'); time.sleep(1); continue
            print(f'  {url}: not OSM data, next server')
        except Exception as ex:
            print(f'  {url}: {ex}, next server'); time.sleep(2)
    sys.exit('no Overpass server answered')


def tile_url(src, z, x, y):
    s = SOURCES[src]
    if s[0] == 'xyz': return s[1].format(z=z, x=x, y=y)
    size = 2 * R_MERC / 2 ** z
    minx = -R_MERC + x * size; maxy = R_MERC - y * size
    q = dict(SERVICE='WMS', VERSION='1.1.1', REQUEST='GetMap', LAYERS=s[2], STYLES='', SRS='EPSG:3857',
             BBOX=f'{minx},{maxy - size},{minx + size},{maxy}', WIDTH=256, HEIGHT=256, FORMAT='image/jpeg')
    return s[1] + '?' + urllib.parse.urlencode(q)


def lambert2008(lat, lon):
    """EPSG:3812 Belgian Lambert 2008 (LCC 2SP, GRS80) from lat / lon degrees"""
    a = 6378137.0; f = 1 / 298.257222101; e = math.sqrt(2 * f - f * f)
    p1, p2, p0, l0 = map(math.radians, (49.8333333333, 51.1666666667, 50.797815, 4.359215833))
    m = lambda p: math.cos(p) / math.sqrt(1 - (e * math.sin(p)) ** 2)
    t = lambda p: np.tan(np.pi / 4 - p / 2) / ((1 - e * np.sin(p)) / (1 + e * np.sin(p))) ** (e / 2)
    n = (math.log(m(p1)) - math.log(m(p2))) / (math.log(t(p1)) - math.log(t(p2)))
    F = m(p1) / (n * t(p1) ** n); r0 = a * F * t(p0) ** n
    r = a * F * t(np.radians(lat)) ** n; th = n * (np.radians(lon) - l0)
    return 649328.0 + r * np.sin(th), 665262.0 + r0 - r * np.cos(th)


def tile_3812(src, z, x, y, f):
    """fetch the 4x4 block of tiles around (x, y) as one native-grid image, resample each into web mercator"""
    s = SOURCES[src]; bx, by = x // 4 * 4, y // 4 * 4; n = 2 ** z * 256
    def ll(PX, PY):
        return np.degrees(np.arctan(np.sinh(np.pi * (1 - 2 * PY / n)))), PX / n * 360 - 180
    gx, gy = np.meshgrid(np.arange(bx * 256, (bx + 4) * 256) + 0.5, np.arange(by * 256, (by + 4) * 256) + 0.5)
    X, Y = lambert2008(*ll(gx, gy))
    pad = 5.0; x0, x1, y0, y1 = X.min() - pad, X.max() + pad, Y.min() - pad, Y.max() + pad
    W = int(round((x1 - x0) / (x1 - x0) * 1100)); H = int(round((y1 - y0) / (x1 - x0) * 1100))
    q = dict(SERVICE='WMS', VERSION='1.1.1', REQUEST='GetMap', LAYERS=s[2], STYLES='', SRS='EPSG:3812',
             BBOX=f'{x0},{y0},{x1},{y1}', WIDTH=W, HEIGHT=H, FORMAT='image/jpeg')
    body = get(s[1] + '?' + urllib.parse.urlencode(q))
    src_img = np.asarray(Image.open(io.BytesIO(body)).convert('RGB'), dtype=np.float32)
    fx = np.clip((X - x0) / (x1 - x0) * W - 0.5, 0, W - 2); fy = np.clip((y1 - Y) / (y1 - y0) * H - 0.5, 0, H - 2)
    ix = fx.astype(int); iy = fy.astype(int); ax = (fx - ix)[..., None]; ay = (fy - iy)[..., None]
    out = (src_img[iy, ix] * (1 - ax) * (1 - ay) + src_img[iy, ix + 1] * ax * (1 - ay)
           + src_img[iy + 1, ix] * (1 - ax) * ay + src_img[iy + 1, ix + 1] * ax * ay)
    for i in range(4):
        for j in range(4):
            Image.fromarray(out[j * 256:(j + 1) * 256, i * 256:(i + 1) * 256].astype(np.uint8)).save(
                os.path.join(CACHE, f'{src}-{z}-{bx + i}-{by + j}.jpg'), quality=92)


def tile(src, z, x, y):
    """one 256 px tile as float RGB 0..1, cached on disk"""
    os.makedirs(CACHE, exist_ok=True)
    f = os.path.join(CACHE, f'{src}-{z}-{x}-{y}.jpg')
    if not os.path.exists(f) and SOURCES[src][0] == 'wms3812':
        tile_3812(src, z, x, y, f)
    if not os.path.exists(f):
        body = get(tile_url(src, z, x, y))
        if not body[:3] == b'\xff\xd8\xff': raise RuntimeError(f'{src} {z}/{x}/{y}: not a JPEG: {body[:200]!r}')
        open(f, 'wb').write(body)
    return np.asarray(Image.open(f).convert('RGB'), dtype=np.float32) / 255


def lonlat_to_px(lon, lat, z):
    n = 2 ** z * 256
    return (lon + 180) / 360 * n, (1 - np.arcsinh(np.tan(np.radians(lat))) / np.pi) / 2 * n


class Frame:
    """flat-earth meters east / north of (lat0, lon0), like lsm-kv's map frame"""
    def __init__(self, lat0, lon0):
        self.lat0, self.lon0 = lat0, lon0
        self.ky = 111195.0; self.kx = self.ky * math.cos(math.radians(lat0))
    def to_m(self, lat, lon): return (np.asarray(lon) - self.lon0) * self.kx, (np.asarray(lat) - self.lat0) * self.ky
    def to_ll(self, x, y): return self.lat0 + np.asarray(y) / self.ky, self.lon0 + np.asarray(x) / self.kx
