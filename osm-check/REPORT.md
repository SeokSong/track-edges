Status: complete

## Summary
- OSM has the racing line (centerline) of both circuits, drawn as many short `highway=raceway` pieces. Neither has track edges.
- Spa-Francorchamps: CENTERLINE ONLY. Red Bull Ring: CENTERLINE ONLY.
- No `width` tags on the circuit, no edge lines, no `area:highway` polygons, and no mapped curbs at either circuit.
- Next step: draw the centerline and offset it left and right by an assumed width (about 12 to 15 m is a guess, not from OSM). Real edges would need another data source.

Data: OSM API, fetched 2026-12-17 02:21 UTC (the Overpass servers failed, so the whole box was downloaded). Raw files are in `raw/`. Lengths use the haversine formula (distance over the Earth's surface). Method note: I did not trace the exact lap order. Lap lengths below are estimates from the pieces that touch each other.

## Spa-Francorchamps
- Raceway ways: 35 `highway=raceway`. 33 `sport=motor` pieces touch each other and total about 9152 m. That group includes the pit lane (719 m), a "Support Pit Lane" (1201 m), the "Moto layout" variant (236 m) and short alternates.
- Main lap estimate: 9152 - 1201 - 719 - 236 = about 6996 m. Expected is about 7004 m, so this is consistent. It is not confirmed to be one clean loop. Named pieces include La Source, Eau Rouge, Raidillon, Kemmel, Les Combes, Malmedy, Bruxelles, Speaker's Corner, Fagnes, Blanchimont, Double Gauche, Courbe Paul Frère, Campus, Chicane.
- Other tracks: a kart track (closed loop, 1088 m, `sport=karting`) and its pit lane (147 m).
- One node is tagged `raceway=start-finish`.
- Edges: no `area:highway`, no `width` on any raceway way, no `kerb`, `barrier=kerb` or `leisure=track`. (One unrelated `width=1` tag exists elsewhere in the box.)
- Curbs: none mapped.
- Other nearby: 73 `barrier=wall`, 127 `barrier=fence`, 5 `guard_rail` ways. These are trackside barriers, not the track edge, but might be useful to place the runoff area.
- Verdict: CENTERLINE ONLY.
- Tags on the raceway ways: `highway=raceway` 35, `oneway=yes` 33, `sport=motor` 34, `sport=karting` 3 (incl. the kart ways), `surface=asphalt` 30, `operator=Circuit de Spa-Francorchamps` 29, `owner=Région wallonne` 29, `old_ref` (N605 16, N62 5, N640 7, N62b 1), `name` on about 20 pieces.
- To use: take the centerline, join the pieces in order, offset both sides by an assumed width.

## Red Bull Ring
- Raceway ways: 36 `highway=raceway`. The biggest connected group (18 ways) is 5973 m. It includes the pit lane "Boxenstraße" (999 m), a "Moto GP chicane" (285 m) and a "MotoGP Long Lap Penalty" way (232 m). Removing those gives about 4457 m, a bit above the expected 4318 m, so some alternate pieces are probably still in it. The main lap is not cleanly separated: not checked in more detail.
- Named pieces: Schlossgold, Rauch, Niki Lauda Kurve, Würth Kurve, Rindt, Red Bull Mobile, Remus.
- Other tracks: older Südschleife pieces (about 1.6 km, `source=geoimage`), a disused Österreichring west loop (1467 m, `disused:highway=raceway`), motocross loops (`sport=motocross`), a 4WD test track.
- There is one multipolygon relation `highway=raceway` + `area=yes` (id 8062336), and one closed way `area=yes` (motocross). I did not check what these cover. They are not `area:highway` polygons and are probably not the main track surface.
- Edges: no `width`, no `area:highway`, no `kerb` or `barrier=kerb` ways. The only `kerb=no` tags are on two pedestrian crossings.
- Curbs: none mapped.
- Other nearby: `barrier=tyres` 27, `barrier=wall` 53.
- Verdict: CENTERLINE ONLY.
- Tags on the raceway ways: `highway=raceway` 36, `sport=motor` 39, `oneway=yes` 23, `source=geoimage` 30, `surface=asphalt` 15, `name` on about 12.
- To use: same as Spa. The ordering of the pieces needs care because of pit lane and alternates.

## Attempts
- Run 1 (about 02:00 UTC 2026-12-17): all four hosts blocked by the sandbox proxy (HTTP 403). No data.
- Runs 2 (not recorded on this branch) and 3: see attempts.md. Run 3 (02:21 UTC): overpass-api.de unreachable, overpass.private.coffee returned an error page, maps.mail.ru only probed (504). api.openstreetmap.org worked for both circuits.
- The earlier Dec 16 failures were Overpass overload, per the task description; this was not re-verified.

## Prototype: TUM widths on the OSM centerline (2026-12-17)
Files: `prototype/align.py` (code), `prototype/*-edges.geojson` (left edge, right edge, centerline in lat/lon), `prototype/*-preview.svg`. Source data: `raw/tum-*.csv` (TUMFTM racetrack-database, LGPL-3.0), `raw/bacinger-*.geojson` (MIT).

Method: the TUM file is a centerline in local metres plus width left and right. I fitted it (rotation and shift, no scaling) to the OSM motor raceway ways, ignoring the worst 15% of points (pit lane, alternates). Then I moved each point sideways by its left and right width.

| | Spa | Red Bull Ring |
|---|---|---|
| Distance from TUM centerline to OSM centerline: median | 0.9 m | 1.0 m |
| 90th percentile | 2.4 m | 2.9 m |
| Worst point | 5.8 m | 5.2 m |
| Share of points within 3 m | 98% | 91% |
| Total width min / mean / max | 7.9 / 9.8 / 16.4 m | 10.2 / 11.0 / 13.7 m |

- Result: TUM fits OSM well at both circuits, so edges for the whole lap can be built. Verdict with TUM: EDGES (generated), accuracy about 1 to 3 m on position.
- bacinger/f1-circuits (GeoJSON line, about 150 and 80 points): it lies within a median of 1.2 m (Spa) and 2.3 m (Red Bull Ring) of the aligned TUM centerline. It is a centerline only, with no widths, so it adds nothing for edges. Use it only as a cross-check.
- Not checked: the widths themselves against reality. Satellite imagery could not be fetched here because the sandbox proxy blocks the imagery hosts (Esri, Google, EOX, swisstopo: HTTP 403). The only outside figure is MotoGP's 12 m for the Red Bull Ring, close to TUM's 11.0 m mean.
- Caveat: TUM's centerline is smoothed and its width source and date are not stated in the README I read.
