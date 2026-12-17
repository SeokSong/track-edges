# Attempts

## Run 1 (about 02:00 UTC, 2026-12-17)

Problem type: the network is BLOCKED by this sandbox's policy. It is not a busy-server problem.
Every host was refused by the agent proxy with HTTP 403 ("this session's network settings don't allow this host"). No request reached OSM.

Requests (all Spa-Francorchamps; Red Bull Ring not tried, since the same hosts are blocked and the rule is to avoid wasted requests):

| Time (UTC) | Endpoint | Result | Bytes | Seconds |
|---|---|---|---|---|
| 02:00:41 | https://overpass-api.de/api/interpreter | proxy CONNECT 403 | 0 | 0.35 |
| 02:00:45 | https://overpass.private.coffee/api/interpreter | proxy CONNECT 403 | 0 | 0.27 |
| 02:00:45 | https://maps.mail.ru/osm/tools/overpass/api/interpreter | proxy CONNECT 403 | 0 | 0.27 |
| 02:00:45 | https://api.openstreetmap.org/api/0.6/map?bbox=5.955,50.425,5.995,50.450 | proxy CONNECT 403 | 0 | 0.27 |

No retries: a 403 from the proxy is a policy block, not "at capacity". Retrying cannot help.

## Run 3 (2026-12-17, 02:21 UTC)

The network is now OPEN for some hosts (run 1 saw 403 blocks). Overpass servers failed; the plain OSM API worked.

| Time (UTC) | Endpoint | Result | Bytes | Seconds |
|---|---|---|---|---|
| 02:21:11 | overpass-api.de (probe) | no connection (000) | 0 | 4.8 |
| 02:21:16 | overpass.private.coffee (probe, no query) | 400 | 593 | 0.6 |
| 02:21:16 | maps.mail.ru (probe, no query) | 504 | 160 | 1.1 |
| 02:21:24 | overpass-api.de, Spa query (POST) | no connection (000) | 0 | 4.8 |
| 02:21:29 | overpass.private.coffee, Spa query | 200 but an XML error page, no data | 634 | 0.4 |
| 02:21:29 | overpass-api.de, Red Bull Ring query | no connection (000) | 0 | 5.0 |
| 02:21:34 | overpass.private.coffee, Red Bull Ring query | 200 but an XML error page, no data | 634 | 0.4 |
| 02:21:42 | api.openstreetmap.org/api/0.6/map Spa bbox | 200 OK | 4459077 | 1.6 |
| 02:21:43 | api.openstreetmap.org/api/0.6/map Red Bull Ring bbox | 200 OK | 2895336 | 1.7 |

Source 3 (maps.mail.ru) was only probed, not queried. No retries were made.
