//! A capture's trail: where the drive went, in segments, each with the networks heard on it.
//!
//! The trail is read from the store by row id, `WHERE id > ? ORDER BY id`, a seek with no index.
//! One reader serves a running capture and a saved one: the store is WAL, so a read-only connection
//! ([`crate::store::open_readonly`]) reads beside the writer. A caller polls [`read`] every couple of
//! seconds, and [`read`] holds no statement between calls, so the writer's checkpoints can rewind
//! the WAL. Within a call it reads in batches of 10,000 rows, each its own statement, so the first
//! read of a long capture lets the checkpoint move between batches. Building from engine events
//! instead would need a tap in the runtime, would be lost with the process, and would be a second
//! path for a saved capture.
//!
//! Only Wi-Fi sightings with a position count. A BLE address rotates, so a count of them says
//! little. A cell is heard for kilometers around, and its table is not read. Any other row is
//! skipped whole: no point, no count, and no row to the gap clock. A Wi-Fi row whose BSSID cannot
//! name an access point adds its point and no count, by export's rule.
//!
//! Every time is the row's `rx_at`, never `pos_at`, which is null for a static position and can
//! trail the row by seconds. The builder reads no clock: a segment closes when a later row arrives.
//!
//! **A late row counts its network and draws nothing.** A host source's sighting is stored at the
//! time it was heard and placed where the host was then, and reaches the store up to 30 s later
//! ([`MAX_AGE`]), among rows from further along. Drawn in `id` order, the line would run back to it
//! and out again at each one. So a host source's row up to 30 s earlier than the last one drawn adds
//! its network to the open segment and no point, and breaks, cuts and times nothing. That segment
//! can be a few past where the network was heard, since a closed one never changes.
//!
//! **A node's row is never late**: it is stored as it is heard. One earlier than the last follows a
//! host clock stepped back, and is drawn, so the line goes on by the clock as it is now and a host
//! source's rows are judged against that. In a capture with host sources alone, a step back of 30 s
//! or less cannot be told from late rows, so the line holds still until the clock catches up.
//!
//! Every other row is judged before it is added ([`TrailRules`] holds the numbers):
//!
//! - **A break**, more than 10 s after or 250 m from the last positioned Wi-Fi row, late ones aside,
//!   is a lost fix or a position that jumped. The line breaks there, since drawing across it would
//!   invent a road. A stretch with no Wi-Fi heard for over 10 s breaks it too: the store has no
//!   position between sightings, and a straight line across the gap would not follow the road. 10 s
//!   counts either way, so a host clock stepped back further breaks the line rather than stalling the
//!   time cut until the clock catches up. A smaller step back is no gap, and a segment's end never
//!   falls before its start.
//! - **A cut**, once a segment's path reaches 100 m or its first row is 30 s old, closes it and opens
//!   one that joins it, starting at its last point so the line has no hole. 100 m colors the map
//!   finely enough to tell one street from the next. The time cut closes segments for a parked or
//!   static capture, which never moves 100 m.
//! - **A point** is kept only 5 m or more from the last kept one, which drops a stationary fix's
//!   jitter and keeps a segment to about 20 points. A row with an accuracy wider than 5 m must
//!   step that far instead: a parked phone's fix wanders 10–30 m, and counting each wander as path
//!   would cut a starburst of segments at one spot. Only kept steps add to the path.
//!
//! The row that finds a segment past its length or time counts on the next one.
//!
//! A closed segment never changes, so a front end appends. Heat is a fixed bucket for that reason:
//! a ramp scaled to the capture's maximum would recolor the whole line.
//!
//! Memory: no set spans the capture. The builder holds one segment's addresses, bounded by the
//! networks heard over 100 m or 30 s, a fixed 64 KiB [`Distinct`], and the closed segments. Four
//! hours at 50 km/h is about 2,000 segments of at most 20 points, under 1 MB. That is the only
//! part that grows, and a front end holds the line to draw it anyway.
//!
//! There is no count of networks new on a segment. It would cover only one capture, and it needs an
//! exact set of every address placed, which grows with the drive: the set
//! [`crate::distinct`] declines for the engine's unique counts.

use std::collections::HashSet;

use rusqlite::{Connection, params};
use wartui_proto::bus::RecordKind;
use wartui_proto::mac::Mac;

use crate::distinct::Distinct;
use crate::export::names_access_point;
use crate::record::SourceId;
use crate::source::MAX_AGE;
use crate::store::parse_kind;

/// The Earth's mean radius, in meters.
const EARTH_RADIUS_M: f64 = 6_371_000.0;

