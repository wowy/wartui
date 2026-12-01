//! The SD log's files, listed, read and deleted over the link.
//!
//! **A read keeps [`SD_READ_WINDOW`] requests outstanding.** One request is one bridge transfer,
//! at most [`SD_READ_MAX`]. Over Bluetooth a round trip costs about as much as 16 KiB takes to
//! send, so one request at a time would leave the link idle half the time; four cover it, and
//! stay inside the bridge's queue of eight file requests.
//!
//! **Only the bytes at the written point are taken.** A file only grows while it exists, so the
//! bytes at an offset never change, and a frame at the written point is always the right one. A
//! frame past it means one before it was dropped from the bridge's bulk ring, and the window is
//! asked for again from the written point. The answers to the requests already out still arrive,
//! in order and past the gap, so no other gap is acted on until a frame of the new requests is
//! seen: one at the written point, or one at or below the last frame's offset. A window with no
//! frame taken for [`SD_FILE_TIMEOUT`] is asked for again too, and [`SILENT_WINDOWS`] of them in
//! a row end the read as no answer. A `SdRead` is the bridge saying a request sent nothing, and
//! ends the read with its outcome.

use std::collections::VecDeque;
use std::io::Write;
use std::ops::Range;
use std::time::Duration;

use wartui_bridge::LinkHandle;
use wartui_proto::link::{BridgeToHost, HostToBridge, SD_READ_MAX, SdFile, SdFileOutcome};
use wartui_proto::sd::BLOCK;

use super::{LinkError, Request, answer, message, send};

/// How many read requests a pull keeps outstanding.
pub const SD_READ_WINDOW: usize = 4;

/// How long a listing page, or a pull's next frame, may take before it counts as silence.
pub const SD_FILE_TIMEOUT: Duration = Duration::from_secs(10);

/// How many silent windows in a row end a pull as no answer.
pub const SILENT_WINDOWS: u32 = 3;

/// How long the bridge has to answer a delete: freeing a long file's chain walks its FAT, and the
/// writer's own work comes first.
pub const SD_DELETE_TIMEOUT: Duration = Duration::from_secs(60);

/// The log's files, as the bridge listed them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    /// Every file listed, in number order.
    pub files: Vec<SdFile>,
    /// How the listing ended. Anything but done may leave files out.
    pub outcome: SdFileOutcome,
}

/// Why a pull ended without its file.
#[derive(Debug, thiserror::Error)]
pub enum PullError {
    /// The link failed, or the bridge stopped answering.
    #[error(transparent)]
    Link(#[from] LinkError),
    /// The sink refused the bytes.
    #[error(transparent)]
    Write(std::io::Error),
}

/// List the log's files, collecting the bridge's pages until the last, each within
/// [`SD_FILE_TIMEOUT`].
///
/// # Errors
/// The request could not be queued, the link went down or closed, or a page did not come in time.
pub async fn list_sd_files(
    link: &mut LinkHandle,
    fault: &mut dyn FnMut(&str),
) -> Result<Listing, LinkError> {
    send(link, HostToBridge::ListSdFiles, Request::SdFiles)?;
    let mut files = Vec::new();
    loop {
        let page = answer(link, fault, |message| match message {
            BridgeToHost::SdFiles { files, end } => Some((files, end)),
            _ => None,
        });
        let (page, end) =
            tokio::time::timeout(SD_FILE_TIMEOUT, page).await.map_err(LinkError::NoAnswer)??;
        files.extend(page);
        if let Some(outcome) = end {
            files.sort_by_key(|file| file.number);
            return Ok(Listing { files, outcome });
        }
    }
}

/// Read `range` of log file `file` into `sink`, in order, calling `progress` with the offset
/// written up to after each frame. Done once the whole range is written; else the outcome of the
/// bridge's `SdRead`.
///
/// # Errors
/// A request could not be queued, the link went down or closed, [`SILENT_WINDOWS`] windows in a
/// row brought nothing, or `sink` failed.
pub async fn read_sd_range(
    link: &mut LinkHandle,
    file: u32,
    range: Range<u32>,
    sink: &mut dyn Write,
    progress: &mut dyn FnMut(u32),
    fault: &mut dyn FnMut(&str),
) -> Result<SdFileOutcome, PullError> {
    let mut pull = Pull::new(file, range);
    pull.top_up(link)?;
    let mut deadline = tokio::time::Instant::now() + SD_FILE_TIMEOUT;
    let mut silent = 0;
    while pull.written < pull.end {
        let event = match tokio::time::timeout_at(deadline, link.recv()).await {
            Ok(event) => event,
            Err(elapsed) => {
                silent += 1;
                if silent == SILENT_WINDOWS {
                    return Err(LinkError::NoAnswer(elapsed).into());
                }
                pull.again(link)?;
                deadline = tokio::time::Instant::now() + SD_FILE_TIMEOUT;
                continue;
            }
        };
        match message(event, fault)? {
            Some(BridgeToHost::SdData { file: at, offset, bytes })
                if at == file && !bytes.is_empty() =>
            {
                match pull.take(offset) {
                    Take::Write => {
                        let len = bytes.len().min((pull.end - pull.written) as usize);
                        sink.write_all(&bytes[..len]).map_err(PullError::Write)?;
                        // At most `SD_DATA_MAX`, so it fits.
                        pull.written += u32::try_from(len).unwrap_or(u32::MAX);
                        progress(pull.written);
                        silent = 0;
                        deadline = tokio::time::Instant::now() + SD_FILE_TIMEOUT;
                        pull.top_up(link)?;
                    }
                    Take::Gap => {
                        pull.again(link)?;
                        deadline = tokio::time::Instant::now() + SD_FILE_TIMEOUT;
                    }
                    Take::Skip => {}
                }
            }
            // A request that sent nothing; none is for nothing, so done is not one.
            Some(BridgeToHost::SdRead { file: at, outcome, .. })
                if at == file && outcome != SdFileOutcome::Done =>
            {
                return Ok(outcome);
            }
            _ => {}
        }
    }
    Ok(SdFileOutcome::Done)
}

/// Delete log file `file`, and wait up to [`SD_DELETE_TIMEOUT`] for the bridge's answer.
///
/// # Errors
/// The request could not be queued, the link went down or closed, or no answer came in time.
pub async fn delete_sd_file(
    link: &mut LinkHandle,
    file: u32,
    fault: &mut dyn FnMut(&str),
) -> Result<SdFileOutcome, LinkError> {
    send(link, HostToBridge::DeleteSdFile { file }, Request::SdDelete)?;
    let answered = answer(link, fault, |message| match message {
        BridgeToHost::SdDeleted { file: at, outcome } if at == file => Some(outcome),
        _ => None,
    });
    tokio::time::timeout(SD_DELETE_TIMEOUT, answered).await.map_err(LinkError::NoAnswer)?
}

/// What to do with a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Take {
    /// It is at the written point: write it.
    Write,
    /// It is past the written point: ask again from there.
    Gap,
    /// It is behind the written point, or an answer to requests already asked again.
    Skip,
}

