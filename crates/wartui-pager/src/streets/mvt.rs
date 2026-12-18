//! A Mapbox Vector Tile, read by hand: protobuf's varints, tags and length-delimited fields, and
//! MVT's layers, string values and geometry commands, nothing else.
//!
//! **No crate**: a protobuf crate brings a code generator or a runtime the Pager's map needs a
//! sliver of, and the MVT crates bring geometry types and float maths besides. This reads only the
//! fields the map draws and skips the rest by wire type, so an unknown field costs nothing.
//!
//! **Nothing is copied that the map does not keep.** A layer's features stay as slices of the tile
//! until one is asked for, and a feature's tags and geometry are read from their packed bytes as
//! they are walked, so a layer the map skips is never decoded.
//!
//! **A keep checks a tile, it does not decode it** ([`check`]). A keep only needs to know a body is
//! a tile, such as to refuse a captive portal's page, and decoding projects every shape: on the
//! Pager that is 28 ms a tile, where walking each layer and each feature's header is under 2 ms.
//! A body that passes and then does not decode, its geometry broken, is caught as the map reads it:
//! that copy falls through to the next (`super::read`).

use std::io::Read as _;

/// MVT's default extent: a tile's side in its own units.
const DEFAULT_EXTENT: u32 = 4096;

/// The most a tile may inflate to: past it the body is refused rather than held.
const MAX_INFLATED: u64 = 16 * 1024 * 1024;

/// Why a tile does not read. Each says what is wrong in this module's words alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The gzip stream does not inflate.
    Gzip,
    /// It inflates past [`MAX_INFLATED`].
    TooLarge,
    /// A field runs past the end of its message.
    Truncated,
    /// A varint runs past ten bytes.
    LongVarint,
    /// A wire type protobuf does not have.
    WireType,
    /// A layer's name is not UTF-8.
    Name,
    /// A geometry command is not MoveTo, LineTo or ClosePath, or runs short of its parameters.
    Geometry,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Gzip => "the gzip stream does not inflate",
            Self::TooLarge => "the tile inflates past its limit",
            Self::Truncated => "a field runs past its message",
            Self::LongVarint => "a varint runs past ten bytes",
            Self::WireType => "an unknown wire type",
            Self::Name => "a layer name is not UTF-8",
            Self::Geometry => "a geometry command does not read",
        })
    }
}

impl std::error::Error for Error {}

/// `bytes` as a tile's protobuf: inflated when they carry gzip's magic, as they are otherwise.
///
/// # Errors
/// [`Error::Gzip`] when a gzip stream does not inflate, [`Error::TooLarge`] past the limit.
pub fn inflate(bytes: &[u8]) -> Result<std::borrow::Cow<'_, [u8]>, Error> {
    if !is_gzip(bytes) {
        return Ok(std::borrow::Cow::Borrowed(bytes));
    }
    let mut body = Vec::new();
    flate2::read::MultiGzDecoder::new(bytes)
        .take(MAX_INFLATED + 1)
        .read_to_end(&mut body)
        .map_err(|_| Error::Gzip)?;
    if body.len() as u64 > MAX_INFLATED {
        return Err(Error::TooLarge);
    }
    Ok(std::borrow::Cow::Owned(body))
}

/// Whether `bytes` start with gzip's magic.
#[must_use]
pub fn is_gzip(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x1F, 0x8B])
}

