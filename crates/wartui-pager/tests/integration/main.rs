//! The crate's integration tests, one binary for them all, which saves a link per file and the
//! disk each link's copies take. A test that needs a process to itself goes at the top level of
//! `tests/` instead. A new file here needs a `mod` line.

mod common;

mod adapter;
mod awake;
mod bluetooth;
mod captures;
mod device;
mod keep;
mod map;
mod pace;
mod pairing;
mod screen;
mod session;
mod source;
mod streets;
mod territory;
mod ui_state;
mod upload;
mod wording;
