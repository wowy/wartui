//! Streets on the map: the tile decoder on synthetic tiles, the tiles a camera covers, the saved
//! tiles' cap and age, when the overlay reads and fetches, a fetch from a local listener and its
//! log line, and how a frame draws them.

use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use pagerctl::Color;
use wartui_app::settings::PagerSavedStreets;
use wartui_app::territory::FAILED_HOLD;
use wartui_pager::fonts::Fonts;
use wartui_pager::map::{
    Camera, MINOR_ZOOM, Pan, Projected, RAIL_ZOOM, REF_ZOOM, SECONDARY_ZOOM, STREET_ITEMS,
    TERTIARY_ZOOM, WIDE_MINOR_ZOOM, WIDE_ROAD_ZOOM, World, ZOOMS, fill_percent, street_zoom,
};
use wartui_pager::screen::{self, Frame, HEIGHT, Item, StreetTrim, WIDTH, palette};
use wartui_pager::streets::fetch::{Request, TILEJSON_AGE, Why, host};
use wartui_pager::streets::mvt::{self, Geom, Pb};
use wartui_pager::streets::tile::{Point, road, simplify};
use wartui_pager::streets::{
    Client, FAILED_TILES, Failure, Fetch, Kind, MEMORY_TILES, Read, Streets, TileId, cache, cover,
    decode, fetch, kept, read, save,
};
use wartui_pager::territory::Overlay;
use wartui_pager::ui::MapScreen;
use wartui_pager::wording;

use crate::common::streets::{
    Feature, Geometry, Value, commands, gzipped, layer, logged, real_tiles, serve, street_tile,
    streets_read, tile, tilejson, walk,
};
use crate::common::{
    DRIVE_END, TERRITORIES_FETCHED, overlay_read, territory_cells, write_territories,
};

/// A camera on [`DRIVE_END`] at `zoom`, following.
fn camera(zoom: u8) -> Camera {
    Camera { center: World::of(DRIVE_END), zoom, following: true }
}

/// The live map on [`DRIVE_END`] at `zoom`, panned by `pans`.
fn live(zoom: u8, pans: &[Pan]) -> MapScreen {
    let mut map = MapScreen::live(Some(World::of(DRIVE_END)));
    map.camera.zoom = zoom;
    for &pan in pans {
        map.camera.pan(pan);
    }
    map
}

fn fonts() -> Fonts {
    Fonts::load().expect("the atlas")
}

/// `(z, x, y)` of `tile`, which has no `Debug`.
const fn zxy(tile: TileId) -> (u8, u32, u32) {
    (tile.z, tile.x, tile.y)
}

/// A tile at zoom 12 near [`DRIVE_END`].
fn some_tile() -> TileId {
    cover(&camera(13))[0].tile
}

/// A tile holding one layer, `name`, of `features`.
fn one_layer(name: &str, features: &[Feature]) -> Vec<u8> {
    tile(&[layer(name, features)])
}

/// Every road class across the tile's middle, one line each.
fn every_class() -> Vec<u8> {
    let classes = ["motorway", "trunk", "primary", "secondary", "tertiary", "rail", "minor"];
    let roads: Vec<Feature> = classes
        .iter()
        .enumerate()
        .map(|(i, class)| {
            let y = 1700 + 100 * i as i32;
            Feature::road(class, vec![(0, y), (4096, y)])
        })
        .collect();
    one_layer("transportation", &roads)
}

#[test]
fn mvt_reads_varint_when_it_spans_several_bytes() {
    assert_eq!(Pb::new(&[0xAC, 0x02]).varint(), Ok(300));
    let most = [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x01];
    assert_eq!(Pb::new(&most).varint(), Ok(u64::MAX));
    assert_eq!(Pb::new(&[0x80; 11]).varint(), Err(mvt::Error::LongVarint));
    assert_eq!(Pb::new(&[0x80]).varint(), Err(mvt::Error::Truncated));
}

#[test]
fn mvt_skips_fields_when_the_map_reads_none_of_them() {
    // A fixed64, a fixed32, a varint and a string the map has no use for, then a layer.
    let mut body = vec![0x09, 1, 2, 3, 4, 5, 6, 7, 8, 0x15, 1, 2, 3, 4, 0x20, 0x96, 0x01];
    body.extend([0x2A, 2, b'h', b'i']);
    body.extend(one_layer("water", &[]));
    let layers = mvt::layers(&body).expect("a tile");
    assert_eq!(layers.len(), 1);
    assert_eq!(layers[0].name, "water");
    assert_eq!(layers[0].extent, 4096);
    // A group, which protobuf's wire has and MVT never uses, does not read.
    assert_eq!(mvt::layers(&[0x0B]).err(), Some(mvt::Error::WireType));
}

#[test]
fn mvt_decodes_parts_when_geometry_moves_lines_and_closes() {
    let lines = Geometry::Lines(vec![vec![(5, 5), (-3, 10), (20, -7)], vec![(100, 100), (90, 80)]]);
    let packed = commands(&lines);
    // MoveTo 1, then LineTo 2, zigzagged deltas.
    assert_eq!(&packed[..6], &[9, 10, 10, 18, 15, 10]);
    let mut bytes = Vec::new();
    for v in packed {
        let mut v = u64::from(v);
        while v >= 0x80 {
            bytes.push((v as u8 & 0x7F) | 0x80);
            v >>= 7;
        }
        bytes.push(v as u8);
    }
    let parts = mvt::geometry(&bytes).expect("a geometry");
    assert_eq!(parts, vec![vec![(5, 5), (-3, 10), (20, -7)], vec![(100, 100), (90, 80)]]);

    let ring = one_layer(
        "water",
        &[Feature {
            tags: Vec::new(),
            geometry: Geometry::Rings(vec![vec![(0, 0), (10, 0), (10, 10)]]),
        }],
    );
    let layers = mvt::layers(&ring).unwrap();
    let feature = layers[0].features().next().unwrap().unwrap();
    assert_eq!(feature.geom, Geom::Polygon);
    // ClosePath ends the ring on its first point.
    assert_eq!(feature.parts().unwrap(), vec![vec![(0, 0), (10, 0), (10, 10), (0, 0)]]);
}

#[test]
fn mvt_keeps_holes_when_polygon_has_several_rings() {
    let outer = vec![(0, 0), (400, 0), (400, 400), (0, 400)];
    let hole = vec![(100, 100), (100, 300), (300, 300), (300, 100)];
    let body = one_layer(
        "water",
        &[Feature { tags: Vec::new(), geometry: Geometry::Rings(vec![outer, hole]) }],
    );
    let layers = mvt::layers(&body).unwrap();
    let parts = layers[0].features().next().unwrap().unwrap().parts().unwrap();
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[1].first(), parts[1].last(), "the hole is closed");
}

#[test]
fn mvt_refuses_geometry_when_command_is_unknown_or_short() {
    // Command 3 is none of MoveTo, LineTo, ClosePath.
    assert_eq!(mvt::geometry(&[(1 << 3) | 3]), Err(mvt::Error::Geometry));
    // A MoveTo with one parameter of two.
    assert_eq!(mvt::geometry(&[9, 2]), Err(mvt::Error::Geometry));
    // A LineTo before any MoveTo.
    assert_eq!(mvt::geometry(&[10, 2, 2]), Err(mvt::Error::Geometry));
}

#[test]
fn mvt_reads_string_tags_when_values_mix_types() {
    let feature = Feature {
        tags: vec![("class", Value::Text("primary")), ("layer", Value::Int(2))],
        geometry: Geometry::Lines(vec![vec![(0, 0), (1, 1)]]),
    };
    let body = one_layer("transportation", &[feature]);
    let layers = mvt::layers(&body).unwrap();
    let feature = layers[0].features().next().unwrap().unwrap();
    assert_eq!(feature.tag("class"), Ok(Some("primary")));
    assert_eq!(feature.tag("layer"), Ok(None), "an int is no string");
    assert_eq!(feature.tag("brunnel"), Ok(None));
}

#[test]
fn mvt_check_passes_tile_when_plain_gzipped_or_empty() {
    let body = street_tile(7, true);
    assert_eq!(mvt::check(&body), Ok(()));
    assert_eq!(mvt::check(&gzipped(&body)), Ok(()));
    // A 204's empty tile, as `decode` reads it.
    assert_eq!(mvt::check(&[]), Ok(()));
    assert_eq!(mvt::check(&gzipped(&[])), Ok(()));
}

#[test]
fn mvt_check_refuses_body_when_decode_does() {
    let body = street_tile(7, false);
    let refused: [(&str, Vec<u8>); 7] = [
        ("html", b"<!DOCTYPE html><html><body>Sign in to continue</body></html>".to_vec()),
        ("text", b"Sign in to continue".to_vec()),
        ("status text", b"Service Unavailable".to_vec()),
        ("cut short", body[..body.len() / 2].to_vec()),
        ("garbage", vec![0xFF; 32]),
        ("gzipped html", gzipped(b"<html><body>Sign in</body></html>")),
        ("gzip cut short", gzipped(&body)[..100].to_vec()),
    ];
    for (what, bytes) in refused {
        assert!(decode(&bytes, some_tile()).is_err(), "{what}: decode refuses it");
        assert!(mvt::check(&bytes).is_err(), "{what}");
    }
}

