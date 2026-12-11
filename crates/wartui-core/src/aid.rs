//! The bridge receiver's navigation database as the host keeps it between runs: one file per
//! bridge, named by its address, which the engine replays at the receiver's next power-up
//! (`engine/aid.rs`).
//!
//! **A file is a header line and UBX frames, verbatim.** The line is
//! `wartui-gps-aid 1 dumped_ms=… fix_ms=…`; then the last position as an `MGA-INI-POS_LLH` frame,
//! present exactly when `fix_ms` is; then the receiver's `MGA-DBD` frames as it sent them. The
//! frames are written back as they came, so the host never needs to read inside them. A file
//! that breaks any of that is refused whole ([`SavedAid::decode`]): a corrupt file logs a warning
//! and counts as none, since half a database written to the receiver helps nothing a later dump
//! cannot fix.
//!
//! **A save survives a power cut.** The car's ignition is the usual way a run ends, so
//! [`AidFiles::save`] writes a temporary file, syncs it, and renames it over the old one: a cut
//! leaves the old file or the new, never a torn one. Nothing here deletes a file.
//!
//! One receiver's database is refused by another type of receiver, frame by frame, which the
//! replay's counts show; that is the cost of keying the file by bridge rather than by receiver.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use wartui_proto::mac::Mac;

use crate::ubx;

/// The header line's first word.
const MAGIC: &str = "wartui-gps-aid";
/// The header line's second word: this layout.
const LAYOUT: &str = "1";

/// The most database bytes a dump keeps, and a file holds past its header. A receiver's whole
/// database is a few kilobytes to about 16 KiB; more is a stream gone wrong.
pub const MAX_DATABASE: usize = 64 * 1024;

/// The longest header line read, newline included.
const MAX_HEADER: usize = 128;

/// A receiver's navigation database and the last position, as saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedAid {
    /// When the database was dumped, in Unix milliseconds on the host's clock.
    pub dumped_ms: i64,
    /// The last position, if the receiver held one.
    pub position: Option<SavedPosition>,
    /// The `MGA-DBD` frames, each whole and verbatim, in the order the receiver sent them.
    pub database: Vec<Vec<u8>>,
}

/// The last position a [`SavedAid`] carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedPosition {
    /// The `MGA-INI-POS_LLH` frame a replay sends ([`ubx::mga_ini_pos_llh`]).
    pub frame: Vec<u8>,
    /// When the host received the fix it was taken from, in Unix milliseconds.
    pub fix_ms: i64,
}

/// Why a file was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Corrupt {
    /// The header line is missing or not this layout's.
    #[error("the header is not wartui-gps-aid 1")]
    Header,
    /// A byte past the header is not part of a whole UBX frame.
    #[error("a byte is not part of a UBX frame")]
    NotUbx,
    /// A frame is not where the layout puts it: a position other than first, or a frame that is
    /// neither a position nor a database frame.
    #[error("a frame is out of place")]
    Frame,
    /// More bytes than [`MAX_DATABASE`].
    #[error("the file is too large")]
    TooLarge,
}

impl SavedAid {
    /// The file's bytes.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = format!("{MAGIC} {LAYOUT} dumped_ms={}", self.dumped_ms);
        if let Some(position) = &self.position {
            out.push_str(&format!(" fix_ms={}", position.fix_ms));
        }
        out.push('\n');
        let mut out = out.into_bytes();
        if let Some(position) = &self.position {
            out.extend_from_slice(&position.frame);
        }
        for frame in &self.database {
            out.extend_from_slice(frame);
        }
        out
    }

    /// A file's bytes, read back.
    ///
    /// # Errors
    /// [`Corrupt`] when any part breaks the layout.
    pub fn decode(bytes: &[u8]) -> Result<Self, Corrupt> {
        if bytes.len() > MAX_HEADER + MAX_DATABASE {
            return Err(Corrupt::TooLarge);
        }
        let end = bytes.iter().take(MAX_HEADER).position(|&b| b == b'\n').ok_or(Corrupt::Header)?;
        let header = std::str::from_utf8(&bytes[..end]).map_err(|_| Corrupt::Header)?;
        let (dumped_ms, fix_ms) = parse_header(header).ok_or(Corrupt::Header)?;
        let frames = ubx::frames(&bytes[end + 1..]).ok_or(Corrupt::NotUbx)?;
        let mut frames = frames.into_iter();
        let position = match fix_ms {
            Some(fix_ms) => {
                let frame = frames.next().filter(ubx::Packet::is_ini_pos).ok_or(Corrupt::Frame)?;
                Some(SavedPosition { frame: frame.frame(), fix_ms })
            }
            None => None,
        };
        let database = frames
            .map(|frame| frame.is_dbd().then(|| frame.frame()).ok_or(Corrupt::Frame))
            .collect::<Result<_, _>>()?;
        Ok(Self { dumped_ms, position, database })
    }
}

