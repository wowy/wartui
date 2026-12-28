//! The crate's integration tests, one binary for them all, which saves a link per file and the
//! disk each link's copies take. A new file here needs a `mod` line.

mod common;

mod app;
mod captures;
mod map;
mod phone_only;
mod settings;
mod source;
mod territory_tile;
mod update;
mod usb;