#[test]
fn tile_decodes_alike_when_gzipped_or_plain() {
    let body = street_tile(7, false);
    let tile = some_tile();
    let plain = decode(&body, tile).expect("plain");
    let gz = decode(&gzipped(&body), tile).expect("gzipped");
    for kind in [Kind::Water, Kind::Waterway, Kind::Major, Kind::Motorway] {
        assert!(!plain.shapes(kind).is_empty(), "{kind:?}");
        assert_eq!(plain.shapes(kind), gz.shapes(kind), "{kind:?}");
    }
    assert!(mvt::is_gzip(&gzipped(&body)));
    assert_eq!(decode(&[0x1F, 0x8B, 0, 0], tile).err(), Some(mvt::Error::Gzip));
}

#[test]
fn tile_skips_water_when_it_is_a_tunnel() {
    let ring = || Geometry::Rings(vec![vec![(0, 0), (400, 0), (400, 400)]]);
    let body = one_layer(
        "water",
        &[
            Feature { tags: vec![("brunnel", Value::Text("tunnel"))], geometry: ring() },
            Feature { tags: vec![("brunnel", Value::Text("bridge"))], geometry: ring() },
        ],
    );
    assert_eq!(decode(&body, some_tile()).unwrap().shapes(Kind::Water).len(), 1);
}

#[test]
fn tile_keeps_road_classes_when_decoded_for_each_zoom() {
    let body = every_class();
    for zoom in ZOOMS {
        let tile = cover(&camera(zoom))[0].tile;
        let decoded = decode(&body, tile).unwrap();
        let count = |kind| decoded.shapes(kind).len();
        assert_eq!(count(Kind::Motorway), 1, "{zoom}");
        assert_eq!(count(Kind::Major), 2, "trunk and primary at {zoom}");
        let secondary = usize::from(zoom >= SECONDARY_ZOOM) + usize::from(zoom >= TERTIARY_ZOOM);
        assert_eq!(count(Kind::Secondary), secondary, "{zoom}");
        assert_eq!(count(Kind::Rail), usize::from(zoom >= RAIL_ZOOM), "{zoom}");
        assert_eq!(count(Kind::Minor), usize::from(zoom >= MINOR_ZOOM), "{zoom}");
    }
    // The phone's style, one zoom lower: rail from its 10, minor roads from its 12.
    assert_eq!(road("rail", 10), None);
    assert_eq!(road("rail", 11), Some(Kind::Rail));
    assert_eq!(road("service", 13), Some(Kind::Minor));
    assert_eq!(road("track", 12), None);
    assert_eq!(road("path", 14), None);
}

#[test]
fn tile_projects_points_exactly_when_extent_divides_side() {
    let tile = some_tile();
    let body =
        one_layer("transportation", &[Feature::road("motorway", vec![(0, 0), (4096, 2048)])]);
    let decoded = decode(&body, tile).unwrap();
    let shape = &decoded.shapes(Kind::Motorway)[0];
    let side = i32::try_from(tile.side()).unwrap();
    let last = *shape.parts[0].last().unwrap();
    assert_eq!((last.x, last.y), (side, side / 2));
    assert_eq!((shape.min.x, shape.max.y), (0, side / 2));
}

/// The distance from `p` to the segment from `a` to `b`.
fn off(p: Point, a: Point, b: Point) -> f64 {
    let (px, py, ax, ay, bx, by) = (
        f64::from(p.x),
        f64::from(p.y),
        f64::from(a.x),
        f64::from(a.y),
        f64::from(b.x),
        f64::from(b.y),
    );
    let (dx, dy) = (bx - ax, by - ay);
    let length = dx * dx + dy * dy;
    let t = if length == 0.0 { 0.0 } else { ((px - ax) * dx + (py - ay) * dy) / length };
    let t = t.clamp(0.0, 1.0);
    (px - ax - t * dx).hypot(py - ay - t * dy)
}

#[test]
fn tile_simplify_keeps_ends_and_stays_within_a_pixel_when_line_wiggles() {
    // One screen pixel at zoom 13, in World pixels.
    let pixel = 1i64 << (REF_ZOOM - 13);
    // A line that wiggles under half a pixel, with a bump of five pixels, and one that turns
    // back on itself.
    let wiggle: Vec<Point> = (0..200)
        .map(|i| {
            let bump = (20 - (i - 100i32).abs()).max(0) * 64;
            Point { x: i * 64, y: if i % 2 == 0 { 100 } else { -100 } + bump }
        })
        .collect();
    let back = vec![Point { x: 0, y: 0 }, Point { x: 5_000, y: 0 }, Point { x: 0, y: 10 }];
    for points in [&wiggle, &back] {
        let kept = simplify(points, pixel);
        assert_eq!(kept.first(), points.first());
        assert_eq!(kept.last(), points.last());
        // Every point lies within a pixel of the line kept, a unit of rounding aside.
        for &p in points {
            let near = kept.windows(2).map(|w| off(p, w[0], w[1])).fold(f64::MAX, f64::min);
            assert!(near <= pixel as f64 + 1.0, "{p:?}: {near}");
        }
    }
    assert!(simplify(&wiggle, pixel).len() <= 6, "{}", simplify(&wiggle, pixel).len());
    assert_eq!(simplify(&back, pixel).len(), 3, "the turn back is kept");
    assert_eq!(simplify(&wiggle[..2], pixel), wiggle[..2]);
}

#[test]
fn tile_simplifies_road_when_its_points_lie_within_a_pixel() {
    let points: Vec<(i32, i32)> = (0..=64).map(|i| (i * 64, 2048 + (i % 2))).collect();
    let body = one_layer("transportation", &[Feature::road("motorway", points)]);
    let decoded = decode(&body, some_tile()).unwrap();
    let shape = &decoded.shapes(Kind::Motorway)[0];
    assert_eq!(shape.parts[0].len(), 2, "its ends alone");
}

/// The steps of `points` a frame draws a line for, at a screen pixel of `pixel`: those that move
/// a pixel or more from where the last drawn ended.
fn drawn_steps(points: &[Point], pixel: i64) -> usize {
    let mut steps = 0;
    let mut from = points[0];
    for &p in &points[1..] {
        if (i64::from(p.x - from.x)).abs() >= pixel || (i64::from(p.y - from.y)).abs() >= pixel {
            steps += 1;
            from = p;
        }
    }
    steps
}

#[test]
#[ignore = "reads real tiles a bench saved, which stay outside the repository: \
    set WARTUI_REAL_TILES or WARTUI_CITY_TILES to their directory"]
fn tile_drops_items_when_real_tiles_are_simplified() {
    let sets: Vec<_> = ["WARTUI_REAL_TILES", "WARTUI_CITY_TILES"]
        .into_iter()
        .filter_map(|var| Some((var, real_tiles(var)?)))
        .collect();
    assert!(!sets.is_empty(), "no tiles named");
    for (var, (dir, tiles)) in sets {
        for zoom in [12, 13] {
            let (mut raw, mut kept) = (0, 0);
            let pixel = 1i64 << (REF_ZOOM - zoom);
            for &tile in tiles.iter().filter(|tile| tile.view_zoom() == zoom) {
                let bytes = std::fs::read(cache::path(&dir, tile)).unwrap();
                let body = mvt::inflate(&bytes).unwrap();
                let side = tile.side();
                // The lines the map keeps, as the tile holds them and as decoded.
                for layer in mvt::layers(&body).unwrap() {
                    if !matches!(layer.name, "transportation" | "waterway") {
                        continue;
                    }
                    let extent = i64::from(layer.extent);
                    for feature in layer.features() {
                        let feature = feature.unwrap();
                        let kept_class = layer.name == "waterway"
                            || feature.tag("class").unwrap().and_then(|c| road(c, zoom)).is_some();
                        if feature.geom != Geom::Line || !kept_class {
                            continue;
                        }
                        for part in feature.parts().unwrap() {
                            let at = |v: i32| (i64::from(v) * side / extent) as i32;
                            let points: Vec<Point> =
                                part.iter().map(|&(x, y)| Point { x: at(x), y: at(y) }).collect();
                            raw += drawn_steps(&points, pixel);
                        }
                    }
                }
                let decoded = decode(&bytes, tile).unwrap();
                for kind in Kind::LINES {
                    for shape in decoded.shapes(kind) {
                        kept +=
                            shape.parts.iter().map(|part| drawn_steps(part, pixel)).sum::<usize>();
                    }
                }
            }
            if raw == 0 {
                continue;
            }
            let dropped = 100 - kept * 100 / raw;
            println!(
                "{var} at zoom {zoom}: {raw} steps drawn before, {kept} after, {dropped}% fewer"
            );
            // Measured: 51 to 54% at zoom 12 and 42% at zoom 13 on both sets.
            let least = if zoom == 12 { 50 } else { 40 };
            assert!(dropped >= least, "{var} at zoom {zoom}: {dropped}%");
        }
    }
}

#[test]
fn cover_holds_screen_tiles_one_zoom_below_when_camera_is_at_each_zoom() {
    for zoom in ZOOMS {
        for pans in [&[][..], &[Pan::Left], &[Pan::Up, Pan::Right]] {
            let map = live(zoom, pans);
            let camera = map.camera;
            let placed = cover(&camera);
            assert!((1..=4).contains(&placed.len()), "{zoom}: {}", placed.len());
            // Memory holds four screens' tiles at the widest, so a pan back never reads again.
            assert!(MEMORY_TILES >= 4 * placed.len());
            for p in &placed {
                assert_eq!(p.tile.z, street_zoom(zoom), "{zoom}");
                assert_eq!(p.tile.z + 1, zoom);
            }
            // Every screen corner lies in a tile of the cover.
            let span = camera.span(0);
            let side = placed[0].tile.side();
            for (x, y) in [
                (span.min.x, span.min.y),
                (span.max.x - 1, span.min.y),
                (span.min.x, span.max.y - 1),
                (span.max.x - 1, span.max.y - 1),
            ] {
                let held = placed.iter().any(|p| {
                    (p.origin.x..p.origin.x + side).contains(&x)
                        && (p.origin.y..p.origin.y + side).contains(&y)
                });
                assert!(held, "{zoom} {pans:?}");
            }
            // The first holds the screen's center.
            let first = placed[0].origin;
            assert!((first.x..first.x + side).contains(&camera.center.x), "{zoom} {pans:?}");
            assert!((first.y..first.y + side).contains(&camera.center.y), "{zoom} {pans:?}");
        }
    }
}