/// `dumped_ms`, and `fix_ms` when present, from a header line.
fn parse_header(line: &str) -> Option<(i64, Option<i64>)> {
    let mut words = line.split(' ');
    if words.next() != Some(MAGIC) || words.next() != Some(LAYOUT) {
        return None;
    }
    let dumped_ms = words.next()?.strip_prefix("dumped_ms=")?.parse().ok()?;
    let fix_ms = match words.next() {
        Some(word) => Some(word.strip_prefix("fix_ms=")?.parse().ok()?),
        None => None,
    };
    words.next().is_none().then_some((dumped_ms, fix_ms))
}

/// The directory the saved databases live in, one file per bridge. A handle only: the engine
/// carries it and never opens it, and the runtime loads and saves through it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AidFiles {
    dir: PathBuf,
}

impl AidFiles {
    /// The files in `dir`, which [`Self::save`] creates when it is missing.
    #[must_use]
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// The directory.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The bridge's file: its address in twelve lowercase hex digits, then `.ubx`.
    #[must_use]
    pub fn path(&self, mac: &Mac) -> PathBuf {
        let name: String = mac.iter().map(|octet| format!("{octet:02x}")).collect();
        self.dir.join(format!("{name}.ubx"))
    }

    /// The bridge's saved database. `None` when there is no file, and when it cannot be read or
    /// is corrupt, which logs a warning.
    #[must_use]
    pub fn load(&self, mac: &Mac) -> Option<SavedAid> {
        let path = self.path(mac);
        let mut bytes = Vec::new();
        let read = File::open(&path).and_then(|file| {
            // One byte past the limit, so a file over it is refused rather than cut.
            let limit = (MAX_HEADER + MAX_DATABASE + 1) as u64;
            file.take(limit).read_to_end(&mut bytes)
        });
        match read {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
            Err(error) => {
                let path = path.display();
                tracing::warn!(%path, %error, "could not read the saved GPS aiding");
                return None;
            }
        }
        match SavedAid::decode(&bytes) {
            Ok(aid) => Some(aid),
            Err(why) => {
                tracing::warn!(path = %path.display(), %why, "ignoring a corrupt GPS aiding file");
                None
            }
        }
    }