/// The rows a trail is built from, past a row id, in commit order, a batch at a time.
const SELECT_ROWS: &str = "SELECT id, rx_at, bssid, kind, lat, lon, accuracy, source \
     FROM observation WHERE id > ?1 ORDER BY id LIMIT ?2";

/// Rows read per statement by [`read`].
const BATCH_ROWS: u32 = 10_000;

/// A place on the line, in degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrailPoint {
    /// Degrees north.
    pub lat: f64,
    /// Degrees east.
    pub lon: f64,
}

/// A segment's count, bucketed for a front end to color. Not `None` and `Some`: they would shadow
/// `Option`'s.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Heat {
    /// No network heard.
    Zero,
    /// From [`TrailRules::heat`]'s first bound.
    Few,
    /// From its second.
    Several,
    /// From its third.
    Many,
    /// From its fourth.
    Dense,
}

impl Heat {
    /// The bucket `count` falls in, under the lower bounds of `Few`, `Several`, `Many` and `Dense`.
    fn of(count: u32, bounds: [u32; 4]) -> Self {
        match bounds.iter().filter(|&&bound| count >= bound).count() {
            0 => Self::Zero,
            1 => Self::Few,
            2 => Self::Several,
            3 => Self::Many,
            _ => Self::Dense,
        }
    }
}

/// A stretch of the drive.
#[derive(Debug, Clone, PartialEq)]
pub struct TrailSegment {
    /// 1, 2, 3 … in the order segments open. 0 is "none yet" to a reader.
    pub seq: u32,
    /// The kept points, in order. A segment that joins the previous one starts at its last point.
    pub points: Vec<TrailPoint>,
    /// Distinct networks placed on this segment.
    pub heard_aps: u32,
    /// [`Self::heard_aps`], bucketed.
    pub heat: Heat,
    /// `rx_at` of its first row, in Unix milliseconds.
    pub started_ms: i64,
    /// The latest `rx_at` of the rows drawn on it, in Unix milliseconds.
    pub ended_ms: i64,
    /// Whether the line runs on from the previous segment: false after a break.
    pub joins_previous: bool,
}

/// Where segments break and cut, how points thin, and where heat changes bucket.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrailRules {
    /// A row more than this after the last breaks the line, and so does one more than this before
    /// it, a clock stepped back.
    pub break_after_ms: i64,
    /// A host source's row up to this before the last is late: it counts its network and draws
    /// nothing. A node's row never is.
    pub late_within_ms: i64,
    /// A row more than this from the last breaks the line.
    pub break_beyond_m: f64,
    /// A segment whose path has reached this is cut.
    pub cut_at_m: f64,
    /// A row this long or longer after a segment's first cuts it.
    pub cut_after_ms: i64,
    /// A point closer than this, or than its row's accuracy, to the last kept one is not kept.
    pub thin_below_m: f64,
    /// The lower bounds of [`Heat::Few`], [`Heat::Several`], [`Heat::Many`] and [`Heat::Dense`].
    pub heat: [u32; 4],
}

impl Default for TrailRules {
    fn default() -> Self {
        Self {
            break_after_ms: 10_000,
            late_within_ms: MAX_AGE.as_millis() as i64,
            break_beyond_m: 250.0,
            cut_at_m: 100.0,
            cut_after_ms: 30_000,
            thin_below_m: 5.0,
            heat: [1, 10, 30, 80],
        }
    }
}

/// The heat thresholds, for a legend: the lower bounds of `Few`, `Several`, `Many` and `Dense`.
#[must_use]
pub fn legend(rules: &TrailRules) -> [u32; 4] {
    rules.heat
}

/// The segment still being driven, less its set of addresses, which the builder keeps.
#[derive(Debug, Clone)]
struct Open {
    seq: u32,
    points: Vec<TrailPoint>,
    path_m: f64,
    started_ms: i64,
    ended_ms: i64,
    joins_previous: bool,
}

impl Open {
    /// Keep `point` if it is at least `keep_from_m` from the last kept one, and note the row's
    /// time. The end never moves back, so a row stepped back in time leaves it.
    fn add(&mut self, rx_at: i64, point: TrailPoint, keep_from_m: f64) {
        match self.points.last() {
            None => self.points.push(point),
            Some(&last) => {
                let step = distance_m(last, point);
                if step >= keep_from_m {
                    self.points.push(point);
                    self.path_m += step;
                }
            }
        }
        self.ended_ms = self.ended_ms.max(rx_at);
    }