#[test]
fn cover_wraps_column_when_screen_crosses_antimeridian() {
    let camera = Camera { center: World { x: 0, y: 1 << 31 }, zoom: 12, following: true };
    let placed = cover(&camera);
    let columns: Vec<u32> = placed.iter().map(|p| p.tile.x).collect();
    let last = (1 << 11) - 1;
    assert!(columns.contains(&0) && columns.contains(&last), "{columns:?}");
    let west = placed.iter().find(|p| p.tile.x == last).unwrap();
    assert!(west.origin.x < 0, "drawn west of the camera, not a world away");
}

#[test]
fn cache_reads_empty_file_as_missing_when_a_save_was_cut() {
    // A power cut can leave the rename on disk and not the data.
    let dir = tempfile::tempdir().unwrap();
    let tile = some_tile();
    let path = cache::path(dir.path(), tile);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"").unwrap();
    assert!(matches!(cache::load(dir.path(), tile, SystemTime::now()), Ok(cache::Cached::Missing)));
    assert!(matches!(read(dir.path(), tile, SystemTime::now()), Read::Missing(_)));
    // A gzip stream cut short does not inflate: missing too.
    let whole = gzipped(&street_tile(1, false));
    std::fs::write(&path, &whole[..whole.len() / 2]).unwrap();
    assert!(matches!(read(dir.path(), tile, SystemTime::now()), Read::Missing(_)));
}

#[test]
fn cache_trims_least_recently_used_when_past_cap() {
    let dir = tempfile::tempdir().unwrap();
    let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    let tiles: Vec<TileId> = (0..5).map(|x| TileId { z: 12, x, y: 7 }).collect();
    for (i, &tile) in tiles.iter().enumerate() {
        cache::save(dir.path(), tile, &[0u8; 1000], base + Duration::from_secs(i as u64)).unwrap();
    }
    // The oldest saved is used last, so it stays.
    let later = base + Duration::from_secs(100);
    assert!(matches!(
        cache::load(dir.path(), tiles[0], later).unwrap(),
        cache::Cached::Found { .. }
    ));
    let trimmed = cache::trim(dir.path(), 3_000).unwrap();
    assert_eq!(trimmed, cache::Trimmed { removed: 2, kept: 3_000 });
    let kept: Vec<bool> =
        tiles.iter().map(|&tile| cache::path(dir.path(), tile).exists()).collect();
    assert_eq!(kept, [true, false, false, true, true]);
    // Under the cap, nothing goes.
    assert_eq!(cache::trim(dir.path(), 3_000).unwrap().removed, 0);
}

#[test]
fn cache_removes_partial_file_when_trimmed() {
    let dir = tempfile::tempdir().unwrap();
    let tile = some_tile();
    cache::save(dir.path(), tile, b"tile", SystemTime::now()).unwrap();
    let partial = cache::path(dir.path(), tile).with_extension("pbf.tmp");
    assert!(!partial.exists(), "a save leaves no partial file");
    std::fs::write(&partial, b"half").unwrap();
    cache::trim(dir.path(), PagerSavedStreets::default().bytes()).unwrap();
    assert!(!partial.exists());
    assert!(cache::path(dir.path(), tile).exists());
}

#[test]
fn cache_marks_tile_stale_when_older_than_refresh_age() {
    let dir = tempfile::tempdir().unwrap();
    let tile = some_tile();
    let fetched = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    cache::save(dir.path(), tile, &gzipped(&street_tile(1, false)), fetched).unwrap();
    let day = Duration::from_secs(24 * 60 * 60);
    for (age, stale) in [(29 * day, false), (31 * day, true)] {
        match read(dir.path(), tile, fetched + age) {
            Read::Loaded { stale: seen, decoded, .. } => {
                assert_eq!(seen, stale, "{age:?}");
                assert!(!decoded.is_empty());
            }
            Read::Missing(_) => panic!("saved"),
        }
    }
    assert!(matches!(read(dir.path(), TileId { x: 0, ..tile }, fetched), Read::Missing(_)));
    // A copy that does not decode counts as missing, so a fetch replaces it.
    cache::save(dir.path(), tile, &[0x1F, 0x8B, 9], fetched).unwrap();
    assert!(matches!(read(dir.path(), tile, fetched), Read::Missing(_)));
}

#[test]
fn streets_deletes_saved_tiles_when_turned_off() {
    let dir = tempfile::tempdir().unwrap();
    let saved = dir.path().join("streets");
    let camera = camera(12);
    let mut streets = streets_read(&saved, &camera, false);
    assert!(!streets.shown(&camera).is_empty());
    assert!(streets.turn(true).is_none(), "still on");
    let clear = streets.turn(false).expect("turned off: the saved tiles go");
    assert!(streets.shown(&camera).is_empty(), "and what is in memory");
    assert!(streets.camera(&camera).is_none());
    assert!(streets.due(Instant::now()).is_none());
    assert!(streets.turn(false).is_none(), "already off");
    wartui_pager::streets::clear(&saved, &clear);
    assert!(!saved.exists());
    // Nothing to delete is no failure.
    assert!(cache::clear(&saved).is_ok());
}

#[test]
fn streets_reads_nearest_tile_first_when_map_opens() {
    let camera = camera(12);
    let mut streets = Streets::new(true);
    assert!(streets.camera(&camera).is_none(), "no Map is up");
    streets.open();
    let first = streets.camera(&camera).expect("a read");
    assert_eq!(zxy(first), zxy(cover(&camera)[0].tile));
    assert!(streets.camera(&camera).is_none(), "one read at a time");
    streets.read(Read::Missing(first));
    let second = streets.camera(&camera).expect("the next");
    assert_eq!(zxy(second), zxy(cover(&camera)[1].tile));
}

#[test]
fn streets_asks_nothing_when_off_or_at_the_world_corner() {
    let mut off = Streets::new(false);
    off.open();
    assert!(off.camera(&camera(12)).is_none());
    // A Map waiting for its first position looks at the world's corner.
    let mut waiting = Streets::new(true);
    waiting.open();
    let corner = Camera { center: World::default(), zoom: 12, following: true };
    assert!(waiting.camera(&corner).is_none());
    assert!(waiting.due(Instant::now()).is_none());
}

#[test]
fn streets_fetches_missing_then_stale_tiles_one_at_a_time() {
    let camera = camera(12);
    let placed = cover(&camera);
    let mut streets = Streets::new(true);
    streets.open();
    let now = Instant::now();
    assert!(streets.due(now).is_none(), "nothing known missing yet");
    // The nearest is saved and stale, the next missing.
    let first = streets.camera(&camera).unwrap();
    let decoded = decode(&street_tile(1, false), first).unwrap();
    streets.read(Read::Loaded { tile: first, decoded, stale: true });
    let second = streets.camera(&camera).unwrap();
    streets.read(Read::Missing(second));
    let ask = streets.due(now).expect("a fetch");
    assert_eq!(zxy(ask.tile), zxy(placed[0].tile), "nearest the center first");
    assert!(streets.due(now).is_none(), "one fetch at a time");
    let decoded = decode(&street_tile(1, false), ask.tile).unwrap();
    assert!(streets.fetched(Fetch::Fetched(ask.tile, decoded), now).is_none());
    let ask = streets.due(now).expect("the missing one");
    assert_eq!(zxy(ask.tile), zxy(second));
    let decoded = decode(&street_tile(2, false), ask.tile).unwrap();
    streets.fetched(Fetch::Fetched(ask.tile, decoded), now);
    assert!(streets.due(now).is_none(), "nothing else is due");
    assert_eq!(streets.wake_at(), None);
}

/// A failure of a tile request to the local host.
fn failure(why: Why) -> Failure {
    Failure { request: Request::Tile, host: "127.0.0.1".to_owned(), why }
}

/// An overlay with the nearest tile known missing, on `camera`.
fn missing_one(camera: &Camera) -> Streets {
    let mut streets = Streets::new(true);
    streets.open();
    let tile = streets.camera(camera).unwrap();
    streets.read(Read::Missing(tile));
    streets
}

#[test]
fn streets_holds_fetches_for_a_minute_when_one_fails() {
    let camera = camera(12);
    let mut streets = missing_one(&camera);
    let now = Instant::now();
    streets.due(now).expect("a fetch");
    assert_eq!(streets.wake_at(), None, "none while one runs");
    let logged = streets.fetched(Fetch::Failed(failure(Why::Unreached)), now);
    assert_eq!(logged, Some(failure(Why::Unreached)));
    assert!(streets.due(now + FAILED_HOLD - Duration::from_secs(1)).is_none());
    assert_eq!(streets.wake_at(), Some(now + FAILED_HOLD));
    // Panning meanwhile asks nothing either.
    let mut panned = camera;
    panned.pan(Pan::Right);
    while let Some(tile) = streets.camera(&panned) {
        streets.read(Read::Missing(tile));
    }
    assert!(streets.due(now + Duration::from_secs(30)).is_none());
    assert!(streets.due(now + FAILED_HOLD).is_some());
}

