# WDGWars territory endpoint findings

What `GET https://wdgwars.pl/api/member-territories` answers, how large and how fresh the answer
is, and how the site's own map draws it. Measured on 2026-12-15, for the territory overlay (#690)
and its fetch (#694). The database that holds the answer is in `docs/territory-findings.md`.

**The whole world comes back gzipped at 3.9 MB, in 3.4 to 4.3 s on Wi-Fi and 3.9 to 4.3 s on
mobile data, most of it the server's wait before the first byte. There is no `ETag` or
`Last-Modified`, so no conditional GET. The grid is rebuilt about every five minutes. A missing or
wrong key is a plain 401. The site's map asks for a bounding box, and the endpoint honors one.**

## Method

- curl 8.7.1 from the MacBook Pro, over HTTP/1.1 as `ureq` speaks it, following no redirect. Each
  request sent `User-Agent: wartui/0.3.0`, the agent #692 names, curl's default `Accept: */*`, the
  `Accept-Encoding` under test, and the key in `X-API-Key` unless the row says otherwise.
- Wi-Fi is a home connection. Mobile data is the same laptop on a phone's hotspot.
- Each body was saved outside the repository and decoded with `gzip` or `brotli` to check its size
  and read `grid_through`. No body, key or coordinate of a response is in this document.
- The site's map is its MapLibre page, saved from a logged-in browser and read as a file.
- Every request was approved by the operator one at a time. None was retried.

## Encoding and size

The whole-world answer, with no query string:

| `Accept-Encoding` sent | `Content-Encoding` back | On the wire, bytes | Decoded, bytes | First byte, s | Done, s | Network |
| --- | --- | --- | --- | --- | --- | --- |
| `gzip` | `gzip` | 3,894,592 | 54,612,086 | 3.17 | 4.34 | Wi-Fi |
| `br` | `br` | 4,542,563 | 54,612,086 | 2.86 | 3.86 | Wi-Fi |
| `gzip, br` | `gzip` | 3,894,818 | 54,612,974 | 2.80 | 3.36 | Wi-Fi |
| `gzip` | `gzip` | 3,894,749 | 54,616,267 | 2.39 | 3.90 | Mobile data |
| `gzip` | `gzip` | 3,894,749 | 54,616,267 | 2.54 | 4.32 | Mobile data |

The answer held 294,958 cells and 25,981 gang hulls in the first request and 294,962 and 25,983 in
the third, a rebuild apart.

- **The server prefers gzip.** Offered both, it picks gzip, and its brotli is 17% larger than its
  gzip of the same document.
- **Most of a fetch is the wait for the first byte**, 2.4 to 3.2 s on either network, in which the
  server builds the answer. The 3.9 MB then arrives in 0.6 to 1.2 s on Wi-Fi and 1.5 to 1.8 s on
  mobile data, 2.2 to 2.6 MB/s.
- **The body is chunked.** There is no `Content-Length`, so a progress bar has no total.

## Headers

On a 200, the headers that bear on a client:

| Header | Value |
| --- | --- |
| `Content-Type` | `application/json` |
| `Transfer-Encoding` | `chunked` |
| `Cache-Control` | `private, max-age=60` |
| `Vary` | `Accept-Encoding` |
| `ETag`, `Last-Modified` | Not sent |
| `Content-Length` | Not sent |
| Rate limit (`Retry-After`, `X-RateLimit-*`, `RateLimit-*`) | Not sent |
| `Set-Cookie` | A PHP session cookie, a week long |
| `Server`, `cf-cache-status` | `cloudflare`, `DYNAMIC`: Cloudflare passes it through uncached |

With no validator, a conditional GET is not possible: every refresh is the whole answer.

## Freshness

`grid_through` against when the request was sent, all UTC. From 21:28 the request was the cheap
probe below.

| Sent | `grid_through` |
| --- | --- |
| 21:18:40 | 21:14:57 |
| 21:20:20 | 21:14:57 |
| 21:24:34 | 21:20:45 |
| 21:28:19 | 21:24:01 |
| 21:30:20 | 21:24:01 |
| 21:32:21 | 21:29:35 |
| 21:34:21 | 21:29:35 |
| 21:36:22 | 21:34:01 |
| 21:38:22 | 21:34:01 |
| 21:40:23 | 21:34:01 |
| 21:42:23 | 21:39:57 |
| 21:44:24 | 21:39:57 |
| 21:46:25 | 21:44:52 |
| 22:12:30 | 22:09:58 |

**The grid is rebuilt about every five minutes**: seven values in 30 minutes, 3 min 16 s to
5 min 56 s apart, each 1.5 to 6.5 minutes old when read. A comment in the site's map script says
every 2 hours; the answers show five minutes. Any refresh interval the overlay offers, 1 h included,
fetches a newer grid.

A request for a box that holds no cell is a cheap way to read `grid_through`: 164 bytes on the wire,
228 decoded, answered in 0.3 to 0.8 s.

## A missing or wrong key

| Request | Status | Body | Notes |
| --- | --- | --- | --- |
| No `X-API-Key` | 401 | `{"ok":false,"error":"Missing or invalid API key"}` | No redirect, `Cache-Control: no-store, no-cache, must-revalidate`, not compressed |
| `X-API-Key` of a made-up value | 401 | The same | The same |

Neither redirects to `/login`. The two cannot be told apart from the answer.

## Query parameters

The site's map asks for `/api/member-territories?compact=1&slim=1&zoom=<z>&bbox=<west,south,east,north>`,
with `z` the map's zoom rounded down. The endpoint honors each:

| Parameter | Effect |
| --- | --- |
| `bbox=w,s,e,n` | Only the cells whose square touches the box, its edges included, and the hulls around it. A 1° by 0.6° box gave 308 cells, exactly what the whole answer holds under that rule, and 33 hulls |
| `compact=1` | Cells drop `gang`, `color` and `logo`, and `gangs` holds only the gangs in the answer. `count` and `gang_id` match the whole answer |
| `slim=1` | Hulls drop `gang`, `color` and `logo` |
| `zoom=z` | Below 6, no cells, only hulls (`zoom_skipped_cells: true`). At 6 and above, cells and no hulls (`zoom_skipped_hulls: true`). Tried at 5 and 8 |

A narrowed answer also carries `bbox`, `zoom`, `compact`, `slim` and `solo_cells`, pairs of
numbers that the site's "lone" layer draws and the overlay does not need, and puts `cells` after
`grid_through`. The key order is not fixed.

Sizes for that 1° by 0.6° box, on Wi-Fi:

| Query | On the wire, bytes | Decoded, bytes | Done, s |
| --- | --- | --- | --- |
| `bbox` alone | 22,677 | 120,597 | 0.31 |
| `compact=1&slim=1&zoom=8&bbox` | 3,563 | 31,935 | 0.29 |
| `compact=1&slim=1&zoom=5&bbox` | 1,730 | 9,085 | 0.81 |

## The largest request

#694 asks for a rectangle of whole 1° tiles, at most 8 a side. One request, also on 2026-12-15,
asked for the largest: `compact=1&slim=1&zoom=8` with an 8° by 8° box on whole degrees, over a
dense part of Europe that is not the operator's. It went over HTTP/2 with `Accept-Encoding: gzip`,
and the network was not noted.

| Measure | Value |
| --- | --- |
| Status | 200, `Content-Encoding: gzip`, `Cache-Control: private, max-age=60` |
| On the wire | 178,954 bytes |
| Decoded | 1,962,769 bytes |
| First byte | 0.98 s |
| Done | 1.21 s |
| Cells | 20,916, each corner once, each on the 0.02° grid, each gang listed |
| Gangs | 65 |
| Hulls | None, with `zoom_skipped_hulls: true` |
| `solo_cells` | 1,280 pairs |

- **The server serves the box whole.** Nothing was cut or refused, and `ok` was true.
- **80 of the cells lie outside the box's tiles.** Their squares touch its edge: corners one step
  south or west of it, or on its north or east edge. The region import skips them, and stores
  20,836.
- **60 of the 64 tiles hold a cell.** The busiest holds 1,720, and the median tile 255.
- **The caps have room.** The decoded body is 6% of #694's 32 MiB cap, and the cells 13% of its
  160,000 stored.
- **The import took 0.21 s on the MacBook Pro**, a release build fed the gzipped answer by a local
  listener, with a peak memory footprint of 3.9 MB for the whole test process. A phone's time is
  #700's to measure.

## The site's map

Read from the map page's own script.

- **A cell's point is its south-west corner.** The map draws the ring `[lng, lat]`,
  `[lng + grid_lng, lat]`, `[lng + grid_lng, lat + grid_lat]`, `[lng, lat + grid_lat]`: a cell runs
  north and east from its point. This confirms what the hulls in the saved answer suggested.
- **Cells**: a fill in the gang's color at opacity 0.58, and an outline in the same color, 0.7 px
  wide at opacity 0.55. The viewer's own cells use 0.75, and a 1.4 px line at 0.95. Unheld cells
  get nothing: the site draws no grid.
- **Zoom**: the cell layers have no zoom limit. The server returns no cells below zoom 6, so cells
  are drawn from 6 up to the map's maximum of 20. The map's minimum zoom is 2.
- **`gang_hulls`**: each hull is a ring of `[lat, lng]` pairs, filled in its gang's color at opacity
  0.35 with no outline, in a layer with `maxzoom: 6`. Hulls stand in for cells below zoom 6.
- **Refresh**: the map asks again after every pan or zoom, every 5 minutes while the page is shown,
  and on return to the page after 2 minutes away.

## What it says

- **#694 turns on `ureq`'s `gzip` feature only.** The server prefers gzip, and its brotli is
  larger.
- **The body deadline** has to cover 3.9 MB after the first byte, which came 2.4 to 3.2 s after
  the request. Both links here took under 2 s for the body. `upload::http::agent()`'s 60 s for a
  whole body holds while a link carries at least 65 kB/s, about 0.5 Mbit/s. A weak tether can fall
  below that, so #694's own deadline is a choice about the weak link, which was not measured.
- **No conditional GET.** The answer has no validator, so the "Later" item in #690 is moot.
- **A refused key is a 401 with a JSON body**, the same for a missing key and a wrong one. The
  `/login` redirect the upload client maps is not what this endpoint sends, though mapping it costs
  nothing.
- **Every refresh interval finds newer data.** The grid moves every five minutes. A refresh
  interval is a choice of data cost against freshness, never a wasted fetch.
- **A bounding box works.** A box cuts a fetch from 3.9 MB to kilobytes, so #690 fetches by box.
- **#698's styles**: fill 0.58, outline 0.7 px at 0.55, in the gang's color.
- **#700's draw boundary**: the site switches from hulls to cells at zoom 6.

## Not measured

- **`zoom` at 6 exactly.** The boundary of 6 is from the script's comment and its hull layer's
  `maxzoom`, and from answers at 5 and 8.
- **A box larger than 8° a side.** #694 never asks for one.
- **A weak mobile link.** Both mobile fetches were from one place, back to back.
- **Whether `grid_through` keeps a five-minute pace** at other times of day. The samples here
  ran from 21:18 to 22:12 UTC on a Tuesday.
- **HTTP/2.** The site offers it, and `ureq` does not speak it.
- **A rate limit.** Nothing advertised one, and no request was repeated fast enough to find one.
