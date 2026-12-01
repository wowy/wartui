//! The SD log's files, listed, read and deleted over the link.
//!
//! **A read keeps [`SD_READ_WINDOW`] requests outstanding.** One request is one bridge transfer,
//! at most [`SD_READ_MAX`]. Over Bluetooth a round trip costs about as much as 16 KiB takes to
//! send, so one request at a time would leave the link idle half the time; four cover it.
//!
//! **Only the bytes at the written point are taken.** A file only grows while it exists, so the
//! bytes at an offset never change, and a frame at the written point is always the right one. A
//! frame past it means one before it was dropped from the bridge's bulk ring, and the window is
//! asked for again from the written point. The answers to the requests already out still arrive,
//! in order and past the gap, so no other gap is acted on until a frame of the new requests is
//! seen: one at the written point, or one at or below the last frame's offset. A window with no
//! frame taken for [`SD_FILE_TIMEOUT`] is asked for again too, and [`SILENT_WINDOWS`] of them in
//! a row end the read as no answer.
//!
//! **A re-ask never asks the bridge to hold more than its queue.** The bridge queues
//! [`SD_FILE_REQUESTS`] file requests and refuses the rest `Busy`, and the requests forgotten by a
//! re-ask may still be in it. So a re-ask sends only what fits beside them: a full window after one
//! re-ask, since two windows fit, and less after a second before the first's answers come. A frame
//! of the new requests clears the count: the bridge serves its queue in order, so it has taken
//! every older one.
//!
//! **`Busy` is waited out.** A full queue, a format or an update the writer gives way to answers a
//! request `Busy`. The read stops asking, waits [`SD_BUSY_WAIT`] and asks again from the written
//! point, and ends `Busy` once [`SD_BUSY_RETRIES`] waits in a row have brought no frame. Any other
//! `SdRead` is the bridge saying a request sent nothing, and ends the read with its outcome.

use std::collections::{HashSet, VecDeque};
use std::io::Write;
use std::ops::Range;
use std::time::Duration;

use wartui_bridge::LinkHandle;
use wartui_proto::link::{BridgeToHost, HostToBridge, SD_READ_MAX, SdFile, SdFileOutcome};
use wartui_proto::sd::BLOCK;

use super::{LinkError, Request, answer, message, send};

/// How many read requests a pull keeps outstanding.
pub const SD_READ_WINDOW: usize = 4;

/// How many file requests the bridge queues: `FILE_REQUESTS` in `firmware/p4-bridge/src/sd.rs`.
pub const SD_FILE_REQUESTS: usize = 8;

const _: () = assert!(2 * SD_READ_WINDOW <= SD_FILE_REQUESTS, "a re-ask fits a full window");

/// How long a pull waits after a `Busy` before it asks again.
pub const SD_BUSY_WAIT: Duration = Duration::from_secs(1);

/// How many `Busy` waits in a row, with no frame between, end a pull as `Busy`. The bridge serves a
/// request in about the time its card reads one transfer, so a full queue drains well inside one
/// wait. Five outlast that and the writer's longest tasks; an update the writer gives way to lasts
/// longer, and ends the pull rather than holds it.
pub const SD_BUSY_RETRIES: u32 = 5;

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
/// [`SD_FILE_TIMEOUT`]. A file already collected is skipped, so a page repeated from a listing
/// left unfinished adds nothing twice.
///
/// # Errors
/// The request could not be queued, the link went down or closed, or a page did not come in time.
pub async fn list_sd_files(
    link: &mut LinkHandle,
    fault: &mut dyn FnMut(&str),
) -> Result<Listing, LinkError> {
    send(link, HostToBridge::ListSdFiles, Request::SdFiles)?;
    let mut files = Vec::new();
    let mut seen = HashSet::new();
    loop {
        let page = answer(link, fault, |message| match message {
            BridgeToHost::SdFiles { files, end } => Some((files, end)),
            _ => None,
        });
        let (page, end) =
            tokio::time::timeout(SD_FILE_TIMEOUT, page).await.map_err(LinkError::NoAnswer)??;
        files.extend(page.into_iter().filter(|file| seen.insert(file.number)));
        if let Some(outcome) = end {
            files.sort_by_key(|file| file.number);
            return Ok(Listing { files, outcome });
        }
    }
}

