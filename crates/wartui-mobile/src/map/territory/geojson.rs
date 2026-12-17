//! A view's cells as GeoJSON text, the form a phone's map source parses in native code.
//!
//! **The core writes the text, so Android and iOS draw from one builder** and the binding carries
//! one string, not a record per run. Built in Kotlin from records, the text costs about 30 µs a
//! record on a tablet, over a second for a full view, and the records' transfer adds tens of
//! milliseconds more (#700).
//!
//! **Coordinates are written from the core's integer micro-degrees, with no float formatting.**
//! A run's east and north edges are added in micro-degrees, so they are exact and agree with the
//! cell a tap reads. A value is written as its sign, its whole degrees, then `.` and its fraction
//! with trailing zeros trimmed; a whole degree has no `.` at all (`5`, not `5.0`). That is
//! Rust's shortest form of the same `f64`, and valid JSON: no leading `+` and no `-0`.
//!
//! **The text keeps the shape the map's layers read**: a FeatureCollection with no whitespace, one
//! Polygon feature per record, its ring `[lon,lat]` from the south-west corner, which is where a
//! record's latitude and longitude put it, and the gang's color in `color` as `#rrggbb`.

use wartui_core::territory::View;

/// The collection with no feature, which a front end compares against to draw nothing.
pub(crate) const EMPTY: &str = r#"{"type":"FeatureCollection","features":[]}"#;

const HEAD: &str = r#"{"type":"FeatureCollection","features":["#;
const TAIL: &str = "]}";
const FEATURE_HEAD: &str = r#"{"type":"Feature","geometry":{"type":"Polygon","coordinates":[["#;
const FEATURE_COLOR: &str = r##"]]},"properties":{"color":"#"##;
const FEATURE_TAIL: &str = r#""}}"#;

/// The most bytes one decimal takes: `-180.999999`.
const DECIMAL_BYTES: usize = 11;

/// The most bytes one feature takes, a separating comma included, so the text is allocated once.
const FEATURE_BYTES: usize = 1
    + FEATURE_HEAD.len()
    + 5 * (4 + 2 * DECIMAL_BYTES)
    + FEATURE_COLOR.len()
    + 6
    + FEATURE_TAIL.len();

/// `view`'s runs as a FeatureCollection, one Polygon per run: `cells` steps wide and one step tall.
pub(crate) fn collection(view: &View) -> String {
    let mut out = String::with_capacity(HEAD.len() + view.runs.len() * FEATURE_BYTES + TAIL.len());
    out.push_str(HEAD);
    // Each edge is written once per run and copied into the ring's positions.
    let (mut west, mut south, mut east, mut north) =
        (String::new(), String::new(), String::new(), String::new());
    for (i, run) in view.runs.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let (lat, lng) = (i64::from(run.lat), i64::from(run.lng));
        for (text, micro) in [
            (&mut west, lng),
            (&mut south, lat),
            (&mut east, lng + i64::from(run.cells) * i64::from(view.lng_step)),
            (&mut north, lat + i64::from(view.lat_step)),
        ] {
            text.clear();
            push_degrees(text, micro);
        }
        out.push_str(FEATURE_HEAD);
        for (i, (lon, lat)) in
            [(&west, &south), (&east, &south), (&east, &north), (&west, &north), (&west, &south)]
                .into_iter()
                .enumerate()
        {
            if i > 0 {
                out.push(',');
            }
            out.push('[');
            out.push_str(lon);
            out.push(',');
            out.push_str(lat);
            out.push(']');
        }
        out.push_str(FEATURE_COLOR);
        push_hex(&mut out, run.color.rgb());
        out.push_str(FEATURE_TAIL);
    }
    out.push_str(TAIL);
    out
}

/// `micro` micro-degrees as a decimal: `-83.02`, `5`, `0.000001`.
fn push_degrees(out: &mut String, micro: i64) {
    if micro < 0 {
        out.push('-');
    }
    let magnitude = micro.unsigned_abs();
    push_digits(out, magnitude / 1_000_000, 1);
    let mut fraction = magnitude % 1_000_000;
    if fraction == 0 {
        return;
    }
    let mut width = 6;
    while fraction.is_multiple_of(10) {
        fraction /= 10;
        width -= 1;
    }
    out.push('.');
    push_digits(out, fraction, width);
}

