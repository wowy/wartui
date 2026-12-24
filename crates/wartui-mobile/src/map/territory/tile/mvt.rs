//! A Mapbox Vector Tile, version 2, of the overlay's two layers: the cells and the gray grid.
//!
//! The schema is small and this writes a fixed corner of it, so the protobuf is written by hand: a
//! rectangle per cell and one multi-line for the whole grid. Version 2 matters: MapLibre takes its
//! polygons as they are, which holds only while each ring winds as the version says, an exterior
//! ring's area positive with `y` down.

use std::collections::HashMap;

/// The vector tile's layer of held cells: a polygon each, or one per run of a merged tile, with its
/// gang's color in [`COLOR_PROPERTY`].
pub const CELLS_LAYER: &str = "cells";

/// The [`CELLS_LAYER`]'s one property: the gang's color, a string as `#rrggbb`.
pub const COLOR_PROPERTY: &str = "color";

/// The vector tile's layer of the gray grid over what is stored: one multi-line, with no property.
/// Only in a tile whose cells are not merged.
pub const GRID_LAYER: &str = "grid";

/// A tile's side in its own units.
pub(super) const EXTENT: i32 = 4096;

/// A cell or a run in a tile's units, `y` running south. `left < right` and `top < bottom`.
pub(super) struct Cell {
    pub(super) left: i32,
    pub(super) top: i32,
    pub(super) right: i32,
    pub(super) bottom: i32,
    /// `0xRRGGBB`.
    pub(super) rgb: u32,
}

/// A grid line's two ends in a tile's units, each `(x, y)`.
pub(super) type Line = [(i32, i32); 2];

// Protobuf keys, `field << 3 | wire type`, of the schema's messages.
const TILE_LAYER: u8 = 3 << 3 | 2;
const LAYER_VERSION: u8 = 15 << 3;
const LAYER_NAME: u8 = 1 << 3 | 2;
const LAYER_FEATURE: u8 = 2 << 3 | 2;
const LAYER_KEY: u8 = 3 << 3 | 2;
const LAYER_VALUE: u8 = 4 << 3 | 2;
const LAYER_EXTENT: u8 = 5 << 3;
const FEATURE_TAGS: u8 = 2 << 3 | 2;
const FEATURE_TYPE: u8 = 3 << 3;
const FEATURE_GEOMETRY: u8 = 4 << 3 | 2;
const VALUE_STRING: u8 = 1 << 3 | 2;

// Geometry types.
const LINESTRING: u8 = 2;
const POLYGON: u8 = 3;

// Geometry commands, `count << 3 | command`.
const MOVE_TO_ONE: u8 = 1 << 3 | 1;
const LINE_TO_ONE: u8 = 1 << 3 | 2;
const LINE_TO_THREE: u8 = 3 << 3 | 2;
const CLOSE_PATH: u8 = 1 << 3 | 7;

/// About what one cell's feature takes, so a layer rarely grows.
const CELL_BYTES: usize = 32;

/// The tile holding `cells` and `lines`. A layer with nothing in it is left out, so a tile with
/// neither is empty.
pub(super) fn encode(cells: &[Cell], lines: &[Line]) -> Vec<u8> {
    let mut tile = Vec::new();
    if !cells.is_empty() {
        push_bytes(&mut tile, TILE_LAYER, &cells_layer(cells));
    }
    if !lines.is_empty() {
        push_bytes(&mut tile, TILE_LAYER, &grid_layer(lines));
    }
    tile
}

