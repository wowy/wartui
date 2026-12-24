//! A small vector tile decoder: what a map reads out of the overlay's tiles, held to version 2 of
//! the Mapbox Vector Tile schema and to the two layers the README gives. It panics on anything
//! else.

/// A point in a tile's units: 4096 to a side, `y` running south, up to 64 past each edge.
pub type Point = (i32, i32);

/// What one tile draws.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Drawn {
    /// The `cells` layer's polygons, in order.
    pub cells: Vec<Polygon>,
    /// The `grid` layer's lines, each its two ends.
    pub grid: Vec<[Point; 2]>,
}

/// A polygon of one ring, with its color.
#[derive(Debug, PartialEq, Eq)]
pub struct Polygon {
    /// The ring as written, without the closing point.
    pub ring: Vec<Point>,
    /// The `color` property.
    pub color: String,
}

impl Polygon {
    /// Twice the ring's area by the surveyor's formula: positive for an exterior ring.
    pub fn area(&self) -> i64 {
        let next = self.ring.iter().cycle().skip(1);
        let twice = |(a, b): (&Point, &Point)| {
            i64::from(a.0) * i64::from(b.1) - i64::from(b.0) * i64::from(a.1)
        };
        self.ring.iter().zip(next).map(twice).sum()
    }

    /// The rectangle's edges: `[left, top, right, bottom]`.
    pub fn edges(&self) -> [i32; 4] {
        let [(left, top), (right, _), (_, bottom), _] = self.ring[..] else {
            panic!("four corners, not {:?}", self.ring);
        };
        assert_eq!(self.ring, [(left, top), (right, top), (right, bottom), (left, bottom)]);
        [left, top, right, bottom]
    }
}

/// `tile`, decoded. Empty bytes draw nothing.
pub fn decode(tile: &[u8]) -> Drawn {
    let mut drawn = Drawn::default();
    for (field, value) in fields(tile) {
        assert_eq!(field, 3, "a tile holds only layers");
        let layer = Layer::decode(value.bytes());
        match layer.name.as_str() {
            "cells" => {
                assert!(drawn.cells.is_empty(), "one cells layer");
                drawn.cells = layer.cells();
            }
            "grid" => {
                assert!(drawn.grid.is_empty(), "one grid layer");
                drawn.grid = layer.grid();
            }
            other => panic!("a layer named {other}"),
        }
    }
    drawn
}

enum Value<'a> {
    Varint(u32),
    Bytes(&'a [u8]),
}

impl<'a> Value<'a> {
    fn bytes(&self) -> &'a [u8] {
        match self {
            Self::Bytes(bytes) => bytes,
            Self::Varint(value) => panic!("bytes, not {value}"),
        }
    }

    fn varint(&self) -> u32 {
        match self {
            Self::Varint(value) => *value,
            Self::Bytes(_) => panic!("a varint"),
        }
    }

    fn text(&self) -> String {
        String::from_utf8(self.bytes().to_vec()).expect("text")
    }
}

fn varint(bytes: &mut &[u8]) -> u32 {
    let (mut value, mut shift) = (0, 0);
    loop {
        let (&byte, rest) = bytes.split_first().expect("a whole varint");
        *bytes = rest;
        value |= u32::from(byte & 0x7F) << shift;
        shift += 7;
        if byte < 0x80 {
            return value;
        }
    }
}

fn varints(mut bytes: &[u8]) -> Vec<u32> {
    let mut values = Vec::new();
    while !bytes.is_empty() {
        values.push(varint(&mut bytes));
    }
    values
}

/// A message's fields, each its number and its value.
fn fields(mut bytes: &[u8]) -> Vec<(u32, Value<'_>)> {
    let mut fields = Vec::new();
    while !bytes.is_empty() {
        let key = varint(&mut bytes);
        let value = match key & 7 {
            0 => Value::Varint(varint(&mut bytes)),
            2 => {
                let len = varint(&mut bytes) as usize;
                let (value, rest) = bytes.split_at(len);
                bytes = rest;
                Value::Bytes(value)
            }
            wire => panic!("wire type {wire}"),
        };
        fields.push((key >> 3, value));
    }
    fields
}

