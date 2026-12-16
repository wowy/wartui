//! The crate's integration tests, one binary for them all, which saves a link per file and the
//! disk each link's copies take. A test that needs a process to itself goes at the top level of
//! `tests/` instead. A new file here needs a `mod` line.

mod operator_text;
mod readme;
mod unsafe_sites;
mod version;