/// The [`CELLS_LAYER`]'s message.
fn cells_layer(cells: &[Cell]) -> Vec<u8> {
    let mut layer = Vec::with_capacity(cells.len() * CELL_BYTES + 256);
    layer_head(&mut layer, CELLS_LAYER);
    // The layer's values, and where each color is among them.
    let mut colors: Vec<u32> = Vec::new();
    let mut indices: HashMap<u32, u32> = HashMap::new();
    // The last cell's color: neighbors mostly share it, so most cells look nothing up.
    let mut last: Option<(u32, u32)> = None;
    for &Cell { left, top, right, bottom, rgb } in cells {
        let index = match last {
            Some((color, index)) if color == rgb => index,
            _ => *indices.entry(rgb).or_insert_with(|| {
                colors.push(rgb);
                // One per gang's color, far inside a `u32`.
                (colors.len() - 1) as u32
            }),
        };
        last = Some((rgb, index));

        layer.extend_from_slice(&[LAYER_FEATURE, 0]);
        let feature = layer.len();
        layer.extend_from_slice(&[FEATURE_TYPE, POLYGON, FEATURE_TAGS, 0]);
        let tags = layer.len();
        // The layer's key 0, its only one, and the color's value.
        layer.push(0);
        push_varint(&mut layer, index);
        end_short(&mut layer, tags);
        layer.extend_from_slice(&[FEATURE_GEOMETRY, 0]);
        let geometry = layer.len();
        // North-west, north-east, south-east, south-west: a positive area with `y` down.
        let (width, height) = (right - left, bottom - top);
        layer.push(MOVE_TO_ONE);
        push_point(&mut layer, left, top);
        layer.push(LINE_TO_THREE);
        push_point(&mut layer, width, 0);
        push_point(&mut layer, 0, height);
        push_point(&mut layer, -width, 0);
        layer.push(CLOSE_PATH);
        end_short(&mut layer, geometry);
        end_short(&mut layer, feature);
    }
    push_bytes(&mut layer, LAYER_KEY, COLOR_PROPERTY.as_bytes());
    let mut value = Vec::with_capacity(9);
    for rgb in colors {
        value.clear();
        push_bytes(&mut value, VALUE_STRING, format!("#{rgb:06x}").as_bytes());
        push_bytes(&mut layer, LAYER_VALUE, &value);
    }
    layer
}

/// The [`GRID_LAYER`]'s message: one feature for every line.
fn grid_layer(lines: &[Line]) -> Vec<u8> {
    let mut geometry = Vec::with_capacity(lines.len() * 10);
    let (mut x, mut y) = (0, 0);
    for &[(x0, y0), (x1, y1)] in lines {
        geometry.push(MOVE_TO_ONE);
        push_point(&mut geometry, x0 - x, y0 - y);
        geometry.push(LINE_TO_ONE);
        push_point(&mut geometry, x1 - x0, y1 - y0);
        (x, y) = (x1, y1);
    }
    let mut feature = Vec::with_capacity(geometry.len() + 8);
    feature.extend_from_slice(&[FEATURE_TYPE, LINESTRING]);
    push_bytes(&mut feature, FEATURE_GEOMETRY, &geometry);
    let mut layer = Vec::with_capacity(feature.len() + 24);
    layer_head(&mut layer, GRID_LAYER);
    push_bytes(&mut layer, LAYER_FEATURE, &feature);
    layer
}

/// What starts every layer: its version, name and extent.
fn layer_head(layer: &mut Vec<u8>, name: &str) {
    layer.extend_from_slice(&[LAYER_VERSION, 2]);
    push_bytes(layer, LAYER_NAME, name.as_bytes());
    layer.push(LAYER_EXTENT);
    push_varint(layer, EXTENT as u32);
}

/// A field of `bytes`: its key, its length, then the bytes.
fn push_bytes(out: &mut Vec<u8>, key: u8, bytes: &[u8]) {
    out.push(key);
    // A tile is megabytes at most.
    push_varint(out, bytes.len() as u32);
    out.extend_from_slice(bytes);
}

/// Write the length of the field that began at `start` into the byte kept for it before `start`.
/// Only for a field under 128 bytes, as every field of a cell's feature is.
fn end_short(out: &mut [u8], start: usize) {
    let len = out.len() - start;
    debug_assert!(len < 0x80, "a length of one byte");
    out[start - 1] = len as u8;
}

fn push_varint(out: &mut Vec<u8>, mut value: u32) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// A move of the cursor, each part zigzag-encoded.
fn push_point(out: &mut Vec<u8>, dx: i32, dy: i32) {
    for delta in [dx, dy] {
        push_varint(out, (delta << 1 ^ delta >> 31) as u32);
    }
}