/// `value`'s decimal digits, zero-padded to at least `width`.
fn push_digits(out: &mut String, mut value: u64, width: usize) {
    // `u64::MAX` has 20 digits, and `width` is at most 6.
    let mut digits = [0u8; 20];
    let mut len = 0;
    while value > 0 || len < width {
        digits[len] = b'0' + (value % 10) as u8;
        value /= 10;
        len += 1;
    }
    for &digit in digits[..len].iter().rev() {
        out.push(char::from(digit));
    }
}

/// `0xRRGGBB` as six lowercase hex digits.
fn push_hex(out: &mut String, color: u32) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for shift in (0..6).rev() {
        out.push(char::from(HEX[(color >> (shift * 4)) as usize & 0xF]));
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use wartui_core::territory::{Color, Run};

    use super::*;

    fn degrees(micro: i64) -> String {
        let mut out = String::new();
        push_degrees(&mut out, micro);
        out
    }

    fn run(lat: i32, lng: i32, cells: u32, color: u32) -> Run {
        let color = Color::from_hex(&format!("#{color:06x}")).expect("a color");
        Run { lat, lng, cells, color }
    }

    #[test]
    fn geojson_degrees_writes_each_edge_case() {
        let cases = [
            (0, "0"),
            (1, "0.000001"),
            (-1, "-0.000001"),
            (1_000_000, "1"),
            (-1_000_000, "-1"),
            (180_000_000, "180"),
            (-180_000_000, "-180"),
            (-83_020_000, "-83.02"),
            (500_000, "0.5"),
            (12_345_600, "12.3456"),
            (i64::MAX, "9223372036854.775807"),
            (i64::MIN, "-9223372036854.775808"),
        ];
        for (micro, text) in cases {
            assert_eq!(degrees(micro), text, "{micro} µ°");
        }
    }

    #[test]
    fn geojson_degrees_matches_shortest_float_when_within_the_globe() {
        // Rust writes an `f64` in its shortest round-trip form, which for a micro-degree value is
        // its exact decimal: the integer form agrees with it across the globe.
        for micro in (-181_000_000..=181_000_000).step_by(7_919).chain([-1, 1, 999_999]) {
            assert_eq!(degrees(micro), format!("{}", micro as f64 / 1_000_000.0), "{micro} µ°");
        }
    }

    #[test]
    fn geojson_collection_writes_empty_collection_when_view_has_no_runs() {
        let view = View { lat_step: 20_000, lng_step: 20_000, runs: Vec::new() };
        assert_eq!(collection(&view), EMPTY);
    }

    #[test]
    fn geojson_collection_pads_color_when_it_has_leading_zeros() {
        let view = View { lat_step: 20_000, lng_step: 20_000, runs: vec![run(0, 0, 1, 0x00_000a)] };
        assert!(collection(&view).contains(r##""color":"#00000a""##));
    }

    #[test]
    fn geojson_collection_stays_within_capacity_when_edges_are_widest() {
        // Every number at its widest, so the estimate covers any run.
        let runs = vec![run(-89_999_999, -179_999_999, 1, 0xFF_FFFF); 100];
        let view = View { lat_step: 1, lng_step: 1, runs };
        let text = collection(&view);
        assert!(text.len() <= HEAD.len() + 100 * FEATURE_BYTES + TAIL.len());
    }

    #[test]
    fn geojson_collection_prints_time_when_view_holds_36000_runs() {
        // A full view at zoom 6 on a tablet's bench; prints its time, asserts none.
        let runs: Vec<Run> = (0..36_000)
            .map(|i| {
                run(-1_000_000 + (i / 200) * 20_000, -2_000_000 + (i % 200) * 20_000, 1, 0x12_3456)
            })
            .collect();
        let view = View { lat_step: 20_000, lng_step: 20_000, runs };
        let began = Instant::now();
        let text = collection(&view);
        let took = began.elapsed();
        println!("36,000 runs: {} bytes in {took:?}", text.len());
        assert!(text.starts_with(HEAD) && text.ends_with(TAIL));
    }
}
