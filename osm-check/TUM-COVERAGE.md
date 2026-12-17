# TUM racetrack-database coverage (checked 2026-12-17)

Source: README of https://github.com/TUMFTM/racetrack-database (LGPL-3.0). 25 tracks. I downloaded all 25 files and measured each lap length (sum of segments).
How TUM made it: centerline from OpenStreetMap GPS points, smoothed. Widths read from satellite images by an image-processing program. Quality varies by location (their words).

| TUM file | Lap m (measured) | Mean width m | Note |
|---|---|---|---|
| Austin | 5508 | 13.9 | F1 |
| BrandsHatch | 3905 | 9.2 | DTM; probably GP layout (not checked) |
| Budapest | 4377 | 10.0 | F1 |
| Catalunya | 4650 | 11.2 | F1; layout version not checked |
| Hockenheim | 4569 | 12.6 | F1 / DTM |
| IMS | 4022 | 15.3 | IndyCar, road-course length (not checked) |
| Melbourne | 5299 | 12.3 | F1; official length was about 5303 m before the 2022 change and 5278 m after, so likely the OLD layout (from memory, not verified) |
| MexicoCity | 4297 | 12.2 | F1 |
| Montreal | 4358 | 9.7 | F1 |
| Monza | 5790 | 9.4 | F1 |
| MoscowRaceway | 4063 | 11.7 | DTM |
| Norisring | 2296 | 15.9 | DTM |
| Nuerburgring | 5144 | 11.8 | GP circuit |
| Oschersleben | 3692 | 10.6 | DTM |
| Sakhir | 5406 | 13.4 | GP layout |
| SaoPaulo | 4305 | 11.9 | F1 |
| Sepang | 5537 | 14.6 | F1 |
| Shanghai | 5445 | 13.0 | F1 |
| Silverstone | 5887 | 13.8 | F1 |
| Sochi | 5841 | 12.6 | F1 (no longer on the calendar) |
| Spa | 7000 | 9.8 | F1 |
| Spielberg | 4315 | 11.0 | F1 |
| Suzuka | 5803 | 9.8 | F1 |
| YasMarina | 5547 | 12.9 | F1; official length is 5281 m since the 2021 rebuild, so this is the OLD layout (from memory, not verified) |
| Zandvoort | 4316 | 10.5 | DTM; F1 layout is about 4259 m, so layout version not checked |

## F1 2026 calendar vs TUM
The calendar has 24 rounds in most sources. One ESPN headline says Bahrain and Saudi were cancelled (22 rounds). I could not open the article. The circuit list below is from the race names and venues in search results plus my own knowledge. The official FIA page could not be opened (host blocked), so treat it as unverified.

| Covered by TUM (16) | NOT in TUM (8) |
|---|---|
| Melbourne*, Shanghai, Suzuka, Sakhir, Montreal, Catalunya, Spielberg, Silverstone, Spa, Budapest, Zandvoort, Monza, Austin, Mexico City, Interlagos, Yas Marina* | Jeddah, Miami, Monaco, Madrid (new in 2026), Baku, Singapore, Las Vegas, Lusail (Qatar) |

\* layout may be outdated (see table).

## iRacing and the series you care about
NOT DONE properly. iracing.com and the track-list sites I found (coachdaveacademy.com, traxion.gg) are blocked in this sandbox, and the search results did not contain a full list. Per-series track lists for F1, F2, F3, GT3, GT2 and LMDh/LMP2 were not found. I did not verify that iRacing has an F2 car at all.
Without the list, the safe statement is: TUM covers 25 tracks and iRacing has well over 100 track configurations, so many will be missing. Well-known road circuits that are NOT in TUM include (from memory, unverified against iRacing): Daytona road course, Sebring, Road America, Watkins Glen, Laguna Seca, Lime Rock, Virginia International, Mid-Ohio, Road Atlanta, Sonoma, Long Beach, Imola, Le Mans, Paul Ricard, Fuji, Okayama, Bathurst, Phillip Island, Oulton Park, Donington, Mugello, Algarve, Misano, Kyalami, Monaco, Baku, Jeddah, Miami, Las Vegas, Lusail, Singapore.
To finish this: allow iracing.com (or provide the iRacing track list export / data API `track/get` output), plus the series season schedules.