/// A protobuf message being read: varints, tags and length-delimited fields.
#[derive(Clone)]
pub struct Pb<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Pb<'a> {
    /// A reader over `buf`.
    #[must_use]
    pub const fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    /// Whether every byte is read.
    #[must_use]
    pub const fn done(&self) -> bool {
        self.pos >= self.buf.len()
    }

    /// The next varint.
    ///
    /// # Errors
    /// [`Error::Truncated`] past the end, [`Error::LongVarint`] past ten bytes.
    pub fn varint(&mut self) -> Result<u64, Error> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = *self.buf.get(self.pos).ok_or(Error::Truncated)?;
            self.pos += 1;
            value |= u64::from(byte & 0x7F) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(Error::LongVarint)
    }

    /// The next field's number and wire type, or `None` at the end.
    ///
    /// # Errors
    /// As [`Self::varint`].
    pub fn field(&mut self) -> Result<Option<(u64, u8)>, Error> {
        if self.done() {
            return Ok(None);
        }
        let key = self.varint()?;
        Ok(Some((key >> 3, (key & 7) as u8)))
    }

    /// A length-delimited field's bytes.
    ///
    /// # Errors
    /// [`Error::Truncated`] when they run past the end.
    pub fn bytes(&mut self) -> Result<&'a [u8], Error> {
        let len = usize::try_from(self.varint()?).map_err(|_| Error::Truncated)?;
        let end = self.pos.checked_add(len).filter(|&end| end <= self.buf.len());
        let end = end.ok_or(Error::Truncated)?;
        let bytes = &self.buf[self.pos..end];
        self.pos = end;
        Ok(bytes)
    }

    /// Skip a field of wire type `wire`.
    ///
    /// # Errors
    /// [`Error::WireType`] for a group or an unknown type, [`Error::Truncated`] past the end.
    pub fn skip(&mut self, wire: u8) -> Result<(), Error> {
        match wire {
            0 => self.varint().map(drop),
            1 => self.advance(8),
            2 => self.bytes().map(drop),
            5 => self.advance(4),
            _ => Err(Error::WireType),
        }
    }

    fn advance(&mut self, n: usize) -> Result<(), Error> {
        self.pos =
            self.pos.checked_add(n).filter(|&end| end <= self.buf.len()).ok_or(Error::Truncated)?;
        Ok(())
    }
}

/// A feature's geometry type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Geom {
    /// Unset, or a type MVT does not have.
    Unknown,
    /// Points.
    Point,
    /// Lines.
    Line,
    /// Polygons: rings, each exterior followed by its holes.
    Polygon,
}

/// A layer of a tile, its features still unread.
pub struct Layer<'a> {
    /// Its name, such as `transportation`.
    pub name: &'a str,
    /// Its side in its own units.
    pub extent: u32,
    keys: Vec<&'a str>,
    /// Each value's string, or `None` for a value of another type.
    values: Vec<Option<&'a str>>,
    features: Vec<&'a [u8]>,
}

/// Whether `bytes` read as a tile, inflated when they carry gzip's magic: every layer and every
/// feature's header walked, no geometry projected.
///
/// # Errors
/// As [`inflate`] and [`layers`], and as a feature's read.
pub fn check(bytes: &[u8]) -> Result<(), Error> {
    let body = inflate(bytes)?;
    for layer in layers(&body)? {
        for feature in layer.features() {
            feature?;
        }
    }
    Ok(())
}

/// The layers of the tile `body`, already inflated ([`inflate`]).
///
/// # Errors
/// As [`Pb`]'s reads, and [`Error::Name`] for a name that is not UTF-8.
pub fn layers(body: &[u8]) -> Result<Vec<Layer<'_>>, Error> {
    let mut tile = Pb::new(body);
    let mut layers = Vec::new();
    while let Some((field, wire)) = tile.field()? {
        if (field, wire) == (3, 2) {
            layers.push(Layer::read(tile.bytes()?)?);
        } else {
            tile.skip(wire)?;
        }
    }
    Ok(layers)
}

impl<'a> Layer<'a> {
    fn read(buf: &'a [u8]) -> Result<Self, Error> {
        let mut pb = Pb::new(buf);
        let mut layer = Layer {
            name: "",
            extent: DEFAULT_EXTENT,
            keys: Vec::new(),
            values: Vec::new(),
            features: Vec::new(),
        };
        while let Some((field, wire)) = pb.field()? {
            match (field, wire) {
                (1, 2) => layer.name = std::str::from_utf8(pb.bytes()?).map_err(|_| Error::Name)?,
                (2, 2) => layer.features.push(pb.bytes()?),
                // A key that is not UTF-8 matches no key the map asks for.
                (3, 2) => layer.keys.push(std::str::from_utf8(pb.bytes()?).unwrap_or("")),
                (4, 2) => layer.values.push(string_value(pb.bytes()?)?),
                (5, 0) => layer.extent = u32::try_from(pb.varint()?).unwrap_or(DEFAULT_EXTENT),
                _ => pb.skip(wire)?,
            }
        }
        if layer.extent == 0 {
            layer.extent = DEFAULT_EXTENT;
        }
        Ok(layer)
    }