#[test]
fn streets_fetches_other_tiles_when_one_tile_fails() {
    let camera = camera(12);
    let mut streets = Streets::new(true);
    streets.open();
    while let Some(tile) = streets.camera(&camera) {
        streets.read(Read::Missing(tile));
    }
    let now = Instant::now();
    let first = streets.due(now).expect("a fetch");
    // The host answers, but not this tile: it alone waits.
    streets.fetched(Fetch::Failed(failure(Why::Status(404))), now);
    let next = streets.due(now).expect("the next tile still comes");
    assert_ne!(zxy(next.tile), zxy(first.tile));
    streets.fetched(Fetch::Failed(failure(Why::NotATile)), now);
    let third = streets.due(now).expect("and the next");
    assert_ne!(zxy(third.tile), zxy(first.tile));
    assert_ne!(zxy(third.tile), zxy(next.tile));
    let decoded = decode(&street_tile(1, false), third.tile).unwrap();
    streets.fetched(Fetch::Fetched(third.tile, decoded), now);
    // Every other tile failed alike: the first comes back once its minute is up.
    while let Some(ask) = streets.due(now) {
        streets.fetched(Fetch::Failed(failure(Why::Status(503))), now);
        assert_ne!(zxy(ask.tile), zxy(first.tile));
    }
    assert_eq!(streets.wake_at(), Some(now + FAILED_HOLD));
    let again = streets.due(now + FAILED_HOLD).expect("held a minute only");
    assert_eq!(zxy(again.tile), zxy(first.tile));
}

#[test]
fn streets_forgets_oldest_tile_failures_when_too_many_are_held() {
    let mut streets = Streets::new(true);
    streets.open();
    let now = Instant::now();
    let mut camera = camera(14);
    let mut first = None;
    // More tiles fail, each alone, than the overlay remembers.
    for _ in 0..(FAILED_TILES + 8) {
        while let Some(tile) = streets.camera(&camera) {
            streets.read(Read::Missing(tile));
        }
        while let Some(ask) = streets.due(now) {
            first.get_or_insert(ask.tile);
            streets.fetched(Fetch::Failed(failure(Why::Status(500))), now);
        }
        camera.pan(Pan::Right);
        camera.pan(Pan::Right);
        camera.pan(Pan::Right);
    }
    // The first to fail is forgotten, so it is asked for again at once.
    let first = first.expect("a failure");
    let mut back = self::camera(14);
    back.center = World {
        x: i64::from(first.x) * first.side() + 1,
        y: i64::from(first.y) * first.side() + 1,
    };
    while let Some(tile) = streets.camera(&back) {
        streets.read(Read::Missing(tile));
    }
    let asked: Vec<_> = std::iter::from_fn(|| {
        let ask = streets.due(now)?;
        let tile = ask.tile;
        streets.fetched(Fetch::Failed(failure(Why::Status(500))), now);
        Some(zxy(tile))
    })
    .collect();
    assert!(asked.contains(&zxy(first)), "{}", asked.len());
}

#[test]
fn streets_logs_failure_once_when_it_repeats() {
    let camera = camera(12);
    let mut streets = missing_one(&camera);
    let mut now = Instant::now();
    let mut logged = Vec::new();
    for why in [Why::Unreached, Why::Unreached, Why::Status(503), Why::Status(503)] {
        streets.due(now).expect("a fetch");
        logged.push(streets.fetched(Fetch::Failed(failure(why)), now).map(|f| f.why));
        now += FAILED_HOLD;
    }
    assert_eq!(logged, [Some(Why::Unreached), None, Some(Why::Status(503)), None]);
    // A success ends the run: the next failure is logged again.
    let ask = streets.due(now).expect("a fetch");
    let decoded = decode(&street_tile(1, false), ask.tile).unwrap();
    streets.fetched(Fetch::Fetched(ask.tile, decoded), now);
    let mut panned = camera;
    panned.pan(Pan::Down);
    panned.pan(Pan::Down);
    while let Some(tile) = streets.camera(&panned) {
        streets.read(Read::Missing(tile));
    }
    streets.due(now).expect("a fetch");
    let again = streets.fetched(Fetch::Failed(failure(Why::Status(503))), now);
    assert_eq!(again.map(|f| f.why), Some(Why::Status(503)));
}

#[test]
fn streets_ignores_failure_when_map_closed_during_fetch() {
    let camera = camera(12);
    let mut streets = missing_one(&camera);
    let now = Instant::now();
    let ask = streets.due(now).unwrap();
    streets.close();
    assert!(ask.canceled());
    assert!(streets.fetched(Fetch::Failed(failure(Why::Unreached)), now).is_none());
    streets.open();
    let tile = streets.camera(&camera).unwrap();
    streets.read(Read::Missing(tile));
    assert!(streets.due(now).is_some(), "no hold from a canceled fetch");
}

#[test]
fn streets_keeps_last_sixteen_tiles_when_more_are_read() {
    let mut streets = Streets::new(true);
    streets.open();
    let mut camera = camera(14);
    let mut seen = 0;
    let mut last = camera;
    for _ in 0..20 {
        while let Some(tile) = streets.camera(&camera) {
            let decoded = decode(&street_tile(1, false), tile).unwrap();
            streets.read(Read::Loaded { tile, decoded, stale: false });
            seen += 1;
        }
        last = camera;
        for _ in 0..3 {
            camera.pan(Pan::Right);
        }
    }
    assert!(seen > MEMORY_TILES, "{seen}");
    assert!(streets.camera(&last).is_none(), "the last screen's tiles are held");
    assert!(streets.camera(&self::camera(14)).is_some(), "the first screen's went");
}

/// The fetch `streets` starts for the nearest tile of `camera`, known missing.
fn asked(camera: &Camera) -> (Streets, wartui_pager::streets::FetchAsk) {
    let mut streets = missing_one(camera);
    let ask = streets.due(Instant::now()).expect("a fetch");
    (streets, ask)
}

/// `tile`'s path, as a request names it.
fn tile_path(tile: TileId) -> String {
    format!("/{}/{}/{}.pbf", tile.z, tile.x, tile.y)
}

#[test]
fn logged_drops_timestamp_when_line_starts_with_one() {
    let log = logged(|| tracing::info!("two lines\n10.0 20.0 is a place"));

    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 2, "{log}");
    assert!(lines[0].trim_start().starts_with("INFO"), "{log}");
    assert!(lines[0].ends_with("two lines"), "{log}");
    // A line with no timestamp stays whole, so a test still catches a place that starts one.
    assert_eq!(lines[1], "10.0 20.0 is a place", "{log}");
}

#[test]
fn fetch_saves_tile_gzipped_and_logs_kind_and_host_when_host_answers() {
    let camera = camera(13);
    let body = street_tile(3, false);
    let sent = body.clone();
    let (base, server) = serve(move |base| {
        vec![
            ("200 OK", "Content-Type: application/json\r\n".to_owned(), tilejson(base)),
            ("200 OK", "Content-Type: application/x-protobuf\r\n".to_owned(), sent),
        ]
    });
    let dir = tempfile::tempdir().unwrap();
    let client = Client::new(&base);
    let (mut streets, ask) = asked(&camera);
    let tile = ask.tile;
    let mut outcome = None;
    let log = logged(|| outcome = Some(fetch(dir.path(), &client, &ask, SystemTime::now())));
    let requests = server.join().unwrap();

    assert!(requests[0].starts_with("GET /planet HTTP/1.1"), "{}", requests[0]);
    let path = format!("/planet/20261201_001001_pt{}", tile_path(tile));
    assert!(requests[1].starts_with(&format!("GET {path} HTTP/1.1")), "{}", requests[1]);
    for request in &requests {
        let lower = request.to_ascii_lowercase();
        assert!(lower.contains("user-agent: wartui/"), "{request}");
        assert!(lower.contains("accept-encoding: gzip"), "{request}");
    }
    // One line per request, its kind and host, and nothing that says where.
    let lines: Vec<&str> = log.lines().filter(|line| line.contains("map request:")).collect();
    assert_eq!(lines.len(), 2, "{log}");
    assert!(lines[0].ends_with("map request: metadata from 127.0.0.1"), "{log}");
    assert!(lines[1].ends_with("map request: tile from 127.0.0.1"), "{log}");
    assert!(!log.contains(&tile_path(tile)), "{log}");
    assert!(!log.contains(&format!("{}/{}", tile.x, tile.y)), "{log}");
    assert!(!log.contains("20261201"), "{log}");
    // ureq was heard, through the bridge, and its lines that carry a path were not.
    assert!(log.contains("ureq_proto"), "{log}");

    let Some(Fetch::Fetched(fetched, decoded)) = outcome else { panic!("fetched") };
    assert_eq!(zxy(fetched), zxy(tile));
    assert!(!decoded.is_empty());
    let saved = std::fs::read(cache::path(dir.path(), tile)).expect("saved");
    assert!(mvt::is_gzip(&saved), "kept gzipped");
    assert!(decode(&saved, tile).is_ok());
    assert!(streets.fetched(Fetch::Fetched(fetched, decoded), Instant::now()).is_none());
    assert!(!streets.shown(&camera).is_empty());
}

