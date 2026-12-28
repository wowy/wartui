//! The crate's integration tests, one binary for them all, which saves a link per file and the
//! disk each link's copies take. A test that needs a process to itself goes at the top level of
//! `tests/` instead. A new file here needs a `mod` line.

mod common;

mod beacon;
mod ble;
mod bonds;
mod bus;
mod bus_window;
mod cache;
mod calibrate;
mod capabilities;
mod carrier;
mod channel_set;
mod crc;
mod dedup;
mod fan;
mod fleet;
mod frame_ring;
mod hci;
mod host_owner;
mod host_queue;
mod image;
mod link;
mod mac;
mod ota;
mod pending;
mod planner;
mod radio_link;
mod radio_link_update;
mod sd_append;
mod sd_fat;
mod sd_format;
mod sd_log;
mod sd_read;
mod settings;
mod split;
mod trial;
mod version;
mod wardrive_esp;
mod wire;