    /// How many features it holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.features.len()
    }

    /// Whether it holds no feature.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.features.is_empty()
    }

    /// Each feature, read as it is reached.
    pub fn features(&self) -> impl Iterator<Item = Result<Feature<'a, '_>, Error>> {
        self.features.iter().map(|&buf| Feature::read(buf, self))
    }
}

/// A `Value`'s `string_value`, or `None` for any other type.
fn string_value(buf: &[u8]) -> Result<Option<&str>, Error> {
    let mut pb = Pb::new(buf);
    let mut text = None;
    while let Some((field, wire)) = pb.field()? {
        if (field, wire) == (1, 2) {
            text = std::str::from_utf8(pb.bytes()?).ok();
        } else {
            pb.skip(wire)?;
        }
    }
    Ok(text)
}

/// A feature of a layer: its type, and its tags and geometry still packed.
pub struct Feature<'a, 'l> {
    layer: &'l Layer<'a>,
    /// Its geometry's type.
    pub geom: Geom,
    tags: &'a [u8],
    geometry: &'a [u8],
}

impl<'a, 'l> Feature<'a, 'l> {
    fn read(buf: &'a [u8], layer: &'l Layer<'a>) -> Result<Self, Error> {
        let mut pb = Pb::new(buf);
        let mut feature = Feature { layer, geom: Geom::Unknown, tags: &[], geometry: &[] };
        while let Some((field, wire)) = pb.field()? {
            match (field, wire) {
                (2, 2) => feature.tags = pb.bytes()?,
                (3, 0) => {
                    feature.geom = match pb.varint()? {
                        1 => Geom::Point,
                        2 => Geom::Line,
                        3 => Geom::Polygon,
                        _ => Geom::Unknown,
                    };
                }
                (4, 2) => feature.geometry = pb.bytes()?,
                _ => pb.skip(wire)?,
            }
        }
        Ok(feature)
    }

    /// The string value of tag `key`, or `None` when it has none or its value is no string.
    ///
    /// # Errors
    /// As [`Pb::varint`], for the packed tags.
    pub fn tag(&self, key: &str) -> Result<Option<&'a str>, Error> {
        let mut tags = Pb::new(self.tags);
        while !tags.done() {
            let k = tags.varint()?;
            let v = tags.varint()?;
            let named = usize::try_from(k).ok().and_then(|k| self.layer.keys.get(k));
            if named == Some(&key) {
                let value = usize::try_from(v).ok().and_then(|v| self.layer.values.get(v));
                return Ok(value.copied().flatten());
            }
        }
        Ok(None)
    }

    /// Its geometry, as parts in the layer's units: a line or a ring each, a ring closed on its
    /// first point.
    ///
    /// # Errors
    /// [`Error::Geometry`] for an unknown command or one short of its parameters, and as
    /// [`Pb::varint`].
    pub fn parts(&self) -> Result<Vec<Vec<(i32, i32)>>, Error> {
        geometry(self.geometry)
    }
}

/// MVT geometry commands, packed, as parts: a line or a ring each, a ring closed on its first
/// point.
///
/// # Errors
/// As [`Feature::parts`].
pub fn geometry(packed: &[u8]) -> Result<Vec<Vec<(i32, i32)>>, Error> {
    let zigzag = |n: u64| ((n >> 1) as i64 ^ -((n & 1) as i64)) as i32;
    let mut commands = Pb::new(packed);
    let mut parts: Vec<Vec<(i32, i32)>> = Vec::new();
    let (mut x, mut y) = (0i32, 0i32);
    while !commands.done() {
        let command = commands.varint()?;
        let (id, count) = (command & 7, command >> 3);
        match id {
            1 | 2 => {
                for _ in 0..count {
                    let dx = zigzag(commands.varint().map_err(|_| Error::Geometry)?);
                    let dy = zigzag(commands.varint().map_err(|_| Error::Geometry)?);
                    x = x.wrapping_add(dx);
                    y = y.wrapping_add(dy);
                    // Each MoveTo starts a part: a line, a ring, or a point of several.
                    if id == 1 {
                        parts.push(Vec::new());
                    }
                    parts.last_mut().ok_or(Error::Geometry)?.push((x, y));
                }
            }
            7 => {
                let part = parts.last_mut().ok_or(Error::Geometry)?;
                if let Some(&first) = part.first() {
                    part.push(first);
                }
            }
            _ => return Err(Error::Geometry),
        }
    }
    Ok(parts)
}