    fn segment(&self, heard: usize, rules: &TrailRules) -> TrailSegment {
        let heard_aps = u32::try_from(heard).unwrap_or(u32::MAX);
        TrailSegment {
            seq: self.seq,
            points: self.points.clone(),
            heard_aps,
            heat: Heat::of(heard_aps, rules.heat),
            started_ms: self.started_ms,
            ended_ms: self.ended_ms,
            joins_previous: self.joins_previous,
        }
    }
}

/// What a row does to the open segment before it is added.
enum Judgment {
    Continue,
    Cut,
    Break,
}

/// A trail built row by row, as [`read`] feeds it.
#[derive(Debug, Clone)]
pub struct TrailBuilder {
    rules: TrailRules,
    open: Option<Open>,
    /// The open segment's countable addresses.
    heard: HashSet<Mac>,
    closed: Vec<TrailSegment>,
    /// Segments opened so far, the last one's `seq`.
    opened: u32,
    last_id: i64,
    /// The `rx_at` and place of the last positioned Wi-Fi row that was not late, for the gap clock.
    last_fix: Option<(i64, TrailPoint)>,
    distinct: Distinct,
}

impl TrailBuilder {
    /// A trail with no rows read.
    #[must_use]
    pub fn new(rules: TrailRules) -> Self {
        Self {
            rules,
            open: None,
            heard: HashSet::new(),
            closed: Vec::new(),
            opened: 0,
            last_id: 0,
            last_fix: None,
            distinct: Distinct::new(),
        }
    }

    /// The segments closed so far, in order. None of them changes again.
    #[must_use]
    pub fn closed(&self) -> &[TrailSegment] {
        &self.closed
    }

    /// The segment still being driven, as it stands, or `None` before the first positioned row.
    #[must_use]
    pub fn open(&self) -> Option<TrailSegment> {
        self.open.as_ref().map(|open| open.segment(self.heard.len(), &self.rules))
    }

    /// The id of the last row read, skipped or not. 0 before any.
    #[must_use]
    pub fn last_id(&self) -> i64 {
        self.last_id
    }

    /// Roughly how many distinct networks the trail has placed ([`crate::distinct`]).
    #[must_use]
    pub fn total_aps(&self) -> u64 {
        self.distinct.estimate()
    }

    /// Add one positioned Wi-Fi row of `source`'s, its accuracy in meters when known, and `bssid`
    /// when it names an access point.
    fn push(
        &mut self,
        source: SourceId,
        rx_at: i64,
        point: TrailPoint,
        accuracy_m: Option<f64>,
        bssid: Option<Mac>,
    ) {
        if !self.is_late(source, rx_at) {
            self.draw(rx_at, point, accuracy_m);
        }
        if let Some(mac) = bssid {
            self.heard.insert(mac);
            self.distinct.insert(&mac);
        }
    }

    /// Whether a host source's row at `rx_at` was heard before the last one drawn, by no more than
    /// its sighting may be.
    fn is_late(&self, source: SourceId, rx_at: i64) -> bool {
        source != SourceId::FLEET
            && self.last_fix.is_some_and(|(at, _)| {
                (1..=self.rules.late_within_ms).contains(&at.saturating_sub(rx_at))
            })
    }

    /// Run the line on to a row at `point`, breaking or cutting it there as the rules say.
    fn draw(&mut self, rx_at: i64, point: TrailPoint, accuracy_m: Option<f64>) {
        let mut open = match self.open.take() {
            None => self.start(rx_at, None),
            Some(open) => match self.judge(&open, rx_at, point) {
                Judgment::Continue => open,
                Judgment::Cut => {
                    let carried = open.points.last().copied();
                    self.close(&open);
                    self.start(rx_at, carried)
                }
                Judgment::Break => {
                    self.close(&open);
                    self.start(rx_at, None)
                }
            },
        };
        let thin_below_m = self.rules.thin_below_m;
        open.add(rx_at, point, accuracy_m.map_or(thin_below_m, |m| m.max(thin_below_m)));
        self.open = Some(open);
        self.last_fix = Some((rx_at, point));
    }

    fn judge(&self, open: &Open, rx_at: i64, point: TrailPoint) -> Judgment {
        let rules = &self.rules;
        // Both ways: a late row does not get here, so an earlier one follows a clock stepped back.
        let broken = self.last_fix.is_some_and(|(at, last)| {
            rx_at.saturating_sub(at).saturating_abs() > rules.break_after_ms
                || distance_m(last, point) > rules.break_beyond_m
        });
        if broken {
            Judgment::Break
        } else if open.path_m >= rules.cut_at_m
            || rx_at.saturating_sub(open.started_ms) >= rules.cut_after_ms
        {
            Judgment::Cut
        } else {
            Judgment::Continue
        }
    }

