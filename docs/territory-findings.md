# Territory database findings

What the territory database (`crates/wartui-core/src/territory.rs`) costs to fill and to read, on
the machines wartui runs on, and why its primary key is `(band, lng, lat)` with no R-tree. Measured
on 2026-12-15. [The overlay on a phone](#the-overlay-on-a-phone) follows the database into the app:
what the Map tab's territories cost to draw on four Android devices as one GeoJSON text, and the
zoom limits set from it, measured on 2026-12-16. [The overlay as vector
tiles](#the-overlay-as-vector-tiles) compares that with tiles, which the app draws, measured on
2026-12-23.

The question behind it: the map asks for the held cells in its view, and the answer has to come back
fast on a low-powered device with nothing in the page cache. A desktop's timing says little about
that, so four layouts were measured from a WiFi Pineapple Pager up to a laptop.

What the site's endpoint answers, and how fast, is in `docs/territory-endpoint-findings.md`.

## Method

A standalone bench program, kept out of the repository, built each layout on the SQLite that
`rusqlite` bundles (3.55.0, `libsqlite3-sys` 0.41.0) and cross-compiled for each machine. Its input
was one saved answer from the site: 294,530 cells and 744 gangs, every cell on a 0.02° grid. No
part of that answer is in the repository. This document holds counts and timings only.

Every layout opened its file as the capture store does: WAL, `synchronous=NORMAL`, 4 KiB pages,
SQLite's default 2 MiB cache. An import was one transaction, streamed from the input, with the
checkpoint timed apart from the commit. Each layout's import and reads ran in processes of their
own, so a peak is one phase's.

### The layouts

| | Tables | A view's read |
| --- | --- | --- |
| L1 | `cell`, primary key `(lat, lng)`, `WITHOUT ROWID` | One range over the view's latitudes, filtered by longitude. Also measured as one seek per grid row |
| L2 | `cell` keyed by one integer that packs the corner, and an `rtree_i32` of the corners | The R-tree, joined to `cell` for the gang |
| L3 | L1's `cell`, and an `rtree_i32` whose id carries the gang | The R-tree alone. Filled as cells arrive, and again in Z-order after the last cell |
| L4 | `cell`, primary key `(band, lng, lat)`, `WITHOUT ROWID`, where `band` is the latitude in whole bands of 1°, and again of 0.25° | One range per band the view touches |

Every layout also holds the `gang` table and the one-row `grid` table.

The float `rtree` was measured in L2's place and dropped. It stores 32-bit floats, which hold 24
bits of a coordinate that needs 28, rounded outward. It cannot give a corner back, so it needs the
join, and it returns more than was asked, so it needs the exact rule applied again. It was the same
size as `rtree_i32` and no faster.

### The reads

| Read | Cells |
| --- | --- |
| A phone-sized city view | 106 |
| A metro area | 1,375 |
| A state's box, 5.9° by 7.76° | 5,092 |
| The densest box of that size anywhere | 25,734 |
| That box grown about its center | 31,081, and 103,927 |
| Every cell | 294,530 |
| The whole world under a cap of 30,000 cells | Refused |

A read is what the module does: a read-only connection of its own, the grid step and the cells in
one read transaction, the cells sorted into row order, then joined into runs. Each layout had to
return exactly the cells a scan of the input finds under the edge rules, or its numbers were void.
All did, on every machine.

- **Cold** is the first read after the database's pages are evicted
  (`posix_fadvise(POSIX_FADV_DONTNEED)` on the file) through a new connection. `/proc/self/io` gave
  the bytes each cold read fetched from storage, which is also the proof that the eviction worked:
  a cold read of every cell fetched the whole file. No root was needed.
- **Warm** is the same read with the pages in the page cache, through a new connection.
- Times are the median and the worst of 7 cold and 15 warm runs, in milliseconds. The Pager ran 3
  and 5.

### The machines

| Machine | Processor | Storage | Notes |
| --- | --- | --- | --- |
| WiFi Pineapple Pager | MT7628, one 32-bit MIPS core | eMMC, ext4 | No `/proc/self/io`, so no byte counts. L2 was stopped after its first import, and L3 in Z-order was not run |
| Raspberry Pi Zero 2 W | Four Cortex-A53, 512 MB | microSD, ext4 `noatime` | The worst case the design is held to |
| Raspberry Pi 4 | Four Cortex-A72 | SSD over USB, ext4 `noatime` | |
| Raspberry Pi 5 | Four Cortex-A76 | Intel Optane NVMe, ext4 `noatime` | 16 KiB kernel pages |
| Samsung Galaxy S20 FE | Snapdragon 865, Android 13 | UFS, f2fs | From `/data/local/tmp`, pinned to a slow core, then to the four faster ones |
| Google Pixel 8 | Tensor G3, Android 17 | UFS, f2fs | From `/data/local/tmp`, pinned to a slow core, then to the fastest |
| MacBook Pro | M3 Max | SSD | Warm only: macOS has no way to evict one file. No peak memory |

A phone's `/data/local/tmp` is on the same flash and filesystem as an app's files directory, so the
storage is the app's. The scheduling is not: a foreground app runs on the faster cores, and the two
pinned runs bound it.

## Results

Every read time is in milliseconds, as median / worst.

### The file

| | L1 | L2 | L3 | L3, Z-order | L4, 1° | L4, 0.25° |
| --- | --- | --- | --- | --- | --- | --- |
| file, MiB | 7.6 | 26.2 | 24.4 | 25.3 | 8.2 | 8.3 |
| of which `cell`, MiB | 7.6 | 8.0 | 7.6 | 7.6 | 8.2 | 8.3 |
| of which the R-tree's nodes, MiB | — | 12.3 | 12.3 | 13.2 | — | — |
| of which the R-tree's `_rowid` table, MiB | — | 5.8 | 4.4 | 4.4 | — | — |

The R-tree holds 9,443 nodes for 294,530 cells, 31 to a node. SQLite caps a node at 51 entries
whatever the page size, so the tree's size does not come down with larger pages. No read uses the
`_rowid` table.

### Raspberry Pi Zero 2 W, microSD

| figure | L1 | L2 | L3 | L3, Z-order | L4, 1° | L4, 0.25° |
| --- | --- | --- | --- | --- | --- | --- |
| import into an empty file, s | 2.54 | 21.74 | 22.43 | 22.92 | 3.18 | 2.98 |
| of which the R-tree, s | — | 18.82 | 18.62 | 20.33 | — | — |
| commit, ms | 30 | 88 | 81 | 96 | 32 | 32 |
| checkpoint, ms | 811 | 2756 | 2536 | 2668 | 887 | 882 |
| replacement, R-tree emptied with `DELETE`, s | — | 51.28 | 51.51 | 53.06 | — | — |
| replacement, s | 2.59 | 22.03 | 22.58 | 23.82 | 3.22 | 3.02 |
| WAL at the commit, MiB | 7.7 | 26.4 | 24.6 | 25.5 | 8.3 | 8.4 |
| peak memory, MiB | 9.6 | 24.1 | 31.8 | 27.3 | 9.6 | 9.6 |

"Replacement" is an import over an existing set, which is what a refresh does. For an R-tree it
drops and creates the tree inside the transaction.

Reads cold, in ms, with the KiB fetched from the card in parentheses:

| read | L1 | L1, a seek per row | L2 | L3 | L3, Z-order | L4, 1° | L4, 0.25° |
| --- | --- | --- | --- | --- | --- | --- | --- |
| City view | 14.3 / 14.5 (104) | 13.7 / 14.4 (100) | 29.0 / 29.7 (252) | 21.7 / 22.3 (176) | 16.1 / 16.3 (152) | 10.8 / 11.2 (76) | 11.2 / 14.0 (212) |
| Metro | 34.1 / 34.6 (304) | 34.6 / 36.2 (292) | 70.5 / 71.3 (540) | 45.8 / 46.3 (340) | 35.8 / 35.9 (468) | 22.3 / 24.9 (236) | 21.0 / 23.9 (232) |
| State box | 169 / 171 (1,280) | 179 / 180 (1,208) | 248 / 282 (1,836) | 119 / 119 (824) | 65.5 / 65.6 (676) | 49.9 / 57.4 (396) | 60.8 / 61.1 (540) |
| Densest box | 311 / 368 (2,488) | 287 / 288 (2,144) | 790 / 922 (5,476) | 565 / 570 (3,248) | 298 / 299 (2,112) | 212 / 250 (1,564) | 207 / 210 (1,572) |
| 31k-cell read | 329 / 337 (2,676) | 314 / 319 (2,396) | 873 / 1,040 (6,060) | 532 / 537 (3,528) | 346 / 347 (2,548) | 240 / 240 (1,756) | 245 / 250 (1,900) |
| 104k-cell read | 683 / 762 (5,340) | 722 / 722 (5,312) | 2,233 / 2,556 (14,724) | 1,281 / 1,497 (7,548) | 1,032 / 1,072 (7,728) | 692 / 695 (4,472) | 730 / 798 (4,968) |
| Every cell | 1,306 / 1,350 (7,788) | 2,203 / 2,304 (7,788) | 4,681 / 5,064 (25,860) | 2,892 / 3,124 (15,108) | 2,734 / 2,820 (18,816) | 1,612 / 1,647 (8,412) | 1,722 / 1,753 (8,488) |
| World, refused by a 30k cap | 98.2 / 98.5 (1,064) | 679 / 684 (1,064) | 580 / 582 (3,432) | 340 / 345 (1,928) | 321 / 325 (2,192) | 161 / 163 (940) | 217 / 222 (940) |

Reads warm, in ms:

| read | L1 | L1, a seek per row | L2 | L3 | L3, Z-order | L4, 1° | L4, 0.25° |
| --- | --- | --- | --- | --- | --- | --- | --- |
| City view | 4.75 / 5.13 | 4.74 / 4.88 | 5.37 / 5.57 | 4.83 / 4.94 | 4.50 / 4.98 | 4.26 / 4.56 | 4.06 / 4.56 |
| Metro | 10.4 / 10.6 | 11.1 / 11.3 | 14.9 / 15.0 | 11.3 / 11.5 | 10.9 / 11.3 | 8.44 / 8.90 | 8.46 / 8.71 |
| State box | 39.7 / 39.9 | 49.6 / 57.0 | 44.3 / 62.8 | 29.2 / 29.9 | 27.3 / 27.8 | 21.3 / 21.6 | 23.2 / 23.5 |
| Densest box | 109 / 110 | 106 / 135 | 195 / 208 | 127 / 144 | 122 / 123 | 89.3 / 91.0 | 89.6 / 90.2 |
| 31k-cell read | 125 / 126 | 124 / 130 | 233 / 241 | 150 / 158 | 147 / 168 | 105 / 105 | 107 / 107 |
| 104k-cell read | 342 / 359 | 372 / 373 | 738 / 753 | 483 / 484 | 480 / 482 | 340 / 361 | 346 / 351 |
| Every cell | 820 / 842 | 1,661 / 1,663 | 2,179 / 2,211 | 1,361 / 1,365 | 1,360 / 1,365 | 977 / 980 | 1,042 / 1,048 |
| World, refused by a 30k cap | 83.2 / 83.5 | 657 / 659 | 203 / 234 | 127 / 128 | 127 / 147 | 99.9 / 100 | 143 / 143 |

Of L4's warm state-box read, 19.1 ms is the query, 1.3 ms the sort into row order and 0.5 ms the
join into runs. For the densest box they are 78.6, 8.2 and 2.1 ms. A read's peak memory was 15 to
20 MiB on every layout, set by the read of every cell.

### WiFi Pineapple Pager, eMMC

| figure | L1 | L2 | L3 | L4, 1° | L4, 0.25° |
| --- | --- | --- | --- | --- | --- |
| import into an empty file, s | 15.11 | 188.59 | 181.87 | 18.51 | 17.43 |
| of which the R-tree, s | — | 165.79 | 153.63 | — | — |
| replacement, R-tree emptied with `DELETE`, s | — | — | 454.06 | — | — |
| replacement, s | 17.59 | — | 182.18 | 19.10 | 18.00 |
| peak memory, MiB | 10.1 | — | 19.6 | 10.1 | 10.1 |

Reads, in ms:

| read | L1 | L3 | L4, 1° | L4, 0.25° |
| --- | --- | --- | --- | --- |
| City view, cold | 35.6 / 37.6 | 51.0 / 51.8 | 33.3 / 33.3 | 34.5 / 38.3 |
| State box, cold | 397 / 405 | 322 / 422 | 165 / 169 | 196 / 214 |
| State box, warm | 217 / 243 | 360 / 383 | 125 / 242 | 149 / 151 |
| Densest box, cold | 879 / 908 | 1,368 / 1,753 | 657 / 662 | 674 / 695 |
| Densest box, warm | 594 / 609 | 798 / 812 | 512 / 513 | 478 / 508 |
| World, refused by a 30k cap, warm | 486 / 553 | 819 / 841 | 636 / 652 | 996 / 1,010 |

The Pager is bound by its processor, not its storage: a warm read costs most of what a cold one
does. With 3 and 5 runs its figures are the least steady here.

### The state box on every machine

Cold, in ms:

| machine | L1 | L2 | L3 | L3, Z-order | L4, 1° | L4, 0.25° |
| --- | --- | --- | --- | --- | --- | --- |
| Pager | 397 / 405 | — | 322 / 422 | — | 165 / 169 | 196 / 214 |
| Pi Zero 2 W | 169 / 171 | 248 / 282 | 119 / 119 | 65.5 / 65.6 | 49.9 / 57.4 | 60.8 / 61.1 |
| Pi 4 | 59.0 / 61.4 | 76.9 / 78.2 | 39.8 / 39.9 | 19.8 / 20.0 | 16.9 / 17.1 | 19.9 / 20.1 |
| Pi 5 | 9.53 / 9.59 | 23.4 / 23.5 | 13.0 / 13.1 | 6.29 / 6.34 | 5.13 / 5.22 | 5.71 / 5.81 |
| Galaxy S20 FE, slow core | 92.3 / 93.2 | 113 / 115 | 57.5 / 57.8 | 25.8 / 26.1 | 22.2 / 22.8 | 28.8 / 29.1 |
| Galaxy S20 FE, fast cores | 52.2 / 64.1 | 73.4 / 82.7 | 36.9 / 37.4 | 11.4 / 12.0 | 11.4 / 11.9 | 13.6 / 13.7 |
| Pixel 8, slow core | 123 / 125 | 176 / 177 | 86.9 / 278 | 43.8 / 49.4 | 34.5 / 38.0 | 41.6 / 45.7 |
| Pixel 8, fast core | 49.4 / 49.6 | 66.5 / 67.7 | 32.3 / 32.4 | 12.2 / 12.4 | 11.6 / 11.8 | 14.0 / 14.3 |

Warm, in ms:

| machine | L1 | L2 | L3 | L3, Z-order | L4, 1° | L4, 0.25° |
| --- | --- | --- | --- | --- | --- | --- |
| Pager | 217 / 243 | — | 360 / 383 | — | 125 / 242 | 149 / 151 |
| Pi Zero 2 W | 39.7 / 39.9 | 44.3 / 62.8 | 29.2 / 29.9 | 27.3 / 27.8 | 21.3 / 21.6 | 23.2 / 23.5 |
| Pi 4 | 15.8 / 17.3 | 18.1 / 18.5 | 11.9 / 12.0 | 10.8 / 11.0 | 8.87 / 9.94 | 9.76 / 10.0 |
| Pi 5 | 5.82 / 5.89 | 6.30 / 6.35 | 3.97 / 4.02 | 3.59 / 3.63 | 2.94 / 2.99 | 3.25 / 3.30 |
| Galaxy S20 FE, slow core | 22.9 / 23.5 | 26.5 / 26.8 | 16.7 / 17.0 | 15.8 / 16.4 | 11.5 / 12.4 | 13.4 / 14.4 |
| Galaxy S20 FE, fast cores | 5.79 / 6.58 | 6.41 / 7.53 | 4.12 / 4.92 | 3.50 / 4.44 | 2.98 / 3.76 | 3.36 / 3.48 |
| Pixel 8, slow core | 20.0 / 33.1 | 22.8 / 36.8 | 15.0 / 26.6 | 14.2 / 21.5 | 10.6 / 16.8 | 12.9 / 20.4 |
| Pixel 8, fast core | 5.85 / 6.50 | 6.07 / 6.71 | 3.63 / 4.03 | 3.36 / 3.51 | 3.17 / 3.36 | 3.95 / 4.25 |
| MacBook Pro | 1.90 / 1.92 | 2.20 / 2.22 | 1.35 / 1.39 | 1.24 / 1.32 | 1.09 / 1.17 | 1.18 / 1.22 |

### The densest box on every machine

Cold, in ms:

| machine | L1 | L2 | L3 | L3, Z-order | L4, 1° | L4, 0.25° |
| --- | --- | --- | --- | --- | --- | --- |
| Pager | 879 / 908 | — | 1,368 / 1,753 | — | 657 / 662 | 674 / 695 |
| Pi Zero 2 W | 311 / 368 | 790 / 922 | 565 / 570 | 298 / 299 | 212 / 250 | 207 / 210 |
| Pi 4 | 104 / 108 | 255 / 257 | 159 / 162 | 93.2 / 94.2 | 65.7 / 67.6 | 65.8 / 68.6 |
| Pi 5 | 21.1 / 21.1 | 74.3 / 74.4 | 49.7 / 49.9 | 24.2 / 24.3 | 19.5 / 19.5 | 19.5 / 19.5 |
| Galaxy S20 FE, slow core | 159 / 164 | 359 / 363 | 235 / 236 | 133 / 135 | 92.1 / 92.5 | 99.8 / 101 |
| Galaxy S20 FE, fast cores | 80.3 / 84.9 | 209 / 211 | 147 / 151 | 60.3 / 64.4 | 45.1 / 48.4 | 42.9 / 44.1 |
| Pixel 8, slow core | 228 / 233 | 570 / 576 | 370 / 372 | 194 / 202 | 145 / 148 | 135 / 408 |
| Pixel 8, fast core | 65.6 / 66.6 | 183 / 185 | 121 / 123 | 54.4 / 55.6 | 37.3 / 38.1 | 37.5 / 37.8 |

Warm, in ms:

| machine | L1 | L2 | L3 | L3, Z-order | L4, 1° | L4, 0.25° |
| --- | --- | --- | --- | --- | --- | --- |
| Pager | 594 / 609 | — | 798 / 812 | — | 512 / 513 | 478 / 508 |
| Pi Zero 2 W | 109 / 110 | 195 / 208 | 127 / 144 | 122 / 123 | 89.3 / 91.0 | 89.6 / 90.2 |
| Pi 4 | 43.8 / 46.4 | 75.4 / 78.2 | 49.7 / 49.9 | 46.5 / 48.6 | 35.1 / 37.9 | 35.4 / 35.9 |
| Pi 5 | 15.9 / 16.0 | 26.4 / 26.5 | 17.4 / 17.5 | 16.3 / 16.4 | 12.8 / 12.9 | 13.0 / 13.0 |
| Galaxy S20 FE, slow core | 67.5 / 70.3 | 114 / 115 | 77.1 / 79.3 | 73.2 / 74.6 | 53.0 / 53.5 | 53.4 / 55.8 |
| Galaxy S20 FE, fast cores | 13.9 / 17.5 | 22.1 / 26.6 | 14.9 / 18.4 | 13.8 / 16.5 | 11.1 / 13.7 | 11.2 / 14.1 |
| Pixel 8, slow core | 56.2 / 71.1 | 103 / 116 | 71.4 / 80.8 | 64.3 / 72.3 | 44.4 / 53.9 | 47.3 / 55.1 |
| Pixel 8, fast core | 10.8 / 11.6 | 17.6 / 18.8 | 12.6 / 13.3 | 11.6 / 12.5 | 9.23 / 10.1 | 9.39 / 10.7 |
| MacBook Pro | 5.15 / 5.24 | 9.39 / 9.67 | 5.59 / 5.64 | 5.26 / 5.39 | 4.47 / 4.58 | 4.45 / 4.54 |

### The import on every machine

Seconds into an empty file, with the peak memory in MiB in parentheses:

| machine | L1 | L2 | L3 | L3, Z-order | L4, 1° | L4, 0.25° |
| --- | --- | --- | --- | --- | --- | --- |
| Pager | 15.11 (10) | 188.59 | 181.87 (20) | — | 18.51 (10) | 17.43 (10) |
| Pi Zero 2 W | 2.54 (10) | 21.74 (24) | 22.43 (32) | 22.92 (27) | 3.18 (10) | 2.98 (10) |
| Pi 4 | 0.98 (10) | 8.38 (24) | 8.72 (32) | 8.60 (27) | 1.26 (10) | 1.16 (10) |
| Pi 5 | 0.32 (10) | 2.50 (25) | 2.57 (40) | 2.61 (27) | 0.41 (10) | 0.39 (10) |
| Galaxy S20 FE, slow core | 1.30 (10) | 10.95 (39) | 11.37 (38) | 12.42 (41) | 1.58 (9) | 1.52 (10) |
| Galaxy S20 FE, fast cores | 0.24 (10) | 1.90 (39) | 1.85 (38) | 2.02 (41) | 0.30 (10) | 0.28 (10) |
| Pixel 8, slow core | 1.25 (9) | 10.72 (36) | 11.25 (35) | 12.59 (45) | 1.58 (10) | 1.46 (9) |
| Pixel 8, fast core | 0.17 (9) | 1.43 (36) | 1.48 (35) | 1.64 (45) | 0.29 (10) | 0.22 (10) |
| MacBook Pro | 0.12 | 0.87 | 0.88 | 0.98 | 0.17 | 0.16 |

These times are the store's alone. Fetching the answer and parsing its JSON are not in them.

### The cell under a point

L4 with 1° bands, over 1,000 held points. Every layout measured about the same,
since each reads one row by its primary key.

| machine | held connection, µs | own connection, warm, ms | own connection, cold, ms |
| --- | --- | --- | --- |
| Pager | 363 / 381 | 8.75 / 14.3 | 15.4 / 19.8 |
| Pi Zero 2 W | 43.1 / 43.2 | 2.98 / 3.64 | 5.12 / 13.8 |
| Pi 4 | 22.6 / 22.7 | 1.19 / 1.43 | 1.64 / 2.05 |
| Pi 5 | 6.2 / 6.3 | 0.29 / 0.37 | 0.46 / 0.60 |
| Galaxy S20 FE, slow core | 32.0 / 33.8 | 1.39 / 1.67 | 1.91 / 3.54 |
| Galaxy S20 FE, fast cores | 6.3 / 7.0 | 0.54 / 0.59 | 0.77 / 2.09 |
| Pixel 8, slow core | 26.0 / 26.7 | 0.99 / 2.11 | 1.33 / 2.71 |
| Pixel 8, fast core | 3.8 / 4.3 | 0.26 / 1.09 | 1.01 / 1.83 |
| MacBook Pro | 2.2 / 2.2 | 0.19 / 0.32 | — |

A cold lookup fetched 56 KiB. Opening the connection is most of a lookup that has its own.

## What it says

- **A primary key of `(lat, lng)` reads the wrong pages.** A view is a box, and that key keeps each
  grid row together. One range over the view's latitudes walks every cell in that band of latitude
  around the globe, 44,441 of them for the state box's 5,092. A seek per row skips those but lands
  on a different page for each of the box's 295 or so rows. Cold on the Zero, either way fetches
  about 1.2 MiB for the state box and takes 170 ms.
- **The R-tree joined to the cell table is the slowest read on every machine.** The tree finds the
  cells quickly, then each hit costs a lookup in a table that is still in row order: 1.8 MiB
  fetched and 248 ms for the same box.
- **An R-tree the read never leaves is better, and filled in Z-order it is close to L4.** It needs
  the gang packed into the tree's id, since the tree has nowhere else to carry it. It never beat L4
  on any read on any machine.
- **The R-tree costs five to ten times the import, three times the file and two to four times the
  memory.** Its inserts are 83 to 89% of the import that fills it, and filling it in a second pass
  at the end costs the same as filling it row by row. On the Zero the import is 22 s against 3.2 s,
  and on the Pager three minutes against 18 s.
- **Emptying an R-tree with `DELETE` costs more than filling it**: 29 s on the Zero and 255 s on
  the Pager. Dropping and creating it inside the transaction costs 0.1 s on the Zero, and a reader
  held open across that saw the old set until the commit.
- **`(band, lng, lat)` gets the R-tree's locality from an ordinary primary key.** The cells of a
  1°-tall strip of the view are contiguous, so the state box is seven short ranges and 396 KiB
  cold, a third of what `(lat, lng)` fetches. On the state box and the densest box it is the
  fastest layout, or tied for it, cold and warm, on every machine. It costs 8% more file than
  `(lat, lng)` and a quarter more import time on the Zero. `(lat, lng)` is faster only where a
  read takes most of the table: every cell, and the refusal.
- **A 1° band is the better of the two.** A 0.25° band matches it on the densest box and is slower
  on the state box and on the refusal, which pays for four times as many ranges.
- **Once the pages are in memory a read is bound by the processor**, and it is the query, not the
  sort or the join into runs, which together are about a tenth of a large read and less of a small
  one.
- **The refusal is not free.** A view past the cap reads `cap + 1` cells before it refuses: 100 ms
  warm on the Zero and about 10 ms on a phone's fast core for a cap of 30,000.
- **The import's memory does not follow the answer.** L4 peaks under 10 MiB on every machine, with
  SQLite's default cache.
- **The WAL grows to the size of the set during an import**, 8.3 MiB for L4, and the checkpoint
  that folds it back takes 0.9 s on the Zero's card.

**Decision.** The schema is L4 with 1° bands: `cell` has the primary key `(band, lng, lat)`,
`WITHOUT ROWID`, and there is no R-tree.

## The module as built

The same input, reads and points were then run through `wartui_core::territory` itself, on the
MacBook Pro and the Zero. It returned exactly the cells and runs a scan of the input finds, and its
file is the benched L4's to the byte count, 8.2 MiB.

| Pi Zero 2 W | L4, 1°, benched | the module |
| --- | --- | --- |
| import, checkpoint included, s | 4.07 | 5.34 |
| replacement, s | 4.1 | 5.29 |
| import peak memory, MiB | 9.6 | 8.9 |
| State box, cold, ms | 49.9 / 57.4 (396) | 51.8 / 52.6 (396) |
| State box, warm, ms | 21.3 / 21.6 | 21.9 / 22.1 |
| Densest box, cold, ms | 212 / 250 (1,564) | 214 / 215 (1,564) |
| Densest box, warm, ms | 89.3 / 91.0 | 92.1 / 92.3 |
| World, refused by a 30k cap, warm, ms | 99.9 / 100 | 95.7 / 97.3 |
| The cell under a point, held connection, µs | 43.1 | 98.6 |

The import's extra 1.3 s is `finish`: one scan for a cell off the grid and one for an unlisted
gang. The lookup's extra 55 µs is its read transaction, which reads the step with the cell so both
are of one import. On the MacBook Pro the import is 0.24 s, the state box 1.09 ms warm and the
lookup 4.2 µs.

## Not measured

- **The app itself.** The phones ran a bench binary from `adb`, not the app, so the binding and the
  app's scheduling are not in these figures. [The overlay on a phone](#the-overlay-on-a-phone)
  measures the app.
- **A cold read on macOS**, and peak memory there.
- **Other grids.** Every figure is for a 0.02° grid and one day's answer. The band is 1° whatever
  the step, so a much finer grid would put more cells in each band's range.
- **Page sizes and cache sizes** other than SQLite's defaults.

## The overlay on a phone

What the Map tab's WDGWars territories cost to draw in the app, on four Android devices, and the
limits set from it (#700). Measured on 2026-12-16 with the bench build (`android/README.md` § "A
bench build") and `tools/android/territory-bench.sh`.

### Method

| Device | Android | Screen, dp | Refresh |
| --- | --- | --- | --- |
| TCL Tab 8 (8189S), MediaTek MT8755, 3.7 GB | 15 | 533 × 893 | 90 Hz |
| Galaxy S20 FE (SM-G781U) | 13 | 360 × 800 | 120 Hz |
| Pixel 8 | 17 | 411 × 914 | up to 120 Hz |
| Galaxy Z Flip8 (SM-F776U1), inner screen | 17 | 360 × 840 | 120 Hz |

The tablet is the slowest and its view the widest in dp, so it holds the most cells at a zoom: it
ran the full sweep and set the limits, and the phones confirmed them.

- **The data.** The tablet fetched three windows from the site, eight requests in all: Minnesota,
  the Netherlands and the Ruhr, and the densest window in the data, in the southeastern United
  States, with its padded corners. Each phone got a copy of that `territories.db` for its sweeps,
  not requests of its own. Every figure below is over the densest window.
- **No key while measuring.** The WDGWars key was cleared for every run but the fetch timing, so a
  rest over an unstored tile asked for nothing.
- **The plain grid basemap**, which loads no tiles, so a frame's time is the overlay's and the
  grid's.
- **The camera** was placed by `adb` intent extras, and each zoom from 6 to 16 had six scripted pans
  with the overlay off and on. Then eight jumps of a view's width or more, each a rest that needed
  a read.
- **Frames** are MapLibre's own CPU time to encode and render a frame, from its rendering stats.
  `dumpsys gfxinfo` does not see MapLibre's thread.
- **The time to screen** is the `shown` line: from the camera's rest to the end of the last parse
  of the territory source's tiles, through MapLibre's tile actions, and on to the next frame. The
  first fully rendered frame after a set is no measure of it: MapLibre converts a GeoJSON source on
  its workers after the set, and a 4 MB set reported a fully rendered frame 3 ms later.

The budget, stated before measuring:

| Budget | Pass |
| --- | --- |
| Frames while panning and zooming | Overlay on: frames over the refresh period ≤ off + 1 percentage point; p90 ≤ off + 2 ms |
| Stored cells on screen | Rest to screen, p90 ≤ 100 ms over rests that need a read |
| Memory | Overlay-on PSS ≤ off + 64 MiB, no growth over 10 pans |
| A view's fetch | Rest to commit ≤ 1 s settle + 2 s, on Wi-Fi and on mobile data |

### Frames

Frames met the budget on every device at every zoom. On the tablet, at zooms 6 to 16, the worst
p99 of a pan was 8.0 ms with the overlay on and 8.0 ms with it off, against an 11.1 ms period. No
frame took more than 21 ms. On the phones the p99 was 4.0 ms or less either way.

The exception is the frame in which a large set lands. On the tablet at zooms 6 to 8 one frame took
100 to 550 ms after each set, until merging and the GeoJSON built in the core brought it under 120
ms. On the phones no frame after a set reached 16 ms.

### Where a rest's time goes

The densest window's padded read on the tablet at zoom 6, 23,000 to 40,556 cells, one polygon
each:

| Step | Kotlin's GeoJSON | The core's GeoJSON (#765) |
| --- | --- | --- |
| The core's read | 53 to 101 ms, its records' copy included | 17 to 29 ms |
| The GeoJSON text, 3.7 to 4.6 MB | 930 to 1,220 ms, in Kotlin | 7 to 17 ms, in the core |
| The text's copy across the binding | | about 55 to 60 ms, by difference |
| The grid, in Kotlin | in the build | 46 to 92 ms |
| `setGeoJson`, on the main thread | 22 to 53 ms | 26 to 50 ms |
| Rest to drawing set | 990 to 1,290 ms | 129 to 354 ms |
| MapLibre's conversion and tile parses | not measured | 0.23 to 3.4 s |

Kotlin built the text at about 30 µs a record. Once the core built it, MapLibre's own conversion of
the source was nearly all that was left, at about 40 µs a polygon on the tablet. It converts every
polygon the padded window holds, about four times the view's area, though a view draws only 2 to
6 of its tiles. #767 is the way past that: a source the map asks for tile by tile.

### Merging, and the padding

Below `MERGE_ZOOM` adjacent cells of one gang in a row are one polygon. Over the densest window
that is 2.1 times fewer polygons: 23,869 cells were 11,625 polygons at zoom 6.

| Tablet, rest to screen | Cells | Merged below 7.5 |
| --- | --- | --- |
| Zoom 6 | 0.45 to 3.7 s | 0.51 to 0.95 s |
| Zoom 7 | 1.07 to 1.69 s | 0.67 to 0.83 s |

The follower reads a window grown by half the view's span on each side (`PAD = 0.5`). At 0.25 a
rest after a long jump was 30 to 45% faster on the tablet: 0.43 to 0.57 s at zoom 6. But every one
of 24 scripted pans of a third to half a screen left the smaller window, each needing a read that
left the new edge blank for 0.4 to 0.6 s, with up to five frames over 33 ms per zoom. At 0.5 all 24
stayed inside the window, and nothing was read.

### Memory

The tablet's total PSS at zoom 6 over the densest window, through 10 scripted pans each, from
`dumpsys meminfo`:

| `PAD` | Overlay off | Overlay on | Off again | Pans that read |
| --- | --- | --- | --- | --- |
| 0.5 | 232 to 244 MiB | 328 to 354 MiB, flat | 232 to 238 MiB | 0 of 10 |
| 0.25 | 182 to 193 MiB | 284 to 387 MiB, climbing | 199 to 209 MiB | 10 of 10 |

Each row is its own install, so their baselines differ. At 0.5 the overlay costs a steady 95 MiB
or so, nearly all of it native heap: MapLibre's index of the padded window's polygons. It does not
grow across pans, and turning the overlay off frees it. That misses the budget of 64 MiB, and the
operator accepted it: the whole app stays near 340 MiB on a 3.7 GB device, and sparser views cost
less.

A smaller window does not save memory. At 0.25 it holds fewer cells, but every pan reads again,
and each read brings a new text, a new index and old tiles still to be freed, so the overlay's cost
climbed from about 100 to 200 MiB over the 10 pans. #767's source, which holds only the tiles
drawn, is what would cut it.

### Rest to screen

Merged below zoom 7.5, `PAD = 0.5`, over rests that each needed a read:

| Zoom | TCL Tab 8 | Galaxy S20 FE | Pixel 8 | Galaxy Z Flip8 |
| --- | --- | --- | --- | --- |
| 6 | 0.51 to 0.95 s | 135 to 236 ms | 344 to 579 ms | 96 to 159 ms |
| 7 | 0.67 to 0.83 s | 140 to 170 ms | 242 to 399 ms | 117 to 131 ms |
| 8 | 0.47 to 0.78 s | 108 to 156 ms | 258 to 376 ms | 95 to 118 ms |
| 9 | 0.17 to 0.36 s | 38 to 100 ms | 92 to 216 ms | 34 to 73 ms |
| 10 | 83 to 168 ms | 31 to 57 ms | 60 to 104 ms | 29 to 38 ms |
| 12 | 50 to 78 ms | | | |

The tablet's zoom 8 to 12 rows are without merging, which changes nothing from 7.5 in. The Pixel
8's view holds about 40% more polygons than the S20 FE's, and it parsed each 1.5 to 1.7 times as
slowly.

The 100 ms budget holds from zoom 9 or 10 in on every device, and not further out. The operator
scrolled each device at zooms 6 to 10, the phones with the streets basemap too, and judged it a
good experience on all four, the tablet included: the far zooms keep their slower first appearance
rather than lose the overlay.

### The grid, and taps

Screenshots of the densest window, kept out of the repository, at each zoom: at zoom 6 a cell is
about 1.8 dp and the gray grid and per-cell outlines are a stipple over the map; at 7, about 3.6 dp,
they read as lines, densely; at 8 and in they are clean.

Ten aimed taps at distinct cells, at zoom 9, where a cell is about 15 dp: 9 of 10 landed on the
tablet and 10 of 10 on the S20 FE.

### A view's fetch

Each one request to the site for the 1 to 4 tiles in a zoom-10 view, made due by setting `refresh
after` to 30 minutes:

| Device, network | Tiles | Cells | The site's wait | Import | To commit |
| --- | --- | --- | --- | --- | --- |
| S20 FE, Wi-Fi | 1 | 1,619 | 3,940 ms | 469 ms | 4,417 ms |
| S20 FE, Wi-Fi | 1 | 726 | 564 ms | 9 ms | 582 ms |
| S20 FE, Wi-Fi | 1 | 750 | 480 ms | 9 ms | 491 ms |
| Pixel 8, mobile LTE | 4 | 1,752 | 1,548 ms | 92 ms | 1,648 ms |
| Pixel 8, mobile LTE | 2 | 1,487 | 962 ms | 164 ms | 1,135 ms |
| Pixel 8, mobile LTE | 1 | 843 | 1,778 ms | 57 ms | 1,841 ms |
| Pixel 8, mobile LTE | 1 | 873 | 915 ms | 80 ms | 1,005 ms |

Six of seven met the budget. The first was the site's slow answer and the first write to a copied
file. The tablet's loading fetches of up to 36 tiles waited 381 to 962 ms on the site, imported
7,763 to 19,433 cells in 63 to 630 ms, and committed in 0.5 to 1.2 s.

### The limits

| Limit | Value | Why |
| --- | --- | --- |
| `DRAW_ZOOM` | 6 | Frames meet the budget at every zoom on every device, and the operator judged the far zooms' time to screen a good experience. |
| `MERGE_ZOOM` | 7.5 | The grid and outlines start there, where they read as lines. Below it merging halves the polygons and looks fitting for that far out. |
| `TAP_ZOOM` | 9 | Aimed taps land 9 or 10 times in 10 there. |
| `CELL_CAP` | 60,000 cells | At least 1.25 times the densest padded read at zoom 6 on the widest view, 40,556 cells. |
| `PAD` | 0.5 | At 0.25 an ordinary pan leaves the window, its edge stays blank, and memory climbs. |
| `MAX_SIDE`, `MAX_STORED_CELLS` | 8°, 160,000 | Unchanged: nothing measured here calls for a change. |

### Not measured

- **The largest fetch**, an 8° × 8° keep for offline use, and its import's frames.
- **Mobile data on more than one device**, and Wi-Fi on the Pixel 8.
- **Minnesota, and the Netherlands and the Ruhr**, beyond loading them: every sweep was over the
  densest window.
- **iOS.**

## The overlay as vector tiles

The overlay above was one GeoJSON text per padded view. #767 compared it with three ways to hand
MapLibre the cells tile by tile, and the app draws the last of them. Measured on 2026-12-23 on the
TCL Tab 8, the slowest of the four devices, over the densest window, the plain grid basemap and
MapLibre 13.8.0. [The Pixel 8](#on-the-pixel-8) then ran the app as built.

| Way | What it is |
| --- | --- |
| GeoJSON | The overlay above: a padded window's text, set again for each rest that leaves it |
| Custom, a shape per cell | MapLibre's `CustomGeometrySource`, its features built in Kotlin from packed cells |
| Custom, a shape per color | The same, with each gang's cells in a tile as one multi-polygon |
| Vector tiles | A `VectorSource` whose tiles the core encodes as Mapbox Vector Tiles, answered inside the app |

### Rest to screen, tile by tile

Medians from the camera's rest to the first frame after the last tile parsed, over 14 to 16 jumps of
a view's width or more at each zoom. One build switched between the first four, in two runs of
opposite order. The last column is the app as built, over 8 to 16 jumps.

| Zoom | GeoJSON | Custom, per cell | Custom, per color | Vector tiles | As built |
| --- | --- | --- | --- | --- | --- |
| 6 | 1,460 ms | 303 ms | 161 ms | 119 ms | 121 ms |
| 7 | 640 ms | 501 ms | 240 ms | 192 ms | 188 ms |
| 8 | 523 ms | 258 ms | 122 ms | 75 ms | 86 ms |
| 9 | 213 ms | 94 ms | 55 ms | 53 ms | 57 ms |
| 10 | 103 ms | 52 ms | 38 ms | 46 ms | 48 ms |

The bar was half of GeoJSON's time at zooms 6 to 8. A custom source with a shape per cell misses it
at zoom 7. One shape per color meets it, but MapLibre unites a feature's touching polygons, so the
lines between one gang's cells are lost. It runs that union on every source but a version 2 vector
tile, which is part of why vector tiles are the fastest.

### Memory and frames

| | GeoJSON | Custom, per cell | Custom, per color | Vector tiles | As built |
| --- | --- | --- | --- | --- | --- |
| PSS the overlay adds at zoom 6, over 10 pans | 129 MiB | 44 MiB | 24 MiB | 18 MiB | 18 MiB |
| The same at zoom 8 | 43 MiB | 5 MiB | about 0 | about 0 | |

Turning the overlay off gives the memory back. No frame of a pan at zoom 6 or 8 took 16.7 ms in any
of them. In the jumps, GeoJSON's worst frame was 202 ms, and the tiles' about 30 ms.

### With no network, and as one returns

- **MapLibre parks every HTTP request while Android reports no network**, the territories' too, so
  the app tells it the phone is online while they are on. In airplane mode every jump at zoom 8 then
  drew, in 78 to 115 ms.
- **MapLibre asks for a tile once.** Its loader drops the request with the first answer, an error
  included. Held online with no network, it failed each street tile in view and sent no request more
  in the 40 s after, 15 of them with the network back.
- **So the app has it ask again** as a network returns, by hiding the streets for a moment. They
  were asked for within 2 s of airplane mode's end, and after a return with the app in the
  background, as it was opened. In a screen recording the streets were gone for one frame, 25 ms,
  and the territories stayed. With no failed tile, a network's return asked for nothing.
- **One ask at the return is not enough.** With names not resolving for the first 11 s of the
  returned network, and with connections that hung for the first 12 s, the tiles just asked for
  failed again. The app asks again after a growing delay for a minute, and the streets then loaded
  within 1 s and 12 s of the network working. A hung request takes its 10 s to fail first.
- **A streets download slows vector tiles**, which share MapLibre's limit on requests in flight: at
  zoom 8 one run's median was 320 ms, and the slowest jump took 731 ms. A custom source's times did
  not move.

### New data in view

One refresh of a zoom 9.5 view with cells drawn, by one request for 2 stored tiles: 751 ms of the
site's wait and 26 ms of import. The new revision's four tiles were built within 80 ms of the
commit. In a screen recording of 407 frames the old cells stayed until the new ones took their place
in one frame, with no blank and no flash.

### On the Pixel 8

The app as built, on the same day, over the same window. The phone was in airplane mode, so a rest
asked the site for nothing, and over the streets basemap with few of its tiles held. The GeoJSON
column is § "Rest to screen"'s, over the plain grid.

| Zoom | GeoJSON | As built, median | As built, range |
| --- | --- | --- | --- |
| 6 | 344 to 579 ms | 97 ms | 56 to 126 ms |
| 7 | 242 to 399 ms | 127 ms | 76 to 179 ms |
| 8 | 258 to 376 ms | 90 ms | 66 to 115 ms |
| 9 | 92 to 216 ms | 67 ms | 47 to 79 ms |
| 10 | 60 to 104 ms | 57 ms | 49 to 96 ms |

Each is over 7 or 8 jumps. The overlay added 13 MiB of PSS at zoom 6 over 10 pans, and the longest
frame of a pan at zoom 6 or 8 took 6.8 ms, inside the 8.3 ms of a 120 Hz refresh.

### What it changes

- **No cell cap and no padding.** A view holds the tiles in it, each read in a median of 4 ms and
  at most 41 ms, so `CELL_CAP` and `PAD` in § "The limits" are the GeoJSON overlay's alone.
- **Zoom 7 to 7.5 draws single cells.** A tile of zoom 7 is drawn to zoom 8, so it holds what zoom 8
  needs. The outlines and the grid still start at `MERGE_ZOOM`.

### Not measured

- **The Galaxy S20 FE and Z Flip8.** Each was faster than the tablet and the Pixel 8 with GeoJSON.
- **A live fetch, and a network's return, on a phone.** Both were checked on the tablet.
- **iOS.**
