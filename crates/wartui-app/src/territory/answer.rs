//! The site's answer, read as it arrives and handed to the import one cell at a time.
//!
//! The keys come in no fixed order: a narrowed answer puts `cells` after `grid_through`. So each
//! key is handled where it falls, cells and gangs straight into the import, and what decides
//! whether the answer stands (`ok`, the grid, `zoom_skipped_cells`) is checked once the document
//! has parsed. Keys this build does not read are skipped unparsed. A failure the visitors find is
//! kept beside the parse, which serde can carry only as text, so the caller gets it typed.

use std::cell::Cell as Slot;
use std::fmt;
use std::io::{self, BufReader, Read};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Deserialize;
use serde::de::{self, DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use wartui_core::territory::{Cell, Color, Gang, Grid, Import, Region, Territories, micro_degrees};

use super::{AnswerError, FetchError};
use crate::http::SiteError;

/// What an import stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Imported {
    pub cells: u32,
    pub skipped: u32,
    /// The decoded body's bytes, as the parse read them.
    pub decoded: u64,
}

/// Why the reader stopped the parse.
#[derive(Debug)]
enum Stop {
    Canceled,
    TooLarge,
    /// The body's own reader failed, with its reason.
    Transport(String),
}

/// Read the answer from `body` into `region` of `into`, stamped `now`, and commit it. Nothing is
/// committed on any error, or once `cancel` is set, and the region keeps what it held.
pub(super) fn import(
    body: impl Read,
    region: Region,
    into: &mut Territories,
    now: i64,
    cancel: &AtomicBool,
    max_decoded: u64,
) -> Result<Imported, FetchError> {
    let stop = Slot::new(None);
    let read = Slot::new(0);
    let guard = Guard { inner: body, cancel, left: max_decoded, read: &read, stop: &stop };
    let mut answer = Answer::new(into.import(region)?);
    let mut de = serde_json::Deserializer::from_reader(BufReader::new(guard));
    let parsed = AnswerSeed(&mut answer).deserialize(&mut de).and_then(|()| de.end());

    if let Some(stop) = stop.take() {
        return Err(match stop {
            Stop::Canceled => FetchError::Canceled,
            Stop::TooLarge => AnswerError::TooLarge.into(),
            Stop::Transport(error) => SiteError::Unread { error }.into(),
        });
    }
    if let Some(failed) = answer.failed.take() {
        return Err(failed);
    }
    if let Err(error) = parsed {
        let (line, column) = (error.line(), error.column());
        return Err(match error.classify() {
            serde_json::error::Category::Eof => AnswerError::Truncated { line, column },
            _ => AnswerError::Malformed { line, column },
        }
        .into());
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(FetchError::Canceled);
    }

    let Answer { import, ok, reason, zoom_skipped, cells, grid_lat, grid_lng, through, .. } =
        answer;
    if ok == Some(false) {
        let reason = reason.unwrap_or_else(|| "the answer says it is not ok".to_owned());
        return Err(SiteError::Refused { reason }.into());
    }
    if zoom_skipped {
        return Err(AnswerError::ZoomSkipped.into());
    }
    let Some((stored, skipped)) = cells else {
        return Err(AnswerError::Missing("cells").into());
    };
    let lat_step = grid_lat.ok_or(AnswerError::Missing("grid_lat"))?;
    let lng_step = grid_lng.ok_or(AnswerError::Missing("grid_lng"))?;
    let through = through.ok_or(AnswerError::Missing("grid_through"))?;
    let step = |degrees: f64| micro_degrees(degrees).ok_or(AnswerError::BadCoordinate);
    let grid =
        Grid { through, fetched_at: now, lat_step: step(lat_step)?, lng_step: step(lng_step)? };
    import.finish(&grid)?;
    Ok(Imported { cells: stored, skipped, decoded: read.get() })
}