    /// Open the next segment at `rx_at`, joining the previous one at `carried` when given.
    fn start(&mut self, rx_at: i64, carried: Option<TrailPoint>) -> Open {
        self.opened += 1;
        Open {
            seq: self.opened,
            points: carried.into_iter().collect(),
            path_m: 0.0,
            started_ms: rx_at,
            ended_ms: rx_at,
            joins_previous: carried.is_some(),
        }
    }

    fn close(&mut self, open: &Open) {
        self.closed.push(open.segment(self.heard.len(), &self.rules));
        self.heard.clear();
    }
}

/// Read the rows past `into.last_id()`, in order, into the trail. Returns how many it read,
/// skipped rows included.
///
/// It reads in batches, each its own statement, prepared and dropped before the next, so the
/// writer's checkpoint can move between batches and nothing holds the WAL between calls.
///
/// # Errors
/// Any SQLite error preparing or stepping the query. Rows read before it stay in the trail.
pub fn read(conn: &Connection, into: &mut TrailBuilder) -> rusqlite::Result<u64> {
    read_in(conn, into, BATCH_ROWS)
}

/// [`read`], `limit` rows per statement, until a batch comes back short.
fn read_in(conn: &Connection, into: &mut TrailBuilder, limit: u32) -> rusqlite::Result<u64> {
    let mut total = 0;
    loop {
        let batch = read_batch(conn, into, limit)?;
        total += batch;
        if batch < u64::from(limit) {
            return Ok(total);
        }
    }
}

/// Up to `limit` rows past `into.last_id()`, in one statement dropped on return.
fn read_batch(conn: &Connection, into: &mut TrailBuilder, limit: u32) -> rusqlite::Result<u64> {
    let mut stmt = conn.prepare(SELECT_ROWS)?;
    let mut rows = stmt.query(params![into.last_id, limit])?;
    let mut read = 0;
    while let Some(row) = rows.next()? {
        read += 1;
        into.last_id = row.get(0)?;
        let kind = row.get_ref(3)?.as_str().ok().and_then(parse_kind);
        let (Some(RecordKind::Wifi), Some(lat), Some(lon)) = (kind, row.get(4)?, row.get(5)?)
        else {
            continue;
        };
        let rx_at = row.get(1)?;
        // A blob of the wrong length names no access point either.
        let bssid = row
            .get_ref(2)?
            .as_blob()
            .ok()
            .and_then(|blob| Mac::try_from(blob).ok())
            .filter(names_access_point);
        into.push(SourceId(row.get(7)?), rx_at, TrailPoint { lat, lon }, row.get(6)?, bssid);
    }
    Ok(read)
}

