//! Which of the daemon's entries are new to a run, and how far a poll reads: the clock and paging
//! rules [`super::recon`] and [`super::blue5`] share. Pure, on the server times each page carries.
//!
//! **Only what is heard during the run is taken.** The daemon lists everything since its scanner
//! started, newest first. The first page's server time, less [`WATERMARK_BACK_S`], is the run's
//! watermark, and nothing stamped before it is taken.
//!
//! **A poll reads on only past what the poll before read**: while a page's last entry is no older
//! than that poll's newest server time, less [`WATERMARK_BACK_S`], nor than the watermark. Past the
//! first minute of a drive most of the list is newer than the watermark, and paging to it would
//! read [`MAX_PAGES`] every second. [`MAX_PAGES`] bounds a poll after a gap.
//!
//! **What was pushed is remembered for [`FORGET_AFTER_S`]** behind the newest server time, so a
//! reader's map holds what was heard lately, never a capture's length. An entry stamped that far
//! behind is never taken, or one the daemon still lists would be pushed again each time it is
//! forgotten, and refused as stale.
//!
//! **A server time more than [`WATERMARK_BACK_S`] behind the newest is the Pager's clock stepping
//! back**, as a time sync does. The reading starts again from that page. Every new stamp would
//! otherwise sit behind the watermark until the clock caught up, and nothing would be pushed while
//! the source reports `Running`. A smaller step costs at most that long and is left alone.
//!
//! **What an old clock stamped is not pushed as just heard.** The daemon still lists it, and pushed,
//! it would be placed where the Pager is now. Three rules tell it apart:
//!
//! - A stamp more than [`AHEAD_S`] ahead of the server time is an old clock's, whether the clock
//!   stepped back during the run or before it. The daemon can read its time just before a second
//!   begins and its list just after, so a stamp on its own clock can be a second ahead. It answers
//!   in about 0.1 s, so never two.
//! - At a step, the watermark becomes the second after the page's server time. A stamp up to that
//!   time could be either clock's, on any page, read or not.
//! - The poll that finds a step pushes nothing. A real sighting from that second is lost, and pushed
//!   when next heard.
//!
//! A reader notes an old stamp ([`Window::is_old`]), so it is still not new when the clock reaches
//! it. Heard again, the entry has a stamp on the new clock and is pushed. No page shows a step from
//! before the run, so an old stamp within the first page's own few seconds is taken as new.
//!
//! **More than [`MAX_PAGES`] full pages of old stamps leave the newly heard entries unread** until
//! the clock catches up, since the old ones sort first. That is accepted: it takes a large step, and
//! the Pager's battery-backed clock holds within a second with no network
//! (`docs/pager-findings.md` § "The clock"). Reading on would cost every poll more pages for as long
//! as the step is large. A step found during a run is logged, so its capture says so.

/// The most pages read in one poll.
pub const MAX_PAGES: usize = 4;

/// How far the watermark sits behind the first page's server time, in seconds: the stamp's whole
/// second, and one more.
pub const WATERMARK_BACK_S: i64 = 2;

/// How far behind the newest server time an entry is forgotten, in seconds.
pub const FORGET_AFTER_S: i64 = 30;

/// How far ahead of its page's server time a stamp on the same clock can be, in seconds.
pub const AHEAD_S: i64 = 1;

/// A run's place in the daemon's list (the module's `//!`). A new run starts a new one.
#[derive(Debug, Default)]
pub struct Window {
    /// Nothing stamped before it is taken. Set by the run's first page, and by the first after the
    /// clock steps back.
    watermark: Option<i64>,
    /// The newest server time seen since the watermark was set.
    newest: i64,
    /// Pages read in this poll.
    read: usize,
    /// Where this poll's paging stops: the poll before's newest server time, less
    /// [`WATERMARK_BACK_S`]. `None` until a page has been read.
    cursor: Option<i64>,
    /// Whether this poll found that the clock stepped back.
    stepped: bool,
}

impl Window {
    /// Start a poll: no page read yet, and paging stops at what the poll before read.
    pub fn begin(&mut self) {
        self.read = 0;
        self.cursor = self.watermark.map(|_| self.newest - WATERMARK_BACK_S);
        self.stepped = false;
    }

    /// The watermark, once the first page has set it, in Unix seconds.
    #[must_use]
    pub const fn watermark(&self) -> Option<i64> {
        self.watermark
    }

    /// Count a page of server time `time` as read in this poll. Gives how many seconds the clock
    /// stepped back when the page says it did: every stamp the reader remembers is then the old
    /// clock's.
    #[must_use]
    pub fn read(&mut self, time: i64) -> Option<i64> {
        self.read += 1;
        let back = self.newest - time;
        if self.watermark.is_none() || back <= WATERMARK_BACK_S {
            self.watermark.get_or_insert(time - WATERMARK_BACK_S);
            self.newest = self.newest.max(time);
            return None;
        }
        // `read` is kept, so `MAX_PAGES` still bounds this poll.
        self.watermark = Some(time + 1);
        self.newest = time;
        self.cursor = None;
        self.stepped = true;
        Some(back)
    }

    /// Whether an entry stamped `stamp` was heard during the run, and lately enough to take.
    #[must_use]
    pub fn takes(&self, stamp: i64) -> bool {
        self.watermark.is_some_and(|watermark| stamp >= watermark) && self.remembers(stamp)
    }

    /// Whether an entry stamped `stamp`, which the window takes, is to be noted and not pushed: an
    /// old clock gave the stamp, or may have.
    #[must_use]
    pub const fn is_old(&self, stamp: i64) -> bool {
        self.stepped || stamp > self.newest + AHEAD_S
    }

    /// Whether an entry pushed or noted with `stamp` is still remembered.
    #[must_use]
    pub const fn remembers(&self, stamp: i64) -> bool {
        stamp >= self.newest - FORGET_AFTER_S
    }

    /// Whether the page after `page`, of `pages`, is worth asking for in this poll: `last`, the
    /// stamp of its last entry, is no older than the watermark or the poll before's newest, there
    /// is a next page, and fewer than [`MAX_PAGES`] were read.
    #[must_use]
    pub fn next_page(&self, page: u32, pages: u32, last: Option<i64>) -> bool {
        let Some(watermark) = self.watermark else { return false };
        let since = self.cursor.map_or(watermark, |cursor| cursor.max(watermark));
        let recent = last.is_some_and(|stamp| stamp >= since);
        recent && page.saturating_add(1) < pages && self.read < MAX_PAGES
    }
}