/// The body's reader, stopping the parse when `cancel` is set or past `left` decoded bytes, and
/// counting the bytes it passes in `read`.
struct Guard<'a, R> {
    inner: R,
    cancel: &'a AtomicBool,
    /// The bytes still allowed.
    left: u64,
    /// The bytes passed to the parse.
    read: &'a Slot<u64>,
    stop: &'a Slot<Option<Stop>>,
}

impl<R: Read> Read for Guard<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let halt = |stop: Stop| {
            self.stop.set(Some(stop));
            Err(io::Error::other("the territory answer was stopped"))
        };
        if self.cancel.load(Ordering::Relaxed) {
            return halt(Stop::Canceled);
        }
        let n = match self.inner.read(buf) {
            Ok(n) => n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => return Err(error),
            Err(error) => return halt(Stop::Transport(error.to_string())),
        };
        // `n` is at most the buffer's length.
        match self.left.checked_sub(n as u64) {
            Some(left) => {
                self.left = left;
                self.read.set(self.read.get() + n as u64);
                Ok(n)
            }
            None => halt(Stop::TooLarge),
        }
    }
}

/// The answer being read: the import, and what is checked once it has parsed.
struct Answer<'t> {
    import: Import<'t>,
    /// A failure a visitor found, which the parse error stands for.
    failed: Option<FetchError>,
    ok: Option<bool>,
    /// The answer's `error`, else its `message`.
    reason: Option<String>,
    message: Option<String>,
    zoom_skipped: bool,
    /// The cells stored and skipped, once `cells` has been read.
    cells: Option<(u32, u32)>,
    grid_lat: Option<f64>,
    grid_lng: Option<f64>,
    through: Option<String>,
}

impl<'t> Answer<'t> {
    fn new(import: Import<'t>) -> Self {
        Self {
            import,
            failed: None,
            ok: None,
            reason: None,
            message: None,
            zoom_skipped: false,
            cells: None,
            grid_lat: None,
            grid_lng: None,
            through: None,
        }
    }

    /// Keep `failed` and return the error that ends the parse.
    fn fail<E: de::Error>(&mut self, failed: FetchError) -> E {
        self.failed = Some(failed);
        E::custom("the territory answer was refused")
    }

    /// Store a cell, or count it skipped. A cell off the globe is skipped: no region owns it, and
    /// the site lists the cells that only touch a box's edges, which at a pole or the antimeridian
    /// lie off it. Refusing one would leave a region on the globe's edge unfetchable.
    fn cell(&mut self, raw: &RawCell) -> Result<(), FetchError> {
        let lat = (raw.lat.abs() <= 90.0).then(|| micro_degrees(raw.lat)).flatten();
        let (Some(lat), Some(lng)) = (lat, micro_degrees(raw.lng)) else {
            self.count(false);
            return Ok(());
        };
        let cell = Cell {
            lat,
            lng,
            gang: raw.gang_id,
            count: raw.count.unwrap_or(0),
            users: raw.users.unwrap_or(0),
            user_id: raw.user_id.unwrap_or(0),
            relay: raw.relay.unwrap_or(0),
            towers: raw.towers.unwrap_or(0),
        };
        let stored = self.import.cell(&cell)?;
        self.count(stored);
        Ok(())
    }

    /// Count a cell stored, or skipped.
    fn count(&mut self, stored: bool) {
        let (cells, skipped) = self.cells.get_or_insert((0, 0));
        let count = if stored { cells } else { skipped };
        *count = count.saturating_add(1);
    }

    /// Store a gang.
    fn gang(&mut self, id: u32, raw: RawGang) -> Result<(), FetchError> {
        let color = Color::from_hex(&raw.color).ok_or(AnswerError::BadColor)?;
        self.import.gang(&Gang { id, name: raw.name, color, logo: raw.logo })?;
        Ok(())
    }
}