/// Meters between two points, by the equirectangular approximation: close enough at a trail's
/// lengths, where a segment spans meters to a few hundred.
pub(crate) fn distance_m(a: TrailPoint, b: TrailPoint) -> f64 {
    let mean_lat = ((a.lat + b.lat) / 2.0).to_radians();
    // The short way round, so a step across the antimeridian is short too.
    let dlon = (b.lon - a.lon + 540.0).rem_euclid(360.0) - 180.0;
    let x = dlon.to_radians() * mean_lat.cos();
    let y = (b.lat - a.lat).to_radians();
    EARTH_RADIUS_M * x.hypot(y)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Degrees of latitude in one meter.
    const DEG_PER_M: f64 = 1.0 / (EARTH_RADIUS_M * std::f64::consts::PI / 180.0);

    fn at(lat: f64, lon: f64) -> TrailPoint {
        TrailPoint { lat, lon }
    }

    fn near(actual: f64, expected: f64, tolerance: f64) -> bool {
        (actual - expected).abs() <= tolerance
    }

    #[test]
    fn distance_is_zero_when_points_are_equal() {
        assert!(distance_m(at(12.5, -40.25), at(12.5, -40.25)).abs() < f64::EPSILON);
    }

    #[test]
    fn distance_measures_meters_when_moving_north() {
        let d = distance_m(at(0.0, 0.0), at(100.0 * DEG_PER_M, 0.0));
        assert!(near(d, 100.0, 1e-6), "{d}");
    }

    #[test]
    fn distance_shrinks_east_west_when_far_from_equator() {
        // At 60° a degree of longitude is half one at the equator.
        let equator = distance_m(at(0.0, 0.0), at(0.0, 0.001));
        let sixty = distance_m(at(60.0, 0.0), at(60.0, 0.001));
        assert!(near(sixty, equator / 2.0, 1e-6), "{sixty} against {equator}");
    }

    #[test]
    fn distance_goes_the_short_way_when_crossing_the_antimeridian() {
        let d = distance_m(at(0.0, 179.9995), at(0.0, -179.9995));
        assert!(near(d, 111.19, 0.01), "{d}");
    }

    #[test]
    fn trail_keeps_one_point_when_steps_are_under_thinning() {
        let mut trail = TrailBuilder::new(TrailRules::default());
        for n in 0..10 {
            trail.push(SourceId::FLEET, n * 100, at(n as f64 * 0.4 * DEG_PER_M, 0.0), None, None);
        }
        // Each step is 0.4 m from the kept point, so the first point stands until 5 m.
        let open = trail.open().expect("an open segment");
        assert_eq!(open.points.len(), 1);
    }

    #[test]
    fn trail_keeps_a_point_when_it_reaches_thinning_distance() {
        let mut trail = TrailBuilder::new(TrailRules::default());
        trail.push(SourceId::FLEET, 0, at(0.0, 0.0), None, None);
        trail.push(SourceId::FLEET, 100, at(4.0 * DEG_PER_M, 0.0), None, None);
        trail.push(SourceId::FLEET, 200, at(5.5 * DEG_PER_M, 0.0), None, None);
        trail.push(SourceId::FLEET, 300, at(8.0 * DEG_PER_M, 0.0), None, None);
        let open = trail.open().expect("an open segment");
        // 4 m is dropped, 5.5 m kept, and 8 m is 2.5 m from it, dropped.
        assert_eq!(open.points, vec![at(0.0, 0.0), at(5.5 * DEG_PER_M, 0.0)]);
    }

    #[test]
    fn trail_reads_every_row_when_the_capture_spans_several_batches() {
        use std::time::Duration;

        use wartui_proto::bus::{Security, Slot};

        use crate::position::{Fix, PositionSource};
        use crate::record::{Observation, Origin, Record};
        use crate::store::{CaptureInfo, Store, StoreConfig, open_readonly};

        const EPOCH_MS: i64 = 1_777_642_477_000;
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("wartui.db");
        let mut config = StoreConfig::new(&path);
        config.batch_rows = 8;
        config.batch_interval = Duration::from_millis(10);
        let info = CaptureInfo { notes: None, simulated: false, link: None, recover_deaf: false };
        let store = Store::create(&config, &info, EPOCH_MS).expect("creating the store");
        // A drive north at 10 m a second, each row its own network.
        let records = (0u8..10)
            .map(|i| {
                let at_ms = EPOCH_MS + i64::from(i) * 1000;
                Record::Observation(Observation {
                    rx_at_ms: at_ms,
                    origin: Origin::Node(Slot::new(0, 0).expect("a slot")),
                    bssid: [0x02, 0, 0, 0, 0, i],
                    ssid: b"example".to_vec(),
                    security: Security::Wpa2Psk,
                    channel: 6,
                    freq_mhz: Some(2437),
                    rssi: -60,
                    kind: RecordKind::Wifi,
                    rcoi: None,
                    mfgr_id: None,
                    fix: Fix {
                        lat: Some(f64::from(i) * 10.0 * DEG_PER_M),
                        lon: Some(0.0),
                        alt: None,
                        accuracy: Some(3.0),
                        source: PositionSource::Gps,
                        at_ms: Some(at_ms),
                    },
                    raw_body: Some(b"raw".to_vec()),
                })
            })
            .collect();
        assert_eq!(store.submit(records), 0, "nothing should have been dropped");
        store.close();
        let conn = open_readonly(&path).expect("reopening read-only");

        let mut whole = TrailBuilder::new(TrailRules::default());
        assert_eq!(read(&conn, &mut whole).expect("one batch"), 10);
        // Batches of 3 end short; batches of 5 end on an empty one.
        for limit in [3, 5] {
            let mut batched = TrailBuilder::new(TrailRules::default());
            assert_eq!(read_in(&conn, &mut batched, limit).expect("batches"), 10, "{limit}");
            assert_eq!(batched.last_id(), 10, "{limit}");
            assert_eq!(batched.closed(), whole.closed(), "{limit}");
            assert_eq!(batched.open(), whole.open(), "{limit}");
            assert_eq!(batched.total_aps(), 10, "{limit}");
        }
    }
}
