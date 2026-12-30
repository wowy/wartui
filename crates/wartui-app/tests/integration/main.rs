//! The crate's integration tests, one binary for them all, which saves a link per file and the
//! disk each link's copies take. A test that needs a process to itself goes at the top level of
//! `tests/` instead. A new file here needs a `mod` line.

mod common;

mod capture;
mod openfreemap;
mod ops;
mod pair;
mod session;
mod settings;
mod settings_form;
mod settings_values;
mod territory;
mod upload_batch;
mod upload_log;
mod view;
mod watch;