---
## iRacing coverage (added 2026-12-17, run with iracing-week-planner.tmo.lol allowed)

Source: the data bundled inside https://iracing-week-planner.tmo.lol/main.js (its open-source repo is github.com/tmoitie/iRacing-week-planner). It holds the CURRENT season schedule, which is 2027 Season 1 (15 Dec 2026 to 9 Mar 2027): 150 series with tracks per week and car classes. It also lists 155 track packages (75 road). No login was needed. Extracted per-series track lists: `iracing/series-tracks-2027s1.json`.
Limits: this is one season only. Other seasons rotate in other tracks, so the full-catalog numbers are higher. I matched tracks to TUM by circuit name only. I did NOT check that the iRacing layout equals the TUM layout, except to flag obvious variants.

Series mapping (names in iRacing):
- F1: "Formula A" (Mercedes-AMG W13): Cosworth Cup Grand Prix, Grand Prix Tour (24 weeks), plus the Fixed versions.
- F2: NOT FOUND. No Formula 2 car in this schedule. Nearest are Formula B (Super Formula), Formula C (Dallara F3, Super Formula Lights).
- F3: "Formula C - Dallara F3 Series" (and Fixed). Also FIA F4 series, checked as a bonus.
- GT3: GT Sprint, GT Endurance, GT3 Challenge Fixed, GT3 Regional Tour (3 regions), iRacing DTM (GT3). Creventic and Nurburgring Endurance use GT3-based cars and are listed separately.
- GT2: NOT FOUND. No series or car class named GT2 anywhere in this schedule.
- LMP/LMDh: "LMPH" read as LMDh/GTP/hypercar. Series: IMSA iRacing Series (and Fixed), IMSA Endurance, Global Endurance Tour, Prototype Challenge (GTP), LMP2 Challenge (Dallara P217). Hypercar as a name does not appear.

| Class (2027 S1) | Different tracks | In TUM | Missing |
|---|---|---|---|
| F1 (Formula A) | 25 | 14 (56%) | 11 |
| F3 (Dallara F3) | 12 | 8 (66%) | 4 |
| GT3 (all GT3 series) | 41 | 12 (29%) | 29 |
| LMDh/GTP + LMP2 | 12 | 3 (25%) | 9 |
| All four combined | 50 | 16 (32%) | 34 |
| (bonus) FIA F4 | 42 | 8 (19%) | 34 |

Variant layouts that match TUM by circuit name but may not match the shape: Catalunya "Historic" (F1, Creventic), Spa "2010" (F3), Zandvoort "2009" (F3), Nurburgring "BES/WEC" and "Sprintstrecke", Silverstone "National" (F4).

F1 class, covered by TUM (14): Catalunya (Historic), Monza, Silverstone, Suzuka, Montreal, Interlagos, Red Bull Ring, Zandvoort, COTA, Spa, Nurburgring GP, Hungaroring, Mexico City, Hockenheim.
F1 class, missing (11): Paul Ricard, Imola, Phillip Island, Mugello, Miami, Long Beach, Aragon, Algarve, Fuji, Road America, Magny-Cours.

Missing from TUM across the four classes (34): Adelaide, Algarve, Imola, Mugello, Canadian Tire (Mosport), Paul Ricard, Zolder, Magny-Cours, Le Mans, Daytona road course, Fuji, Long Beach, Miami, Mid-Ohio, Misano, Motegi, Aragon, Mount Panorama, Okayama, Oran Park, Oulton Park, Phillip Island, Road America, Road Atlanta, Sachsenring, Sandown, The Bend, Sonoma, St. Petersburg, Tsukuba, VIR, Watkins Glen, Laguna Seca, Winton.

Also: F1-calendar circuits in TUM but with NO iRacing use in these classes this season: Melbourne, Sakhir, Shanghai, Sepang, Sochi, Yas Marina (not checked whether iRacing has them at all).
