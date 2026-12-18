//! The map's camera on Web Mercator, and the trail projected for it.

use wartui_core::trail::TrailPoint;
use wartui_pager::map::{Camera, Extent, LIVE_ZOOM, Pan, Projected, REF_ZOOM, World, ZOOMS};
use wartui_pager::screen::{HEIGHT, WIDTH};

use crate::common::{DRIVE_END, drive};

/// A camera on [`DRIVE_END`] at `zoom`, following.
fn camera(zoom: u8) -> Camera {
    Camera { center: World::of(DRIVE_END), zoom, following: true }
}

/// Whether `a` and `b` are within a millionth of a degree.
fn near(a: TrailPoint, b: TrailPoint) -> bool {
    (a.lat - b.lat).abs() < 1e-6 && (a.lon - b.lon).abs() < 1e-6
}

#[test]
fn world_gives_back_its_point_when_projected_and_read_again() {
    for point in [
        DRIVE_END,
        TrailPoint { lat: 0.0, lon: 0.0 },
        TrailPoint { lat: -33.9, lon: 151.2 },
        TrailPoint { lat: 64.1, lon: -21.9 },
    ] {
        let back = World::of(point).point();
        assert!(near(back, point), "{point:?} -> {back:?}");
    }
}

#[test]
fn camera_puts_its_center_mid_screen_and_reads_it_back_when_projected() {
    for zoom in ZOOMS {
        let camera = camera(zoom);
        let (x, y) = camera.screen(camera.center);
        assert_eq!((x, y), (f64::from(WIDTH) / 2.0, f64::from(HEIGHT) / 2.0));
        let corner = camera.unproject(0.0, 0.0);
        let (cx, cy) = camera.screen(World::of(corner));
        assert!(cx.abs() < 0.01 && cy.abs() < 0.01, "{zoom}: {cx},{cy}");
    }
}

#[test]
fn camera_pans_a_third_of_the_screen_and_stops_following_when_panned() {
    for (pan, (dx, dy)) in [
        (Pan::Left, (-f64::from(WIDTH / 3), 0.0)),
        (Pan::Right, (f64::from(WIDTH / 3), 0.0)),
        (Pan::Up, (0.0, -f64::from(HEIGHT / 3))),
        (Pan::Down, (0.0, f64::from(HEIGHT / 3))),
    ] {
        let start = camera(LIVE_ZOOM);
        let mut moved = start;
        moved.pan(pan);
        assert!(!moved.following);
        // The old center sits a third of the screen the other way.
        let (x, y) = moved.screen(start.center);
        assert_eq!(
            (x - f64::from(WIDTH) / 2.0, y - f64::from(HEIGHT) / 2.0),
            (-dx, -dy),
            "{pan:?}"
        );
    }
}

#[test]
fn camera_keeps_center_and_stays_in_range_when_zoom_steps() {
    let mut camera = camera(*ZOOMS.end());
    let center = camera.center;
    assert!(!camera.step_zoom(true));
    assert_eq!(camera.zoom, *ZOOMS.end());
    for zoom in ZOOMS.rev().skip(1) {
        assert!(camera.step_zoom(false));
        assert_eq!((camera.zoom, camera.center, camera.following), (zoom, center, true));
    }
    assert!(!camera.step_zoom(false));
    assert_eq!(camera.zoom, *ZOOMS.start());
}

#[test]
fn camera_halves_meters_per_pixel_when_zoom_steps_closer() {
    let far = camera(10).m_per_px();
    let close = camera(11).m_per_px();
    assert!((far / close - 2.0).abs() < 1e-9, "{far} {close}");
    // About 98 m at zoom 10 at 50° N.
    assert!((far - 98.3).abs() < 0.5, "{far}");
}

#[test]
fn camera_fits_whole_extent_at_closest_zoom_that_holds_it_when_fitted() {
    let projected = Projected::of(&drive(40), None);
    let extent = projected.extent().expect("a drive");
    let fitted = Camera::fit(extent);
    assert!(fitted.following);
    let inside = |camera: &Camera| {
        [extent.min, extent.max].iter().all(|&corner| {
            let (x, y) = camera.screen(corner);
            (0.0..=f64::from(WIDTH)).contains(&x) && (0.0..=f64::from(HEIGHT)).contains(&y)
        })
    };
    assert!(inside(&fitted), "{fitted:?}");
    // One step closer no longer holds it, unless the closest step already does.
    if fitted.zoom < *ZOOMS.end() {
        let closer = Camera { zoom: fitted.zoom + 1, ..fitted };
        assert!(!inside(&closer), "{closer:?}");
    }
}

#[test]
fn camera_fits_at_farthest_zoom_when_no_zoom_holds_the_extent() {
    let a = World::of(TrailPoint { lat: 40.0, lon: -30.0 });
    let b = World::of(TrailPoint { lat: 55.0, lon: 10.0 });
    let fitted =
        Camera::fit(Extent { min: World { x: a.x, y: b.y }, max: World { x: b.x, y: a.y } });
    assert_eq!(fitted.zoom, *ZOOMS.start());
}

#[test]
fn camera_fits_at_closest_zoom_when_extent_is_one_point() {
    let at = World::of(DRIVE_END);
    let fitted = Camera::fit(Extent { min: at, max: at });
    assert_eq!((fitted.zoom, fitted.center), (*ZOOMS.end(), at));
}

#[test]
fn projected_keeps_closed_segments_and_grows_extent_when_trail_grows() {
    let trail = drive(30);
    let mut projected = Projected::default();
    projected.update(1, &trail[..10], Some(&trail[10]));
    let first = projected.extent().expect("ten segments");
    projected.update(1, &trail[..20], Some(&trail[20]));
    let grown = projected.extent().expect("twenty segments");
    assert!(grown.max.x > first.max.x);
    assert_eq!(projected.lines().count(), 21);
    assert_eq!(projected.last(), trail[20].points.last().map(|&p| World::of(p)));
    // The same as projecting the whole at once.
    assert_eq!(projected, {
        let mut whole = Projected::default();
        whole.update(1, &trail[..20], Some(&trail[20]));
        whole
    });
}

#[test]
fn projected_starts_over_when_epoch_changes() {
    let trail = drive(10);
    let mut projected = Projected::default();
    projected.update(1, &trail, None);
    projected.update(2, &trail[..2], None);
    assert_eq!(projected.lines().count(), 2);
    projected.update(3, &[], None);
    assert_eq!((projected.extent(), projected.last()), (None, None));
}

#[test]
fn world_holds_the_world_in_reference_pixels_when_at_its_edges() {
    let west = World::of(TrailPoint { lat: 0.0, lon: -180.0 });
    let east = World::of(TrailPoint { lat: 0.0, lon: 180.0 });
    assert_eq!(east.x - west.x, 1 << (8 + u32::from(REF_ZOOM)));
}