#[derive(Default)]
struct Layer {
    name: String,
    features: Vec<Feature>,
    keys: Vec<String>,
    values: Vec<String>,
}

/// A feature's geometry type, its tags, and its paths, each with whether it was closed.
#[derive(Default)]
struct Feature {
    kind: u32,
    tags: Vec<u32>,
    paths: Vec<(Vec<Point>, bool)>,
}

impl Layer {
    fn decode(bytes: &[u8]) -> Self {
        let mut layer = Self::default();
        let (mut version, mut extent) = (0, 0);
        for (field, value) in fields(bytes) {
            match field {
                1 => layer.name = value.text(),
                2 => layer.features.push(Feature::decode(value.bytes())),
                3 => layer.keys.push(value.text()),
                4 => match &fields(value.bytes())[..] {
                    [(1, text)] => layer.values.push(text.text()),
                    _ => panic!("a value that is not one string"),
                },
                5 => extent = value.varint(),
                15 => version = value.varint(),
                _ => panic!("field {field} in a layer"),
            }
        }
        assert_eq!((version, extent), (2, 4096));
        layer
    }

    fn cells(self) -> Vec<Polygon> {
        assert_eq!(self.keys, ["color"]);
        let polygon = |mut feature: Feature| {
            assert_eq!((feature.kind, feature.paths.len()), (3, 1), "a polygon of one ring");
            let [0, value] = feature.tags[..] else { panic!("one tag, the color") };
            let (ring, closed) = feature.paths.remove(0);
            assert!(closed, "a closed ring");
            Polygon { ring, color: self.values[value as usize].clone() }
        };
        self.features.into_iter().map(polygon).collect()
    }

    fn grid(self) -> Vec<[Point; 2]> {
        assert_eq!((self.keys.len(), self.values.len(), self.features.len()), (0, 0, 1));
        let lines = self.features.into_iter().flat_map(|feature| {
            assert_eq!((feature.kind, feature.tags.len()), (2, 0), "lines without a property");
            feature.paths
        });
        let ends = |(path, closed): (Vec<Point>, bool)| {
            assert!(!closed, "an open line");
            <[Point; 2]>::try_from(path).expect("a line of two ends")
        };
        lines.map(ends).collect()
    }
}

impl Feature {
    fn decode(bytes: &[u8]) -> Self {
        let mut feature = Self::default();
        for (field, value) in fields(bytes) {
            match field {
                2 => feature.tags = varints(value.bytes()),
                3 => feature.kind = value.varint(),
                4 => feature.paths = paths(&varints(value.bytes())),
                _ => panic!("field {field} in a feature"),
            }
        }
        feature
    }
}

fn paths(commands: &[u32]) -> Vec<(Vec<Point>, bool)> {
    let mut paths: Vec<(Vec<Point>, bool)> = Vec::new();
    let (mut x, mut y) = (0, 0);
    let mut commands = commands.iter();
    let unzigzag = |value: u32| (value >> 1) as i32 ^ -((value & 1) as i32);
    while let Some(command) = commands.next() {
        for _ in 0..command >> 3 {
            if command & 7 == 7 {
                paths.last_mut().expect("a path begun").1 = true;
                continue;
            }
            x += unzigzag(*commands.next().expect("an x"));
            y += unzigzag(*commands.next().expect("a y"));
            assert!((-64..=4160).contains(&x) && (-64..=4160).contains(&y), "in the buffer");
            match command & 7 {
                1 => paths.push((vec![(x, y)], false)),
                2 => paths.last_mut().expect("a path begun").0.push((x, y)),
                other => panic!("command {other}"),
            }
        }
    }
    paths
}
