//! Where a keep for offline goes among the areas kept (`wartui_app::openfreemap::place`). Every
//! center is synthetic: 0°/0°, or round numbers away from any real place.

use wartui_app::openfreemap::{
    EARTH_RADIUS_M, KEPT_AREAS, KeptCenter, Placement, Why, distance_m, place,
};

/// Meters in a degree of latitude, on the mean Earth.
fn degree_m() -> f64 {
    EARTH_RADIUS_M * std::f64::consts::PI / 180.0
}

/// An area `id` of `meters` around `lat`, `lon`, kept at `kept_unix`.
const fn area(id: u64, (lat, lon): (f64, f64), meters: f64, kept_unix: i64) -> KeptCenter {
    KeptCenter { id, lat, lon, meters, kept_unix }
}

/// [`KEPT_AREAS`] areas of 80 km, 10° apart along the equator, the first kept first.
fn full() -> Vec<KeptCenter> {
    (0..KEPT_AREAS as u64)
        .map(|i| area(i + 1, (0.0, 10.0 * i as f64), 80_000.0, 1_000 + i as i64))
        .collect()
}

#[test]
fn place_adds_when_none_is_kept() {
    assert_eq!(place(&[], 0.0, 0.0), Placement::Add);
}

#[test]
fn place_adds_when_fewer_than_cap_and_none_is_near() {
    let areas = [area(1, (0.0, 0.0), 80_000.0, 10), area(2, (10.0, 20.0), 80_000.0, 20)];

    assert_eq!(place(&areas, -10.0, -20.0), Placement::Add);
}

#[test]
fn place_replaces_near_area_when_center_is_within_quarter_radius() {
    let areas = [area(1, (0.0, 0.0), 80_000.0, 10), area(2, (10.0, 20.0), 80_000.0, 20)];
    // 19 km north of the second's center: within a quarter of 80 km.
    let north = 10.0 + 19_000.0 / degree_m();

    let placed = place(&areas, north, 20.0);

    assert_eq!(placed, Placement::Replace { id: 2, why: Why::Near });
}

#[test]
fn place_adds_when_center_is_past_quarter_radius() {
    let areas = [area(1, (0.0, 0.0), 80_000.0, 10)];
    // 21 km off: past a quarter of 80 km, though inside the area.
    let north = 21_000.0 / degree_m();

    assert_eq!(place(&areas, north, 0.0), Placement::Add);
}

#[test]
fn place_replaces_near_area_whatever_new_radius() {
    // The rule reads the kept area's radius alone: a wider keep at the same spot replaces it.
    let areas = [area(7, (10.0, 20.0), 400_000.0, 10)];
    let north = 10.0 + 90_000.0 / degree_m();

    assert_eq!(place(&areas, north, 20.0), Placement::Replace { id: 7, why: Why::Near });
}

#[test]
fn place_replaces_nearest_when_two_are_near() {
    let areas = [area(1, (0.0, 0.0), 400_000.0, 10), area(2, (0.0, 0.5), 400_000.0, 20)];

    assert_eq!(place(&areas, 0.0, 0.4), Placement::Replace { id: 2, why: Why::Near });
}

#[test]
fn place_replaces_oldest_when_full_and_none_is_near() {
    let mut areas = full();
    // The third is the oldest.
    areas[2].kept_unix = 5;

    assert_eq!(place(&areas, -40.0, -40.0), Placement::Replace { id: 3, why: Why::Oldest });
}

#[test]
fn place_replaces_lowest_id_when_oldest_tie() {
    let mut areas = full();
    for area in &mut areas {
        area.kept_unix = 1_000;
    }
    areas.reverse();

    assert_eq!(place(&areas, -40.0, -40.0), Placement::Replace { id: 1, why: Why::Oldest });
}

#[test]
fn place_replaces_near_area_when_full() {
    let areas = full();

    assert_eq!(place(&areas, 0.0, 30.0), Placement::Replace { id: 4, why: Why::Near });
}

#[test]
fn distance_measures_great_circle_when_points_differ() {
    assert_eq!(distance_m(10.0, 20.0, 10.0, 20.0), 0.0);
    let degree = distance_m(0.0, 0.0, 1.0, 0.0);
    assert!((degree - degree_m()).abs() < 1.0, "{degree}");
    let half = distance_m(0.0, 0.0, 0.0, 180.0);
    assert!((half - EARTH_RADIUS_M * std::f64::consts::PI).abs() < 1.0, "{half}");
}

#[test]
fn kept_center_debug_prints_no_coordinate_when_formatted() {
    let center = area(3, (12.345_67, -23.456_78), 80_000.0, 1_700_000_000);

    let shown = format!("{center:?}");

    assert_eq!(shown, "KeptCenter { id: 3, meters: 80000.0, kept_unix: 1700000000, .. }");
    for secret in ["12.345", "23.456"] {
        assert!(!shown.contains(secret), "{shown}");
    }
}