/// A read's window.
struct Pull {
    file: u32,
    /// Where the range ends.
    end: u32,
    /// Where the bytes written so far end.
    written: u32,
    /// Where the bytes asked for so far end.
    asked: u32,
    /// The end of each request outstanding, oldest first.
    out: VecDeque<u32>,
    /// The offset of the last frame seen.
    last: Option<u32>,
    /// Asked again, and no frame of the new requests seen yet.
    again: bool,
}

impl Pull {
    fn new(file: u32, range: Range<u32>) -> Self {
        let start = range.start.min(range.end);
        Self {
            file,
            end: range.end,
            written: start,
            asked: start,
            out: VecDeque::new(),
            last: None,
            again: false,
        }
    }

    /// Judge a frame at `offset`.
    fn take(&mut self, offset: u32) -> Take {
        // The requests already out answer in order, each frame past the last; a frame at the
        // written point, or one not past the last, is the new requests'.
        if self.again && (offset == self.written || self.last.is_some_and(|last| offset <= last)) {
            self.again = false;
        }
        self.last = Some(offset);
        if offset == self.written {
            Take::Write
        } else if offset > self.written && !self.again {
            Take::Gap
        } else {
            Take::Skip
        }
    }

    /// Forget the requests outstanding and ask again from the written point.
    fn again(&mut self, link: &LinkHandle) -> Result<(), LinkError> {
        self.out.clear();
        self.asked = self.written;
        self.again = true;
        self.top_up(link)
    }

    /// Ask for more until [`SD_READ_WINDOW`] requests are outstanding or the range is asked for.
    fn top_up(&mut self, link: &LinkHandle) -> Result<(), LinkError> {
        while self.out.front().is_some_and(|&end| end <= self.written) {
            self.out.pop_front();
        }
        while self.out.len() < SD_READ_WINDOW && self.asked < self.end {
            // One transfer, from the block holding the offset.
            let room = u32::from(SD_READ_MAX) - self.asked % BLOCK as u32;
            let len = room.min(self.end - self.asked);
            let command = HostToBridge::ReadSdFile {
                file: self.file,
                offset: self.asked,
                len: u16::try_from(len).unwrap_or(SD_READ_MAX),
            };
            send(link, command, Request::SdRead)?;
            self.asked += len;
            self.out.push_back(self.asked);
        }
        Ok(())
    }
}
