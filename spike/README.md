# spike: track edges from OSM + free aerial imagery (Python)

The Python prototype. It gets ported to the Rust library once the results are good enough.

## What it does

1. Guide line:
   - With a lap (from lsm-kv's export): the lap, moved onto the nearest OSM centerline. The lap picks the layout.
   - Without a lap: OSM alone, either a layout relation or the longest loop through the raceway ways.
2. Every 5 m, a 60 m strip across the track is read from a free aerial photo (zoom 19, about 0.25 m).
3. Each side's edge is the first line outward with a different surface beyond it (kerb, grass, paint, concrete). If there is no such line, the edge is where the asphalt stops.
4. The edges are kept smooth, but can move fast in tight corners.
5. The laps must fit inside the edges. A car on a kerb may have its center up to 1 m past the edge.
6. Kerbs are the red/white or blue/white bands just outside the edges.
7. If there is no free imagery: a 12 m band around the OSM line, marked low confidence.

## Files

| File | What |
|---|---|
| `common.py` | Downloads (cached in `cache/`, polite: User-Agent, 4 at a time), Overpass per region, imagery sources |
| `measure.py` | The edges: strips, asphalt, lines, edge choice, smoothing |
| `kerbs.py` | Kerbs beyond the edges, and edge confidence |
| `from_lap.py` | Guide from a lap; writes `<out>-edges.geojson` |
| `osm_layout.py` | Guide from OSM alone |
| `view.py` | One local HTML page per track in `out/`: surface, edges, kerbs, laps, photo underlay, dev mode |
| `lap_vs_edges.py` | Test: how much of a lap is outside the edges |
| `tum.py` | TUM racetrack-database widths, used for comparison |
| `width.py` | The first version (OSM relation as guide), kept for reference |

## Run

```
python3 -I spike/view.py <name> <source> 19 <S,W,N,E> [lap.json ...] [--layout "<OSM relation>"]
python3 -I spike/from_lap.py <lap.json> <source> 19 out/<name> <S,W,N,E> --constrain
python3 -I spike/lap_vs_edges.py out/<name>-edges.geojson <other lap.json>
```

Sources: `ign` France, `pnoa` Spain, `pdok` Netherlands, `basemap` Austria, `gsi` Japan, `rlp` `bw` `sn` `nrw` Germany,
`wal` Wallonia, `nys` New York, `none` (no imagery). Their rules and credits are in the `CREDIT` table in `view.py` and the
comments in `common.py`.

Lap files come from lsm-kv (`cargo run -p racedata --example export`). They hold the driver's name: read them where
they are, never copy them into this repo.