/// Read `range` of log file `file` into `sink`, in order, calling `progress` with the offset
/// written up to after each frame. Done once the whole range is written; `Busy` once
/// [`SD_BUSY_RETRIES`] waits in a row brought no frame; else the outcome of the bridge's `SdRead`.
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
    // While waiting out a `Busy`, when the wait ends; and how many waits in a row have ended.
    let mut busy_until = None;
    let mut busy = 0;
    while pull.written < pull.end {
        // A wait for `Busy` to pass is not silence.
        let event = match tokio::time::timeout_at(busy_until.unwrap_or(deadline), link.recv()).await
        {
            Ok(event) => event,
            Err(_) if busy_until.is_some() => {
                busy_until = None;
                busy += 1;
                pull.again(link)?;
                deadline = tokio::time::Instant::now() + SD_FILE_TIMEOUT;
                continue;
            }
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
                        busy = 0;
                        deadline = tokio::time::Instant::now() + SD_FILE_TIMEOUT;
                        // Asked again once the wait ends.
                        if busy_until.is_none() {
                            pull.top_up(link)?;
                        }
                    }
                    Take::Gap if busy_until.is_none() => {
                        pull.again(link)?;
                        deadline = tokio::time::Instant::now() + SD_FILE_TIMEOUT;
                    }
                    Take::Gap | Take::Skip => {}
                }
            }
            Some(BridgeToHost::SdRead { file: at, offset, outcome: SdFileOutcome::Busy })
                if at == file =>
            {
                pull.answered(offset);
                if busy_until.is_none() {
                    if busy == SD_BUSY_RETRIES {
                        return Ok(SdFileOutcome::Busy);
                    }
                    busy_until = Some(tokio::time::Instant::now() + SD_BUSY_WAIT);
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
    /// Each request outstanding, oldest first.
    out: VecDeque<Range<u32>>,
    /// Requests forgotten by a re-ask that the bridge may still hold.
    stale: usize,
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
            stale: 0,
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
            // The bridge serves its queue in order, so it has taken every older request.
            self.stale = 0;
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

    /// The request from `offset` was answered with nothing: it holds no place in the bridge's
    /// queue.
    fn answered(&mut self, offset: u32) {
        match self.out.iter().position(|request| request.start == offset) {
            Some(at) => {
                self.out.remove(at);
            }
            None => self.stale = self.stale.saturating_sub(1),
        }
    }

    /// Forget the requests outstanding and ask again from the written point, as many as fit
    /// beside those the bridge may still hold.
    fn again(&mut self, link: &LinkHandle) -> Result<(), LinkError> {
        self.stale = (self.stale + self.out.len()).min(SD_FILE_REQUESTS);
        self.out.clear();
        self.asked = self.written;
        self.again = true;
        self.top_up(link)
    }

    /// Ask for more until [`SD_READ_WINDOW`] requests are outstanding, the bridge's queue may be
    /// full, or the range is asked for.
    fn top_up(&mut self, link: &LinkHandle) -> Result<(), LinkError> {
        while self.out.front().is_some_and(|request| request.end <= self.written) {
            self.out.pop_front();
        }
        // A re-ask that sent nothing leaves the asked point behind the written one.
        self.asked = self.asked.max(self.written);
        let window = SD_READ_WINDOW.min(SD_FILE_REQUESTS - self.stale);
        while self.out.len() < window && self.asked < self.end {
            // One transfer, from the block holding the offset.
            let room = u32::from(SD_READ_MAX) - self.asked % BLOCK as u32;
            let len = room.min(self.end - self.asked);
            let command = HostToBridge::ReadSdFile {
                file: self.file,
                offset: self.asked,
                len: u16::try_from(len).unwrap_or(SD_READ_MAX),
            };
            send(link, command, Request::SdRead)?;
            self.out.push_back(self.asked..self.asked + len);
            self.asked += len;
        }
        Ok(())
    }
}
