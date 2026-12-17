# Track edges for tracks TUM does not have: design (2026-12-17)

Scope (your classes, iRacing 2027 S1 schedule): F1 (Formula A), F3 (Dallara F3), Super Formula, Super Formula Lights, GT3, LMDh/GTP + LMP2 (IMSA, Global Endurance Tour). F2 and GT2 do not exist in the schedule.

## Numbers
51 different tracks. TUM covers 16 (31%). 35 are missing.
- Super Formula: 12 tracks, TUM covers 8. Missing: Paul Ricard, Okayama, Mugello, Road America.
- Super Formula Lights: 12 tracks, TUM covers 6. Missing: Algarve, Bugatti (Le Mans), Sebring, VIR, Road America, Laguna Seca. Its Spa layout is "Bike", which probably differs from TUM's F1 shape (not checked).
- Layout variants that need a shape check even where TUM has the circuit: Catalunya "Historic", Spa "Bike"/"2010", Zandvoort "2009", Nurburgring BES/WEC and Sprint.

## Build order (most classes first)
1. Paul Ricard (5 classes), Road America (5), Imola (3), Mugello (3), VIR (3).
2. Phillip Island, Long Beach, Aragon, Algarve, Fuji, Daytona road, Watkins Glen, Motegi, Canadian Tire, Okayama, Laguna Seca, St. Petersburg, Oran Park, Bugatti (Le Mans), Miami, Magny-Cours.
3. The 10 GT3-only tracks last.

## Recommendation: build ahead of time, not on the spot
Downloading and turning OSM into edges at runtime is fragile: picking the right ways for a given iRacing layout needs a check by a person or a test. So:
- Ship a data file of finished tracks, keyed by iRacing track package id and layout (both are in the week planner data).
- At runtime, if a track is not in the file, draw the centerline only (or centerline plus a default width, clearly marked as an estimate). Do not guess silently.
- A script (like `prototype/align.py`) builds each new track offline and prints a quality report. Then it goes into the file.

## Per-track pipeline (offline script)
1. Fetch OSM raceway ways for the circuit (OSM API worked here; Overpass did not).
2. Pick the ways for the iRacing layout and join them into one loop. This is the hard, partly manual step. Check: loop length within about 2% of iRacing's published layout length (not yet sourced).
3. Widths, first match wins:
   a. TUM file, if present and the aligned fit passes (median under 3 m, as at Spa and Red Bull Ring).
   b. OSM `area:highway` polygons or `width` tags if the circuit has them (none at Spa or Red Bull Ring; other circuits not yet checked).
   c. Measure from satellite imagery (your idea): find a feature of known width next to the track, such as the start/finish gantry, pit lane or a marked track width in the circuit's FIA licence document, then convert pixels to metres. Check on 3 to 5 sample points and use the median. Needs imagery access (blocked here) or a manual step on your machine.
   d. Default by class, labelled "estimate". F1 and Super Formula tracks are typically 12 to 15 m wide, from TUM's means (9.4 to 15.9 m). Keep this as a last resort.
4. Generate left and right edges (offset by width, as in the prototype). Smooth tight corners so edges do not cross.
5. Store: edges, width source (TUM / OSM / satellite / default), fit quality, date.

## Open questions
- Satellite imagery: allow an imagery host in the sandbox, or do this step on your machine.
- Imagery licensing: not researched. Only measuring widths (numbers) from imagery should be fine, but this is not checked.
- Licences: TUM is LGPL-3.0 and OSM is ODbL (needs attribution, "© OpenStreetMap contributors"). Check what this means for shipping the data file in the app.
- Does the app have its own recorded laps? If so, they can pick the right OSM ways for a layout and check the fit, without a download.