/// A cell as the site writes it. Unknown keys are skipped, and a missing or `null` count is 0.
#[derive(Deserialize)]
struct RawCell {
    lat: f64,
    lng: f64,
    gang_id: u32,
    #[serde(default)]
    count: Option<u32>,
    #[serde(default)]
    users: Option<u32>,
    #[serde(default)]
    user_id: Option<u32>,
    #[serde(default)]
    relay: Option<u32>,
    #[serde(default)]
    towers: Option<u32>,
}

/// A gang as the site writes it. Unknown keys are skipped.
#[derive(Deserialize)]
struct RawGang {
    name: String,
    color: String,
    #[serde(default)]
    logo: Option<String>,
}

/// The top-level keys read.
enum Key {
    Ok,
    Error,
    Message,
    Cells,
    Gangs,
    GridLat,
    GridLng,
    GridThrough,
    ZoomSkippedCells,
    Other,
}

impl Key {
    fn of(name: &str) -> Self {
        match name {
            "ok" => Self::Ok,
            "error" => Self::Error,
            "message" => Self::Message,
            "cells" => Self::Cells,
            "gangs" => Self::Gangs,
            "grid_lat" => Self::GridLat,
            "grid_lng" => Self::GridLng,
            "grid_through" => Self::GridThrough,
            "zoom_skipped_cells" => Self::ZoomSkippedCells,
            _ => Self::Other,
        }
    }
}

/// A map key, read as text and named by `0`, so no key is copied.
struct KeySeed<K>(fn(&str) -> K);

impl<'de, K> DeserializeSeed<'de> for KeySeed<K> {
    type Value = K;

    fn deserialize<D: de::Deserializer<'de>>(self, de: D) -> Result<K, D::Error> {
        de.deserialize_str(self)
    }
}

impl<K> Visitor<'_> for KeySeed<K> {
    type Value = K;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a key")
    }

    fn visit_str<E: de::Error>(self, v: &str) -> Result<K, E> {
        Ok((self.0)(v))
    }
}

/// The whole answer: an object.
struct AnswerSeed<'a, 't>(&'a mut Answer<'t>);

impl<'de> DeserializeSeed<'de> for AnswerSeed<'_, '_> {
    type Value = ();

    fn deserialize<D: de::Deserializer<'de>>(self, de: D) -> Result<(), D::Error> {
        de.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for AnswerSeed<'_, '_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the territory answer")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let answer = self.0;
        while let Some(key) = map.next_key_seed(KeySeed(Key::of))? {
            match key {
                Key::Ok => answer.ok = map.next_value_seed(Lenient::BOOL)?.flag(),
                Key::Error => answer.reason = map.next_value_seed(Lenient::TEXT)?.text(),
                Key::Message => answer.message = map.next_value_seed(Lenient::TEXT)?.text(),
                Key::Cells => {
                    answer.cells.get_or_insert((0, 0));
                    map.next_value_seed(CellsSeed(&mut *answer))?;
                }
                Key::Gangs => map.next_value_seed(GangsSeed(&mut *answer))?,
                Key::GridLat => answer.grid_lat = Some(map.next_value()?),
                Key::GridLng => answer.grid_lng = Some(map.next_value()?),
                Key::GridThrough => answer.through = Some(map.next_value()?),
                Key::ZoomSkippedCells => {
                    answer.zoom_skipped = map.next_value_seed(Lenient::BOOL)?.flag() == Some(true);
                }
                Key::Other => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        if answer.reason.is_none() {
            answer.reason = answer.message.take();
        }
        Ok(())
    }
}

/// A top-level value read leniently: a bool, or a string when `text` asks for one. Any other
/// value is drained unparsed, so an outsized one never grows in memory, and is treated as absent.
struct Lenient {
    text: bool,
}

impl Lenient {
    const BOOL: Self = Self { text: false };
    const TEXT: Self = Self { text: true };
}

/// What [`Lenient`] read.
enum Scalar {
    Bool(bool),
    Text(String),
    Other,
}

impl Scalar {
    fn flag(self) -> Option<bool> {
        match self {
            Self::Bool(flag) => Some(flag),
            _ => None,
        }
    }