#[test]
fn fetch_decodes_tile_when_sent_with_content_encoding_gzip() {
    let camera = camera(13);
    let gz = gzipped(&street_tile(4, false));
    let kept = gz.clone();
    let (base, server) = serve(move |base| {
        vec![
            ("200 OK", String::new(), tilejson(base)),
            ("200 OK", "Content-Encoding: gzip\r\n".to_owned(), gz),
        ]
    });
    let dir = tempfile::tempdir().unwrap();
    let (_, ask) = asked(&camera);
    let outcome = fetch(dir.path(), &Client::new(&base), &ask, SystemTime::now());
    server.join().unwrap();
    assert!(matches!(outcome, Fetch::Fetched(..)));
    let saved = std::fs::read(cache::path(dir.path(), ask.tile)).unwrap();
    assert!(mvt::is_gzip(&saved));
    let plain = mvt::inflate(&saved).unwrap().into_owned();
    assert_eq!(plain, mvt::inflate(&kept).unwrap().into_owned());
}

#[test]
fn fetch_asks_metadata_once_when_template_is_under_a_day_old() {
    let camera = camera(13);
    let (base, server) = serve(move |base| {
        let tile = || ("200 OK", String::new(), street_tile(5, false));
        vec![("200 OK", String::new(), tilejson(base)), tile(), tile()]
    });
    let dir = tempfile::tempdir().unwrap();
    let client = Client::new(&base);
    let (mut streets, ask) = asked(&camera);
    let Fetch::Fetched(tile, decoded) = fetch(dir.path(), &client, &ask, SystemTime::now()) else {
        panic!("fetched")
    };
    streets.fetched(Fetch::Fetched(tile, decoded), Instant::now());
    let next = streets.camera(&camera).unwrap();
    streets.read(Read::Missing(next));
    let ask = streets.due(Instant::now()).unwrap();
    assert!(matches!(fetch(dir.path(), &client, &ask, SystemTime::now()), Fetch::Fetched(..)));
    let requests = server.join().unwrap();
    assert_eq!(requests.iter().filter(|r| r.starts_with("GET /planet HTTP")).count(), 1);
}

#[test]
fn fetch_holds_tilejson_a_minute_when_its_refresh_fails() {
    let tile = some_tile();
    let (base, server) = serve(move |base| {
        let tile = || ("200 OK", String::new(), street_tile(5, false));
        vec![
            ("200 OK", String::new(), tilejson(base)),
            tile(),
            // A day on, the TileJSON fails: the old template names the tile.
            ("503 Service Unavailable", String::new(), Vec::new()),
            tile(),
            // Within the minute, tiles alone.
            tile(),
            // Past it, the TileJSON is asked for again.
            ("200 OK", String::new(), tilejson(base)),
            tile(),
        ]
    });
    let client = Client::new(&base);
    let start = Instant::now();
    let day = start + TILEJSON_AGE + Duration::from_secs(1);
    for now in [start, day, day + Duration::from_secs(30), day + FAILED_HOLD] {
        assert!(client.tile_at(tile, now).is_ok());
    }
    let requests = server.join().unwrap();
    let planet: Vec<bool> = requests.iter().map(|r| r.starts_with("GET /planet HTTP")).collect();
    assert_eq!(planet, [true, false, true, false, false, true, false]);
}

#[test]
fn fetch_saves_empty_tile_as_gzip_of_nothing_when_host_answers_204() {
    let camera = camera(13);
    let (base, server) = serve(move |base| {
        vec![("200 OK", String::new(), tilejson(base)), ("204 No Content", String::new(), vec![])]
    });
    let dir = tempfile::tempdir().unwrap();
    let (_, ask) = asked(&camera);
    let outcome = fetch(dir.path(), &Client::new(&base), &ask, SystemTime::now());
    server.join().unwrap();
    let Fetch::Fetched(_, decoded) = outcome else { panic!("fetched") };
    assert!(decoded.is_empty());
    let saved = std::fs::read(cache::path(dir.path(), ask.tile)).unwrap();
    assert!(!saved.is_empty() && mvt::is_gzip(&saved), "never an empty file");
    assert!(matches!(read(dir.path(), ask.tile, SystemTime::now()), Read::Loaded { .. }));
}

#[test]
fn fetch_drops_tile_when_streets_turn_off_mid_flight() {
    // A fetch past its cancel check reaches its save after the streets turned off and the saved
    // tiles were cleared: the save drops its tile.
    let camera = camera(13);
    let dir = tempfile::tempdir().unwrap();
    let saved = dir.path().join("streets");
    let (mut streets, ask) = asked(&camera);
    cache::save(&saved, ask.tile, &gzipped(&street_tile(1, false)), SystemTime::now()).unwrap();
    let clear = streets.turn(false).expect("turned off");
    wartui_pager::streets::clear(&saved, &clear);
    assert!(!save(&saved, &ask, &street_tile(2, false), SystemTime::now()));
    assert!(!saved.exists(), "nothing written after the clear");
}

/// Save a tile of `bytes` as `tile` under `dir`, last used at `used`. Sparse, so a test fills a
/// cap of tens of MB in no time.
fn sized(dir: &Path, tile: TileId, bytes: u64, used: SystemTime) {
    cache::save(dir, tile, b"tile", used).unwrap();
    let file = std::fs::OpenOptions::new().write(true).open(cache::path(dir, tile)).unwrap();
    file.set_len(bytes).unwrap();
    file.set_times(std::fs::FileTimes::new().set_accessed(used)).unwrap();
}

#[test]
fn streets_trims_saved_tiles_least_recently_used_when_saved_streets_shrinks() {
    const TILE: u64 = 20 * 1000 * 1000;
    let camera = camera(13);
    let dir = tempfile::tempdir().unwrap();
    let saved = dir.path().join("streets");
    let (mut streets, ask) = asked(&camera);
    let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    let at = |secs: u64| base + Duration::from_secs(secs);
    // Five saved tiles, 100 MB, the first used last, and the kept streets as large beside them.
    let tiles: Vec<TileId> = (0..6).map(|x| TileId { z: 12, x, y: 7 }).collect();
    for (i, &tile) in tiles[..5].iter().enumerate() {
        sized(&saved, tile, TILE, at(if i == 0 { 100 } else { i as u64 }));
        sized(&kept::dir(&saved), tile, TILE, base);
    }
    let on_disk = |tiles: &[TileId]| -> Vec<bool> {
        tiles.iter().map(|&tile| cache::path(&saved, tile).exists()).collect()
    };
    assert!(streets.size(PagerSavedStreets::Mb100).is_none(), "unchanged");
    assert!(streets.size(PagerSavedStreets::Mb200).is_none(), "a larger size only raises it");

    let trim = streets.size(PagerSavedStreets::Mb50).expect("a smaller size trims at once");
    wartui_pager::streets::trim(&saved, &trim);
    assert_eq!(on_disk(&tiles[..5]), [true, false, false, false, true], "40 MB, the last used");
    assert_eq!(walk(&kept::dir(&saved)), 5, "the kept streets are outside the cap");

    // A later save trims to the smaller size too.
    sized(&saved, tiles[5], TILE, at(200));
    assert!(save(&saved, &ask, &street_tile(2, false), at(300)));
    assert_eq!(on_disk(&tiles), [true, false, false, false, false, true]);
    assert!(cache::path(&saved, ask.tile).exists(), "the tile saved stays");
    assert_eq!(walk(&kept::dir(&saved)), 5);
}

#[test]
fn fetch_keeps_tile_when_streets_turn_off_and_on_before_clear_runs() {
    let camera = camera(13);
    let dir = tempfile::tempdir().unwrap();
    let saved = dir.path().join("streets");
    let (mut streets, before) = asked(&camera);
    cache::save(&saved, before.tile, &gzipped(&street_tile(1, false)), SystemTime::now()).unwrap();
    // Off, then on again, while the clear has not run yet.
    let clear = streets.turn(false).expect("turned off");
    assert!(streets.turn(true).is_none());
    // The fetch asked for before the switch drops its tile, and reports back.
    assert!(!save(&saved, &before, &street_tile(3, false), SystemTime::now()));
    streets.fetched(Fetch::Stopped, Instant::now());
    let tile = streets.camera(&camera).unwrap();
    streets.read(Read::Missing(tile));
    let after = streets.due(Instant::now()).expect("a fetch");
    // The new fetch saves before the clear runs: the clear owed runs first, and its tile stays.
    assert!(save(&saved, &after, &street_tile(2, false), SystemTime::now()));
    wartui_pager::streets::clear(&saved, &clear);
    assert!(cache::path(&saved, after.tile).exists(), "kept after the late clear");
    assert_eq!(walk(&saved), 1, "the new tile alone");
}

#[test]
fn fetch_fails_by_kind_and_host_when_host_refuses() {
    let camera = camera(13);
    let (base, server) = serve(move |base| {
        vec![
            ("200 OK", String::new(), tilejson(base)),
            ("503 Service Unavailable", String::new(), b"down for maintenance".to_vec()),
        ]
    });
    let dir = tempfile::tempdir().unwrap();
    let (mut streets, ask) = asked(&camera);
    let tile = ask.tile;
    let outcome = fetch(dir.path(), &Client::new(&base), &ask, SystemTime::now());
    server.join().unwrap();
    let Fetch::Failed(failure) = outcome else { panic!("failed") };
    assert_eq!(failure.why, Why::Status(503));
    let said = streets.fetched(Fetch::Failed(failure), Instant::now()).expect("logged");
    // The line the loop logs: kind, host and why, never the tile.
    assert_eq!(said.to_string(), "tile from 127.0.0.1: status 503");
    assert!(!said.to_string().contains(&tile.x.to_string()));
    assert!(!cache::path(dir.path(), tile).exists(), "nothing saved");
}

