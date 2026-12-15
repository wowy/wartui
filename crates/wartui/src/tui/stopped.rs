//! The capture that ended itself, and the box that says why.
//!
//! **An unasked end keeps the view up.** Leaving would clear the screen the operator was watching,
//! with the reason behind it, so the box holds it until they have read it. It takes only the keys
//! that quit: one pressed for something else as the box appears does not dismiss it.
//!
//! **It takes the place of every pop-up but an upload's confirm.** The others steer a capture that
//! is over. An upload is between the file and the sites, so it can still go, and its confirm is
//! drawn in the box's place and answers first. Behind the box nothing would show that it waits, and
//! no key would reach it.
//!
//! **The box stops the session too.** The capture has ended by then, and [`Stop`] waits for its last
//! batch and lets the link go, so the device is free while the box is still being read. The same
//! [`Stop`] is what every other way out waits on, so the session is stopped once, however the view
//! ended.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;

use ratatui::Frame;
use wartui_app::session::{Panicked, Session};
use wartui_core::engine::StopReason;
use wartui_core::store::StoreReport;

use super::upload::draw_confirm_modal;
use crate::text::{rows_not_saved, stop_text, thousands};

/// How a capture ended, once its session has stopped and its link has closed.
#[derive(Debug)]
pub struct End {
    /// What the store's writer did.
    pub report: StoreReport,
    /// Why the capture ended itself, if it did.
    pub reason: Option<StopReason>,
}

/// The session's stop: nothing is stopped until the first wait, and the waits after the last one
/// return at once.
pub(super) struct Stop {
    stopping: Pin<Box<dyn Future<Output = Result<End, Panicked>> + Send>>,
    end: Option<Result<End, Panicked>>,
}

impl Stop {
    pub(super) fn of(session: Session) -> Self {
        let stopping = Box::pin(async move {
            // The link it gives back closes here.
            let end = session.stop().await?;
            Ok(End { report: end.report, reason: end.reason })
        });
        Self { stopping, end: None }
    }

    /// Stop the session and wait for its last batch. Cancel-safe: a wait given up on goes on from
    /// there at the next.
    pub(super) async fn wait(&mut self) -> &Result<End, Panicked> {
        if self.end.is_none() {
            self.end = Some((&mut self.stopping).await);
        }
        self.end.as_ref().expect("just waited for")
    }

    /// [`Self::wait`], for the one who keeps what the session left.
    pub(super) async fn end(mut self) -> Result<End, Panicked> {
        match self.end {
            Some(end) => end,
            None => (&mut self.stopping).await,
        }
    }
}

/// What the box shows.
#[derive(Debug)]
pub(super) struct Stopped {
    reason: StopReason,
    /// The capture's file.
    db: PathBuf,
    /// The rows written and lost, once the session has stopped.
    saved: Option<(u64, u64)>,
}

impl Stopped {
    /// A capture at `db` that ended itself, and is not yet saved.
    pub(super) fn new(reason: StopReason, db: PathBuf) -> Self {
        Self { reason, db, saved: None }
    }

    /// Whether the session is still stopping.
    pub(super) fn saving(&self) -> bool {
        self.saved.is_none()
    }

    /// The session has stopped, leaving `report`.
    pub(super) fn saved(&mut self, report: &StoreReport) {
        self.saved = Some((report.written, report.lost()));
    }

    /// The box's lines, each within `width`: only the file's path can be longer, and it wraps.
    fn lines(&self, width: usize) -> Vec<String> {
        let mut lines = vec![stop_text(self.reason)];
        match self.saved {
            None => lines.push("saving…".to_owned()),
            Some((written, lost)) => {
                let plural = if written == 1 { "" } else { "s" };
                lines.push(format!("{} row{plural} written", thousands(written)));
                if lost > 0 {
                    lines.push(rows_not_saved(lost));
                }
            }
        }
        let path: Vec<char> = self.db.display().to_string().chars().collect();
        lines.extend(path.chunks(width.max(1)).map(|part| part.iter().collect()));
        lines.push(String::new());
        lines.push("q quit".to_owned());
        lines
    }
}

/// Draw the box over the view.
pub(super) fn draw_stopped(frame: &mut Frame<'_>, stopped: &Stopped) {
    // The borders and the margin inside them.
    let width = usize::from(frame.area().width.saturating_sub(4));
    draw_confirm_modal(frame, " capture stopped ", &stopped.lines(width));
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOW: StopReason = StopReason::LowSpace { free: 254 << 20 };

    fn stopped(reason: StopReason) -> Stopped {
        Stopped::new(reason, PathBuf::from("wartui-2026-12-14-09-30-00.db"))
    }

    fn report(written: u64, failed: u64) -> StoreReport {
        StoreReport { written, failed, ..StoreReport::default() }
    }

    #[test]
    fn stopped_box_says_saving_when_session_is_still_stopping() {
        assert_eq!(
            stopped(LOW).lines(54),
            [
                "stopped: disk nearly full, 254 MB free",
                "saving…",
                "wartui-2026-12-14-09-30-00.db",
                "",
                "q quit"
            ]
        );
    }

    #[test]
    fn stopped_box_counts_rows_written_when_saved_with_none_lost() {
        let mut stopped = stopped(LOW);
        stopped.saved(&report(48_211, 0));
        assert_eq!(
            stopped.lines(54),
            [
                "stopped: disk nearly full, 254 MB free",
                "48,211 rows written",
                "wartui-2026-12-14-09-30-00.db",
                "",
                "q quit"
            ]
        );
    }

    #[test]
    fn stopped_box_counts_rows_lost_when_saved_with_some() {
        let mut stopped = stopped(StopReason::DiskFull);
        stopped.saved(&report(1, 1_204));
        assert_eq!(
            stopped.lines(54),
            [
                "stopped: disk full",
                "1 row written",
                "1,204 rows not saved",
                "wartui-2026-12-14-09-30-00.db",
                "",
                "q quit"
            ]
        );
    }

    #[test]
    fn stopped_box_wraps_path_when_it_is_wider_than_the_box() {
        let path = "/home/operator/captures/2026/december/wartui-2026-12-14-09-30-00.db";
        let stopped = Stopped::new(LOW, PathBuf::from(path));
        let lines = stopped.lines(54);
        assert!(lines.iter().all(|line| line.chars().count() <= 54), "{lines:?}");
        assert_eq!(lines[2..lines.len() - 2].concat(), path);
    }

    #[test]
    fn stopped_box_never_says_jargon_when_shown() {
        for reason in [LOW, StopReason::DiskFull] {
            let mut stopped = stopped(reason);
            stopped.saved(&report(3, 2));
            for line in stopped.lines(54) {
                assert_eq!(crate::text::jargon_in(&line), None, "{line}");
            }
        }
    }
}