    fn text(self) -> Option<String> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }
}

impl<'de> DeserializeSeed<'de> for Lenient {
    type Value = Scalar;

    fn deserialize<D: de::Deserializer<'de>>(self, de: D) -> Result<Scalar, D::Error> {
        de.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Lenient {
    type Value = Scalar;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any value")
    }

    fn visit_bool<E: de::Error>(self, v: bool) -> Result<Scalar, E> {
        Ok(Scalar::Bool(v))
    }

    fn visit_str<E: de::Error>(self, v: &str) -> Result<Scalar, E> {
        Ok(if self.text { Scalar::Text(v.to_owned()) } else { Scalar::Other })
    }

    fn visit_i64<E: de::Error>(self, _: i64) -> Result<Scalar, E> {
        Ok(Scalar::Other)
    }

    fn visit_u64<E: de::Error>(self, _: u64) -> Result<Scalar, E> {
        Ok(Scalar::Other)
    }

    fn visit_f64<E: de::Error>(self, _: f64) -> Result<Scalar, E> {
        Ok(Scalar::Other)
    }

    fn visit_unit<E: de::Error>(self) -> Result<Scalar, E> {
        Ok(Scalar::Other)
    }

    fn visit_none<E: de::Error>(self) -> Result<Scalar, E> {
        Ok(Scalar::Other)
    }

    fn visit_some<D: de::Deserializer<'de>>(self, de: D) -> Result<Scalar, D::Error> {
        self.deserialize(de)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Scalar, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(Scalar::Other)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Scalar, A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(Scalar::Other)
    }
}

/// The `cells` array, each cell imported as it is parsed.
struct CellsSeed<'a, 't>(&'a mut Answer<'t>);

impl<'de> DeserializeSeed<'de> for CellsSeed<'_, '_> {
    type Value = ();

    fn deserialize<D: de::Deserializer<'de>>(self, de: D) -> Result<(), D::Error> {
        de.deserialize_seq(self)
    }
}

impl<'de> Visitor<'de> for CellsSeed<'_, '_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an array of cells")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        while let Some(raw) = seq.next_element::<RawCell>()? {
            if let Err(failed) = self.0.cell(&raw) {
                return Err(self.0.fail(failed));
            }
        }
        Ok(())
    }
}

/// The `gangs` object, keyed by each gang's id as text, each gang imported as it is parsed.
struct GangsSeed<'a, 't>(&'a mut Answer<'t>);

impl<'de> DeserializeSeed<'de> for GangsSeed<'_, '_> {
    type Value = ();

    fn deserialize<D: de::Deserializer<'de>>(self, de: D) -> Result<(), D::Error> {
        de.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for GangsSeed<'_, '_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an object of gangs")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while let Some(id) = map.next_key_seed(KeySeed(|key| key.parse::<u32>().ok()))? {
            let Some(id) = id else {
                return Err(de::Error::custom("a gang's id is not a number"));
            };
            let raw: RawGang = map.next_value()?;
            if let Err(failed) = self.0.gang(id, raw) {
                return Err(self.0.fail(failed));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::io::{self, Read};
    use std::sync::atomic::{AtomicBool, Ordering};

    use wartui_core::territory::{Bounds, CellsIn, Reader, Region, Territories};

    use super::{AnswerError, FetchError, import};

    const ANSWER: &str = r##"{"ok":true,"grid_lat":0.02,"grid_lng":0.02,
        "grid_through":"2026-01-01 00:00:00",
        "gangs":{"7":{"name":"Synthetic","color":"#123456"}},
        "cells":[{"lat":0.5,"lng":-30.5,"gang_id":7},{"lat":0.52,"lng":-30.5,"gang_id":7}]}"##;

