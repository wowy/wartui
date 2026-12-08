//! The crate's integration tests, one binary for them all, which saves a link per file and the
//! disk each link's copies take. A test that needs a process to itself goes at the top level of
//! `tests/` instead, as `log.rs` does: it sets the process's one log sink. A new file here needs a
//! `mod` line.

mod common;

mod app;
mod export;
mod feeds;
mod link;
mod radio;
mod session;
mod settings;
mod update;
mod upload;