    /// Save `aid` as the bridge's file: written to a temporary file beside it, synced, and
    /// renamed over the old one.
    ///
    /// # Errors
    /// When the directory cannot be made, or the file written, synced or renamed.
    pub fn save(&self, mac: &Mac, aid: &SavedAid) -> io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let path = self.path(mac);
        let temp = path.with_extension("ubx.tmp");
        let mut file = File::create(&temp)?;
        file.write_all(&aid.encode())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp, &path)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::ubx::{MGA_DBD_FRAME, mga_ini_pos_llh, mga_ini_time_utc};

    const BRIDGE: Mac = [0x02, 0x00, 0x5E, 0x10, 0x96, 0xC4];

    fn saved() -> SavedAid {
        let other = ubx::Packet { class: 0x13, id: 0x80, payload: &[0x01, 0x02, 0x03] }.frame();
        SavedAid {
            dumped_ms: 1_796_560_496_789,
            position: Some(SavedPosition {
                frame: mga_ini_pos_llh(37.7749, -122.4194, 12.3, 50_000),
                fix_ms: 1_796_560_490_000,
            }),
            database: vec![MGA_DBD_FRAME.to_vec(), other],
        }
    }

    #[test]
    fn aid_file_round_trips_when_it_holds_a_position() {
        let aid = saved();
        assert_eq!(SavedAid::decode(&aid.encode()), Ok(aid));
    }

    #[test]
    fn aid_file_round_trips_when_it_holds_no_position() {
        let aid = SavedAid { position: None, ..saved() };
        let bytes = aid.encode();
        assert!(bytes.starts_with(b"wartui-gps-aid 1 dumped_ms=1796560496789\n"));
        assert_eq!(SavedAid::decode(&bytes), Ok(aid));
    }

    #[test]
    fn aid_file_writes_header_line_when_encoded() {
        let bytes = saved().encode();
        let header = b"wartui-gps-aid 1 dumped_ms=1796560496789 fix_ms=1796560490000\n";
        assert!(bytes.starts_with(header));
    }

    #[test]
    fn aid_file_refuses_header_when_not_this_layout() {
        let bytes = saved().encode();
        for (from, to) in [
            (&b"wartui-gps-aid 1"[..], &b"wartui-gps-aid 2"[..]),
            (b"wartui-gps-aid", b"wartui-gps-aix"),
            (b"dumped_ms=1", b"dumped_ms=x"),
            (b"fix_ms=", b"fix-ms="),
        ] {
            let at = bytes.windows(from.len()).position(|w| w == from).expect("in the header");
            let changed = [&bytes[..at], to, &bytes[at + from.len()..]].concat();
            assert_eq!(SavedAid::decode(&changed), Err(Corrupt::Header), "{from:?}");
        }
        assert_eq!(SavedAid::decode(b"no newline at all"), Err(Corrupt::Header));
    }

    #[test]
    fn aid_file_refuses_file_when_a_byte_is_not_ubx() {
        let mut bytes = saved().encode();
        bytes.push(b'$');
        assert_eq!(SavedAid::decode(&bytes), Err(Corrupt::NotUbx));
        let mut torn = saved().encode();
        torn.pop();
        assert_eq!(SavedAid::decode(&torn), Err(Corrupt::NotUbx));
    }

    #[test]
    fn aid_file_refuses_file_when_a_frame_is_neither_position_nor_database() {
        let mut aid = saved();
        aid.database.push(mga_ini_time_utc(0, Duration::from_secs(1)));
        assert_eq!(SavedAid::decode(&aid.encode()), Err(Corrupt::Frame));
    }

    #[test]
    fn aid_file_refuses_file_when_header_promises_position_and_none_comes_first() {
        let aid = saved();
        let mut bytes = aid.encode();
        let frame = aid.position.expect("a position").frame;
        let at = bytes.windows(frame.len()).position(|w| w == frame).expect("the position");
        bytes.drain(at..at + frame.len());
        assert_eq!(SavedAid::decode(&bytes), Err(Corrupt::Frame));
    }

    #[test]
    fn aid_file_refuses_file_when_position_payload_is_not_twenty_bytes() {
        let whole = mga_ini_pos_llh(37.7749, -122.4194, 12.3, 50_000);
        let payload = &whole[6..whole.len() - 2];
        for payload in [&payload[..19], &[payload, &[0x00]].concat()[..]] {
            let frame = ubx::Packet { class: 0x13, id: 0x40, payload }.frame();
            let mut aid = saved();
            aid.position.as_mut().expect("a position").frame = frame;
            assert_eq!(SavedAid::decode(&aid.encode()), Err(Corrupt::Frame), "{}", payload.len());
        }
    }

    #[test]
    fn aid_file_refuses_file_when_too_large() {
        let bytes = vec![0; MAX_HEADER + MAX_DATABASE + 1];
        assert_eq!(SavedAid::decode(&bytes), Err(Corrupt::TooLarge));
    }

    #[test]
    fn aid_files_name_file_by_hex_address_when_given_bridge_mac() {
        let files = AidFiles::new("/state/gps-aid");
        assert_eq!(files.path(&BRIDGE), Path::new("/state/gps-aid/02005e1096c4.ubx"));
    }

    #[test]
    fn aid_files_load_what_they_saved_when_directory_was_missing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let files = AidFiles::new(dir.path().join("gps-aid"));
        assert_eq!(files.load(&BRIDGE), None, "nothing saved yet");
        files.save(&BRIDGE, &saved()).expect("saved");
        assert_eq!(files.load(&BRIDGE), Some(saved()));
    }

    #[test]
    fn aid_files_replace_file_and_leave_no_temporary_when_saved_again() {
        let dir = tempfile::tempdir().expect("temp dir");
        let files = AidFiles::new(dir.path());
        files.save(&BRIDGE, &saved()).expect("saved");
        let later = SavedAid { dumped_ms: saved().dumped_ms + 600_000, ..saved() };
        files.save(&BRIDGE, &later).expect("saved again");
        assert_eq!(files.load(&BRIDGE), Some(later));
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .expect("listed")
            .map(|entry| entry.expect("an entry").file_name())
            .collect();
        assert_eq!(names, ["02005e1096c4.ubx"]);
    }

    #[test]
    fn aid_files_keep_old_file_when_temporary_is_left_torn() {
        // A power cut after the temporary was written in part, before the rename.
        let dir = tempfile::tempdir().expect("temp dir");
        let files = AidFiles::new(dir.path());
        files.save(&BRIDGE, &saved()).expect("saved");
        let temp = files.path(&BRIDGE).with_extension("ubx.tmp");
        std::fs::write(&temp, &saved().encode()[..20]).expect("torn temporary");
        assert_eq!(files.load(&BRIDGE), Some(saved()));
        // The next save writes over the torn temporary.
        files.save(&BRIDGE, &saved()).expect("saved again");
        assert_eq!(files.load(&BRIDGE), Some(saved()));
    }

    #[test]
    fn aid_files_load_nothing_when_file_is_corrupt() {
        let dir = tempfile::tempdir().expect("temp dir");
        let files = AidFiles::new(dir.path());
        std::fs::write(files.path(&BRIDGE), b"wartui-gps-aid 1 dumped_ms=1\n$GPGGA")
            .expect("written");
        assert_eq!(files.load(&BRIDGE), None);
    }
}
// CI probe C for #591.