    fn region() -> Region {
        Region::new(0, -31, 1, -30).unwrap()
    }

    /// A database at `dir` holding [`ANSWER`] in [`region`].
    fn seeded(dir: &std::path::Path) -> Territories {
        let mut territories = Territories::open(&dir.join("territories.db")).unwrap();
        let cancel = AtomicBool::new(false);
        import(ANSWER.as_bytes(), region(), &mut territories, 100, &cancel, 1 << 20).unwrap();
        territories
    }

    /// The cells the database at `dir` holds in [`region`].
    fn held(dir: &std::path::Path) -> usize {
        let reader = Reader::open(&dir.join("territories.db")).unwrap();
        let bounds = Bounds::from_degrees(0.0, -31.0, 0.99, -30.01).unwrap();
        match reader.cells_in(bounds, 1000, false).unwrap() {
            CellsIn::View(view) => view.runs.len(),
            other => panic!("{other:?}"),
        }
    }

    /// A reader of `bytes` in `chunk`-byte reads that sets `cancel` after its first.
    struct CancelAfterFirst<'a> {
        bytes: &'a [u8],
        cancel: &'a AtomicBool,
    }

    impl Read for CancelAfterFirst<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = self.bytes.len().min(buf.len()).min(16);
            buf[..n].copy_from_slice(&self.bytes[..n]);
            self.bytes = &self.bytes[n..];
            self.cancel.store(true, Ordering::Relaxed);
            Ok(n)
        }
    }

    #[test]
    fn territory_answer_rolls_back_when_canceled_mid_body() {
        let dir = tempfile::tempdir().unwrap();
        let mut territories = seeded(dir.path());
        let cancel = AtomicBool::new(false);
        // Three cells, so a commit would show.
        let body =
            ANSWER.replace(r#""cells":["#, r#""cells":[{"lat":0.54,"lng":-30.5,"gang_id":7},"#);
        let reader = CancelAfterFirst { bytes: body.as_bytes(), cancel: &cancel };
        let error = import(reader, region(), &mut territories, 200, &cancel, 1 << 20).unwrap_err();
        assert!(matches!(error, FetchError::Canceled), "{error:?}");
        assert_eq!(held(dir.path()), 2);
    }

    #[test]
    fn territory_answer_fails_too_large_when_past_decoded_cap() {
        let dir = tempfile::tempdir().unwrap();
        let mut territories = seeded(dir.path());
        let cancel = AtomicBool::new(false);
        let cap = 64;
        let error =
            import(ANSWER.as_bytes(), region(), &mut territories, 200, &cancel, cap).unwrap_err();
        assert!(matches!(error, FetchError::Answer(AnswerError::TooLarge)), "{error:?}");
        assert_eq!(held(dir.path()), 2);
    }

    #[test]
    fn territory_answer_imports_when_body_exactly_at_decoded_cap() {
        let dir = tempfile::tempdir().unwrap();
        let mut territories = Territories::open(&dir.path().join("territories.db")).unwrap();
        let cancel = AtomicBool::new(false);
        let cap = ANSWER.len() as u64;
        let imported =
            import(ANSWER.as_bytes(), region(), &mut territories, 200, &cancel, cap).unwrap();
        assert_eq!((imported.cells, imported.skipped, imported.decoded), (2, 0, cap));
    }

    #[test]
    fn territory_answer_reports_unread_when_body_reader_fails() {
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::new(io::ErrorKind::ConnectionReset, "reset"))
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let mut territories = seeded(dir.path());
        let cancel = AtomicBool::new(false);
        let error = import(Broken, region(), &mut territories, 200, &cancel, 1 << 20).unwrap_err();
        assert!(
            matches!(&error, FetchError::Site(crate::http::SiteError::Unread { error }) if error == "reset"),
            "{error:?}"
        );
        assert_eq!(held(dir.path()), 2);
    }
}