#[test]
fn fetch_fails_by_kind_when_answer_is_no_tilejson_or_no_tile() {
    let camera = camera(13);
    let (base, server) =
        serve(|_| vec![("200 OK", String::new(), br#"{"tiles":["ftp://x/{z}"]}"#.to_vec())]);
    let dir = tempfile::tempdir().unwrap();
    let (_, ask) = asked(&camera);
    let Fetch::Failed(failure) = fetch(dir.path(), &Client::new(&base), &ask, SystemTime::now())
    else {
        panic!("failed")
    };
    server.join().unwrap();
    assert_eq!((failure.request, failure.why), (Request::Metadata, Why::NotTileJson));

    let (base, server) = serve(|base| {
        vec![("200 OK", String::new(), tilejson(base)), ("200 OK", String::new(), vec![0x0B, 0x0B])]
    });
    let (_, ask) = asked(&camera);
    let Fetch::Failed(failure) = fetch(dir.path(), &Client::new(&base), &ask, SystemTime::now())
    else {
        panic!("failed")
    };
    server.join().unwrap();
    assert_eq!((failure.request, failure.why), (Request::Tile, Why::NotATile));
    assert!(
        !cache::path(dir.path(), ask.tile).exists(),
        "a tile that does not decode is not saved"
    );
}

#[test]
fn fetch_fails_unreached_when_nothing_listens() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let dir = tempfile::tempdir().unwrap();
    let (_, ask) = asked(&camera(13));
    let Fetch::Failed(failure) = fetch(dir.path(), &Client::new(&base), &ask, SystemTime::now())
    else {
        panic!("failed")
    };
    assert_eq!(
        failure,
        Failure { request: Request::Metadata, host: "127.0.0.1".to_owned(), why: Why::Unreached }
    );
}

#[test]
fn fetch_names_host_alone_when_url_has_user_port_and_path() {
    assert_eq!(host("https://tiles.openfreemap.org/planet/v/12/1/2.pbf"), "tiles.openfreemap.org");
    assert_eq!(host("http://user:pw@127.0.0.1:8080/a?b#c"), "127.0.0.1");
    assert_eq!(host("http://[::1]:80/x"), "::1");
}

/// A frame of the live map at `zoom`, panned by `pans`, over synthetic streets saved in `dir`, with
/// the territories in `territories` when given.
fn drawn(dir: &Path, zoom: u8, pans: &[Pan], territories: Option<&Path>, dense: bool) -> Frame {
    let map = live(zoom, pans);
    let streets = streets_read(dir, &map.camera, dense);
    let overlay = territories.map_or_else(Overlay::new, |path| overlay_read(path, &map.camera));
    let trail = Projected::of(&crate::common::drive(60), None);
    screen::draw_map(&map, None, &trail, &overlay, &streets, &fonts())
}

/// The street lines' colors. White is the scale bar's too, which is fills alone.
const STREET_LINES: [Color; 5] =
    [palette::WATERWAY, palette::MOTORWAY, palette::MAJOR_ROAD, palette::MINOR_ROAD, palette::RAIL];

/// An item's color.
const fn color(item: &Item) -> Option<Color> {
    match item {
        Item::Fill { color, .. } | Item::Line { color, .. } => Some(*color),
        Item::Text { .. } => None,
    }
}

/// How many of `frame`'s items are the streets': the water's spans and the street lines.
fn street_items(frame: &Frame) -> usize {
    frame
        .items
        .iter()
        .filter(|item| match item {
            Item::Fill { color, .. } => *color == palette::WATER,
            Item::Line { color, .. } => STREET_LINES.contains(color),
            Item::Text { .. } => false,
        })
        .count()
}

/// Whether `item` lies wholly on the screen.
const fn inside(item: &Item) -> bool {
    match *item {
        Item::Fill { x, y, w, h, .. } => {
            x >= 0 && y >= 0 && w > 0 && h > 0 && x + w <= WIDTH && y + h <= HEIGHT
        }
        Item::Line { x0, y0, x1, y1, .. } => {
            x0 >= 0
                && x1 >= 0
                && y0 >= 0
                && y1 >= 0
                && x0 < WIDTH
                && x1 < WIDTH
                && y0 < HEIGHT
                && y1 < HEIGHT
        }
        Item::Text { x, y, w, h, .. } => x >= 0 && y >= 0 && x + w <= WIDTH && y + h <= HEIGHT,
    }
}

#[test]
fn screen_keeps_every_street_item_inside_screen_when_panned_at_each_zoom() {
    let pans: [&[Pan]; 4] =
        [&[], &[Pan::Left, Pan::Left], &[Pan::Up, Pan::Right, Pan::Right], &[Pan::Down; 4]];
    for zoom in ZOOMS {
        for pans in pans {
            let dir = tempfile::tempdir().unwrap();
            let frame = drawn(dir.path(), zoom, pans, None, false);
            assert!(street_items(&frame) > 0, "{zoom} {pans:?}");
            for item in &frame.items {
                assert!(inside(item), "{zoom} {pans:?}: {item:?}");
            }
            // Water is drawn as spans, a row tall.
            for item in &frame.items {
                if let Item::Fill { h, color, .. } = item
                    && *color == palette::WATER
                {
                    assert_eq!(*h, 1, "{zoom}");
                }
            }
        }
    }
}

#[test]
fn screen_draws_streets_in_layers_when_territories_are_shown() {
    let caches = tempfile::tempdir().unwrap();
    let held = caches.path().join("territories.db");
    write_territories(&held, &territory_cells(), TERRITORIES_FETCHED);
    // Zoom 12: at 13 the fixture's minor roads pass the budget and are dropped.
    let frame = drawn(&caches.path().join("streets"), 12, &[], Some(&held), false);
    let place = |found: &dyn Fn(&Item) -> bool| -> (usize, usize) {
        let first = frame.items.iter().position(found).expect("drawn");
        let last = frame.items.iter().rposition(found).expect("drawn");
        (first, last)
    };
    let water = place(&|item| color(item) == Some(palette::WATER));
    let roads = place(
        &|item| matches!(item, Item::Line { color, .. } if [palette::MOTORWAY, palette::MAJOR_ROAD, palette::RAIL].contains(color)),
    );
    // A fill a gang's color dimmed for zoom 12, and an outline in it at 0.9.
    let dimmed = |rgb: u32, percent: u32| {
        let c = |shift: u32| (((rgb >> shift) & 0xFF) * percent / 100) as u8;
        Color::rgb(c(16), c(8), c(0))
    };
    let fills = place(&|item| {
        crate::common::GANGS
            .iter()
            .any(|&(_, rgb)| color(item) == Some(dimmed(rgb, fill_percent(12))))
    });
    let edges = place(&|item| {
        crate::common::GANGS.iter().any(|&(_, rgb)| color(item) == Some(dimmed(rgb, 90)))
    });
    let trail =
        place(&|item| matches!(item, Item::Line { color, .. } if palette::HEAT.contains(color)));
    let casing = place(&|item| matches!(item, Item::Line { color, .. } if *color == Color::BLACK));
    let ring =
        place(&|item| matches!(item, Item::Fill { color, h: 1, .. } if *color == Color::BLACK));
    let dot = place(&|item| matches!(item, Item::Fill { color, .. } if *color == palette::HERE));
    assert!(water.1 < fills.0, "water under the fills");
    assert!(fills.1 < roads.0, "fills under the roads");
    assert!(roads.1 < edges.0, "roads under the outlines");
    assert!(edges.1 < casing.0, "outlines under the trail's casing");
    assert!(casing.1 < trail.0, "the casing under the trail");
    assert!(trail.1 < ring.1 && ring.1 < dot.0, "the trail, the dot's ring, the dot");
    // Waterways before roads, the least roads first.
    let waterway =
        place(&|item| matches!(item, Item::Line { color, .. } if *color == palette::WATERWAY));
    let rail = place(&|item| matches!(item, Item::Line { color, .. } if *color == palette::RAIL));
    let motorway =
        place(&|item| matches!(item, Item::Line { color, .. } if *color == palette::MOTORWAY));
    assert!(waterway.1 < rail.0 && rail.1 < motorway.0);
}

#[test]
fn screen_draws_road_classes_by_zoom_when_streets_are_shown() {
    for zoom in ZOOMS {
        let dir = tempfile::tempdir().unwrap();
        let (map, streets) = centered(dir.path(), zoom, &every_class());
        let frame = screen::draw_map(
            &map,
            None,
            &Projected::default(),
            &Overlay::new(),
            &streets,
            &fonts(),
        );
        let has = |wanted: Color| {
            frame
                .items
                .iter()
                .any(|item| matches!(item, Item::Line { color, .. } if *color == wanted))
        };
        assert!(has(palette::MOTORWAY), "{zoom}");
        assert!(has(palette::MAJOR_ROAD), "{zoom}");
        assert_eq!(has(palette::RAIL), zoom >= RAIL_ZOOM, "{zoom}");
        assert_eq!(has(palette::MINOR_ROAD), zoom >= MINOR_ZOOM, "{zoom}");
    }
}

/// Each run of adjacent rows that the level lines in `color` take in `frame`, by its length.
fn widths(frame: &Frame, color: Color) -> Vec<usize> {
    let mut rows: Vec<i32> = frame
        .items
        .iter()
        .filter_map(|item| match *item {
            Item::Line { y0, y1, color: c, .. } if y0 == y1 && c == color => Some(y0),
            _ => None,
        })
        .collect();
    rows.sort_unstable();
    rows.dedup();
    let mut runs: Vec<usize> = Vec::new();
    for (i, &row) in rows.iter().enumerate() {
        match runs.last_mut() {
            Some(run) if i > 0 && rows[i - 1] + 1 == row => *run += 1,
            _ => runs.push(1),
        }
    }
    runs
}

#[test]
fn screen_draws_roads_wider_when_zoom_is_closest() {
    for zoom in ZOOMS {
        let dir = tempfile::tempdir().unwrap();
        let (map, streets) = centered(dir.path(), zoom, &every_class());
        let frame = screen::draw_map(
            &map,
            None,
            &Projected::default(),
            &Overlay::new(),
            &streets,
            &fonts(),
        );
        // Each road a run of rows as wide as its class draws at this zoom.
        let road = if zoom >= WIDE_ROAD_ZOOM { 3 } else { 2 };
        let minor = if zoom >= WIDE_MINOR_ZOOM { 2 } else { 1 };
        let all = |color: Color, width: usize| {
            let runs = widths(&frame, color);
            !runs.is_empty() && runs.iter().all(|&run| run == width)
        };
        assert!(all(palette::MOTORWAY, road), "{zoom}: motorway");
        assert!(all(palette::MAJOR_ROAD, road), "{zoom}: major roads");
        assert!(all(palette::RAIL, 1) || zoom < RAIL_ZOOM, "{zoom}: rail");
        assert!(all(palette::MINOR_ROAD, minor) || zoom < MINOR_ZOOM, "{zoom}: minor roads");
    }
    assert_eq!((WIDE_ROAD_ZOOM, WIDE_MINOR_ZOOM), (13, 14));
}

#[test]
fn screen_counts_each_line_of_a_wide_road_when_budget_is_kept() {
    // One motorway across each tile: the same tiles cover the screen at every zoom, so a 3-px road
    // is three items where a 2-px road is two.
    let body =
        one_layer("transportation", &[Feature::road("motorway", vec![(0, 2048), (4096, 2048)])]);
    let count = |zoom: u8| {
        let dir = tempfile::tempdir().unwrap();
        let (map, streets) = centered(dir.path(), zoom, &body);
        street_items(&screen::draw_map(
            &map,
            None,
            &Projected::default(),
            &Overlay::new(),
            &streets,
            &fonts(),
        ))
    };
    let (two, three) = (count(WIDE_ROAD_ZOOM - 1), count(WIDE_ROAD_ZOOM));
    assert!(two > 0 && two % 2 == 0, "{two}");
    assert_eq!(three * 2, two * 3);
}

/// The live map at `zoom` on the middle of a street tile, every tile its screen meets holding
/// `body`, saved in `dir` and read.
fn centered(dir: &Path, zoom: u8, body: &[u8]) -> (MapScreen, Streets) {
    let z = street_zoom(zoom);
    let tile = TileId { z, x: 100 << (z - 8), y: 90 << (z - 8) };
    let center = World {
        x: i64::from(tile.x) * tile.side() + tile.side() / 2,
        y: i64::from(tile.y) * tile.side() + tile.side() / 2,
    };
    let mut map = MapScreen::live(Some(center));
    map.camera.zoom = zoom;
    for placed in cover(&map.camera) {
        cache::save(dir, placed.tile, body, SystemTime::now()).unwrap();
    }
    let mut streets = Streets::new(true);
    streets.open();
    while let Some(tile) = streets.camera(&map.camera) {
        streets.read(read(dir, tile, SystemTime::now()));
    }
    (map, streets)
}

#[test]
fn screen_fills_lake_around_its_island_when_water_is_drawn() {
    // One tile of a lake with an island, the camera on the tile's middle at zoom 13.
    let outer = vec![(0, 0), (4096, 0), (4096, 4096), (0, 4096)];
    let island = vec![(1748, 1748), (1748, 2348), (2348, 2348), (2348, 1748)];
    let body = one_layer(
        "water",
        &[Feature { tags: Vec::new(), geometry: Geometry::Rings(vec![outer, island]) }],
    );
    let dir = tempfile::tempdir().unwrap();
    let (map, streets) = centered(dir.path(), 13, &body);
    let frame =
        screen::draw_map(&map, None, &Projected::default(), &Overlay::new(), &streets, &fonts());
    let row = HEIGHT / 2;
    let spans: Vec<(i32, i32)> = frame
        .items
        .iter()
        .filter_map(|item| match *item {
            Item::Fill { x, y, w, h: 1, color } if y == row && color == palette::WATER => {
                Some((x, w))
            }
            _ => None,
        })
        .collect();
    // The island is 75 px wide at zoom 13 around the center: water on each side, none on it.
    assert_eq!(spans.len(), 2, "{spans:?}");
    let gap = (spans[0].0 + spans[0].1, spans[1].0);
    assert!((gap.1 - gap.0 - 75).abs() <= 1, "{gap:?}");
    assert!(gap.0 < WIDTH / 2 && WIDTH / 2 < gap.1);
}

#[test]
fn screen_draws_minor_roads_when_zoom_is_closest_and_tiles_are_not_dense() {
    assert_eq!(STREET_ITEMS, 8_000);
    for zoom in MINOR_ZOOM..=*ZOOMS.end() {
        let dir = tempfile::tempdir().unwrap();
        let frame = drawn(dir.path(), zoom, &[], None, false);
        let minor = frame
            .items
            .iter()
            .any(|item| matches!(item, Item::Line { color, .. } if *color == palette::MINOR_ROAD));
        assert!(minor, "{zoom}: {}", street_items(&frame));
    }
}

#[test]
fn screen_keeps_streets_under_budget_when_tiles_are_dense() {
    for zoom in ZOOMS {
        let dir = tempfile::tempdir().unwrap();
        let frame = drawn(dir.path(), zoom, &[], None, true);
        let items = street_items(&frame);
        assert!(items <= STREET_ITEMS, "{zoom}: {items}");
        let motorway = frame
            .items
            .iter()
            .any(|item| matches!(item, Item::Line { color, .. } if *color == palette::MOTORWAY));
        assert!(motorway, "motorways always draw at {zoom}");
        for item in &frame.items {
            assert!(inside(item), "{zoom}: {item:?}");
        }
    }
}

/// The lines in `color` in `frame`.
fn lines_of(frame: &Frame, color: Color) -> Vec<Item> {
    frame
        .items
        .iter()
        .filter(|item| matches!(item, Item::Line { color: c, .. } if *c == color))
        .cloned()
        .collect()
}

/// Whether `frame` draws a minor road wholly in the box from (`x0`, `y0`) to (`x1`, `y1`),
/// those excluded.
fn minor_in(frame: &Frame, (x0, y0): (i32, i32), (x1, y1): (i32, i32)) -> bool {
    lines_of(frame, palette::MINOR_ROAD).iter().any(|item| match *item {
        Item::Line { x0: a, y0: b, x1: c, y1: d, .. } => {
            (x0..x1).contains(&a.min(c))
                && (x0..x1).contains(&a.max(c))
                && (y0..y1).contains(&b.min(d))
                && (y0..y1).contains(&b.max(d))
        }
        _ => false,
    })
}

/// A street tile of short stubs, 4 px long at zoom 14: minor roads every 8 px across and 4 px
/// down, secondary roads every 8 px across and 16 px down, and one motorway. Over a whole screen
/// at zoom 14 that is about 9,200 items, past the budget by under a quarter screen's minor roads.
fn stubs() -> Vec<u8> {
    let stub =
        |class: &'static str, x: i32, y: i32| Feature::road(class, vec![(x, y), (x + 32, y)]);
    // The motorway near each tile's foot: on the screen above the corner wherever it lies.
    let mut roads = vec![Feature::road("motorway", vec![(0, 3900), (4096, 3900)])];
    for x in (0..4096).step_by(64) {
        for y in (0..4096).step_by(32) {
            roads.push(stub("minor", x, y));
        }
        for y in (16..4096).step_by(128) {
            roads.push(stub("secondary", x, y));
        }
    }
    one_layer("transportation", &roads)
}

/// The corner four street tiles meet at, for a view at zoom 14.
fn corner() -> World {
    let tile = TileId { z: 13, x: 100 << 5, y: 90 << 5 };
    World { x: i64::from(tile.x) * tile.side(), y: i64::from(tile.y) * tile.side() }
}

/// The live map at zoom 14 centered `dx` and `dy` screen pixels from [`corner`].
fn near_corner(dx: i64, dy: i64) -> MapScreen {
    let scale = 1i64 << (REF_ZOOM - 14);
    let mut map =
        MapScreen::live(Some(World { x: corner().x + dx * scale, y: corner().y + dy * scale }));
    map.camera.zoom = 14;
    map.camera.following = false;
    map
}

/// The four tiles around [`corner`], each holding `body`, saved in `dir` and read, the nearest
/// `map`'s center first.
fn stubbed(dir: &Path, map: &MapScreen, body: &[u8]) -> Streets {
    let tiles = cover(&map.camera);
    assert_eq!(tiles.len(), 4);
    for placed in &tiles {
        cache::save(dir, placed.tile, body, SystemTime::now()).unwrap();
    }
    held_in(dir, &map.camera, true)
}

/// `map` over `streets`, with no trail, keeping the trim in `trim`.
fn trimmed(map: &MapScreen, streets: &Streets, trim: &mut StreetTrim) -> Frame {
    let layers = (&Overlay::new(), streets);
    screen::draw_map_with(map, None, &Projected::default(), layers, (trim, None), &fonts())
}

#[test]
fn screen_trims_farthest_tiles_first_when_streets_pass_budget() {
    // The tiles' corner 60 px left and 30 px above the center: the north-west tile is the
    // farthest, then the south-west, the north-east and the south-east, under the center.
    let map = near_corner(60, 30);
    let dir = tempfile::tempdir().unwrap();
    let streets = stubbed(dir.path(), &map, &stubs());
    let frame = trimmed(&map, &streets, &mut StreetTrim::default());
    let items = street_items(&frame);
    assert!(items <= STREET_ITEMS, "{items}");
    let (corner_x, corner_y) = (WIDTH / 2 - 60, HEIGHT / 2 - 30);
    // The two western tiles leave out their minor roads; the eastern keep them.
    assert!(!minor_in(&frame, (0, 0), (corner_x, HEIGHT)), "west");
    assert!(minor_in(&frame, (corner_x + 1, 0), (WIDTH, corner_y)), "north-east");
    assert!(minor_in(&frame, (corner_x + 1, corner_y + 1), (WIDTH, HEIGHT)), "south-east");
    // Every tile keeps its secondary roads and the motorway.
    for (x0, x1) in [(0, corner_x), (corner_x + 1, WIDTH)] {
        let secondary = lines_of(&frame, palette::MAJOR_ROAD)
            .iter()
            .any(|item| matches!(*item, Item::Line { x0: a, .. } if (x0..x1).contains(&a)));
        assert!(secondary, "{x0}..{x1}");
    }
    assert!(!lines_of(&frame, palette::MOTORWAY).is_empty());
    for item in &frame.items {
        assert!(inside(item), "{item:?}");
    }
}

#[test]
fn screen_keeps_trim_when_center_moves_a_few_pixels() {
    // Just north-west of the corner, the south-east tile is the farthest.
    let dir = tempfile::tempdir().unwrap();
    let first = near_corner(-1, -2);
    let streets = stubbed(dir.path(), &first, &stubs());
    let mut trim = StreetTrim::default();
    let frame = trimmed(&first, &streets, &mut trim);
    let (cx, cy) = (WIDTH / 2 + 1, HEIGHT / 2 + 2);
    assert!(!minor_in(&frame, (cx + 1, cy + 1), (WIDTH, HEIGHT)), "south-east trimmed");
    assert!(minor_in(&frame, (0, 0), (cx - 1, cy - 1)), "north-west kept");
    // Three pixels each way puts the corner north-west of the center, where a fresh trim would
    // take the north-west tile instead. The kept trim holds.
    let moved = near_corner(2, 2);
    let held = trimmed(&moved, &streets, &mut trim);
    let (cx, cy) = (WIDTH / 2 - 2, HEIGHT / 2 - 2);
    assert!(!minor_in(&held, (cx + 1, cy + 1), (WIDTH, HEIGHT)), "south-east still trimmed");
    assert!(minor_in(&held, (0, 0), (cx - 1, cy - 1)), "north-west still kept");
    let fresh = trimmed(&moved, &streets, &mut StreetTrim::default());
    assert!(!minor_in(&fresh, (0, 0), (cx - 1, cy - 1)), "a fresh trim takes the north-west");
    // Drawn again, the frame is the same.
    assert!(trimmed(&moved, &streets, &mut trim) == held);
}

#[test]
fn screen_plans_trim_again_when_center_moves_past_a_quarter_screen() {
    let dir = tempfile::tempdir().unwrap();
    let first = near_corner(-1, -2);
    let streets = stubbed(dir.path(), &first, &stubs());
    let mut trim = StreetTrim::default();
    let _ = trimmed(&first, &streets, &mut trim);
    // A quarter of the screen's width is 120 px: past it, the trim is planned afresh.
    let moved = near_corner(-1 + 121, -2);
    let frame = trimmed(&moved, &streets, &mut trim);
    assert!(frame == trimmed(&moved, &streets, &mut StreetTrim::default()));
    // And at a new zoom, afresh too.
    let mut zoomed = first.clone();
    zoomed.camera.zoom = 13;
    let _ = trimmed(&first, &streets, &mut trim);
    let streets_13 = held_in(dir.path(), &zoomed.camera, true);
    let frame = trimmed(&zoomed, &streets_13, &mut trim);
    assert!(frame == trimmed(&zoomed, &streets_13, &mut StreetTrim::default()));
}

#[test]
fn screen_keeps_center_minor_roads_when_tiles_arrive_one_by_one() {
    let map = near_corner(60, 30);
    let dir = tempfile::tempdir().unwrap();
    let _ = stubbed(dir.path(), &map, &stubs());
    let mut streets = Streets::new(true);
    streets.open();
    // Read one at a time, the nearest the center first, as the loop does, the trim kept.
    let mut trim = StreetTrim::default();
    let mut near: Option<Vec<Item>> = None;
    let mut arrived = 0;
    while let Some(tile) = streets.camera(&map.camera) {
        streets.read(read(dir.path(), tile, SystemTime::now()));
        arrived += 1;
        let frame = trimmed(&map, &streets, &mut trim);
        let minor = lines_of(&frame, palette::MINOR_ROAD);
        let central = |item: &&Item| {
            matches!(**item, Item::Line { x0, y0, .. }
                if (x0 - WIDTH / 2).abs() <= 40 && (y0 - HEIGHT / 2).abs() <= 20)
        };
        match &near {
            None => near = Some(minor.iter().filter(central).cloned().collect()),
            Some(near) => {
                for item in near {
                    assert!(minor.contains(item), "after tile {arrived}: {item:?}");
                }
            }
        }
    }
    assert_eq!(arrived, 4);
    assert!(!near.unwrap_or_default().is_empty());
}

#[test]
fn screen_draws_attribution_when_streets_are_on_screen() {
    let dir = tempfile::tempdir().unwrap();
    let frame = drawn(dir.path(), 12, &[], None, false);
    let attribution = wording::ascii(wording::MAP_ATTRIBUTION);
    let text = frame.items.iter().find_map(|item| match item {
        Item::Text { text, x, y, w, size, .. } if *text == attribution => Some((*x, *y, *w, *size)),
        _ => None,
    });
    let (x, y, w, size) = text.expect("the attribution");
    assert_eq!(size, Fonts::SMALL);
    assert!(x + w <= WIDTH && x > WIDTH / 2, "bottom right");
    assert!(y > HEIGHT / 2 && y + fonts().line(Fonts::SMALL) < HEIGHT - 14, "above the zoom ticks");

    // With no streets on screen, none.
    let bare = screen::draw_map(
        &live(12, &[]),
        None,
        &Projected::default(),
        &Overlay::new(),
        &Streets::new(true),
        &fonts(),
    );
    assert!(
        !bare
            .items
            .iter()
            .any(|item| matches!(item, Item::Text { text, .. } if *text == attribution))
    );
}

/// `camera`'s screen tiles from `dir`, read into an overlay in `order`: the nearest first, or the
/// farthest.
fn held_in(dir: &Path, camera: &Camera, nearest_first: bool) -> Streets {
    let mut tiles: Vec<TileId> = cover(camera).into_iter().map(|placed| placed.tile).collect();
    if !nearest_first {
        tiles.reverse();
    }
    let mut streets = Streets::new(true);
    streets.open();
    for tile in tiles {
        streets.read(read(dir, tile, SystemTime::now()));
    }
    streets
}

/// Assert that the map at `camera` over the tiles `dir` holds draws one frame, however often it is
/// drawn and in whatever order its tiles came in.
fn assert_draws_alike(dir: &Path, camera: Camera, what: &str) -> Frame {
    let mut map = MapScreen::live(Some(camera.center));
    map.camera = camera;
    let draw = |streets: &Streets| {
        screen::draw_map(&map, None, &Projected::default(), &Overlay::new(), streets, &fonts())
    };
    let streets = held_in(dir, &map.camera, true);
    let first = draw(&streets);
    for n in 0..50 {
        assert!(draw(&streets) == first, "{what}: draw {n} differs");
    }
    let reversed = held_in(dir, &map.camera, false);
    assert!(draw(&reversed) == first, "{what}: tiles read farthest first");
    // A fresh overlay of the same tiles.
    assert!(draw(&held_in(dir, &map.camera, true)) == first, "{what}: a fresh overlay");
    first
}

#[test]
fn screen_draws_same_frame_when_same_state_is_drawn_again() {
    for zoom in ZOOMS {
        for pans in [&[][..], &[Pan::Left, Pan::Up], &[Pan::Right; 3]] {
            let dir = tempfile::tempdir().unwrap();
            let map = live(zoom, pans);
            let _ = streets_read(dir.path(), &map.camera, true);
            let frame = assert_draws_alike(dir.path(), map.camera, &format!("{zoom} {pans:?}"));
            for item in &frame.items {
                assert!(inside(item), "{zoom}: {item:?}");
            }
        }
    }
}

#[test]
#[ignore = "reads real tiles a bench saved, which stay outside the repository: \
    set WARTUI_CITY_TILES to their directory"]
fn screen_draws_same_frame_when_real_city_is_drawn_again() {
    let (source, held) = real_tiles("WARTUI_CITY_TILES").expect("WARTUI_CITY_TILES");
    for zoom in [12, 13, 14] {
        let z = street_zoom(zoom);
        let Some(middle) = crate::common::streets::real_middle(&held, z) else { continue };
        // The middle and a grid of views around it, a third of a screen apart.
        let scale = 1i64 << (REF_ZOOM - zoom);
        for dy in -3..=3 {
            for dx in -3..=3 {
                let center = World {
                    x: middle.x + dx * i64::from(WIDTH) / 3 * scale,
                    y: middle.y + dy * i64::from(HEIGHT) / 3 * scale,
                };
                let camera = Camera { center, zoom, following: false };
                let dir = tempfile::tempdir().unwrap();
                let _ = crate::common::streets::real_read(&source, dir.path(), &camera);
                assert_draws_alike(dir.path(), camera, &format!("{zoom} {dx} {dy}"));
            }
        }
    }
}
