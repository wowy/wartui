//! `wartui sd files` — list the SD log's files on the bridge's card, pull copies of them, or
//! delete them, over the link.
//!
//! **A copy is the file's exact bytes**, saved as `DIR/NNNNNNNN.BIN`, so `wartui sd-log DIR` reads
//! it as it reads the card. Each file is written to `NNNNNNNN.BIN.part`, synced, then renamed, so
//! a pull cut short leaves no `.BIN` that looks whole. A `.part` is this command's own, and the
//! next pull overwrites it. The open file is pulled up to its size in the listing: the log goes on
//! writing past it.
//!
//! **An existing copy is refused unless `--force`.** Numbering restarts past the highest file left
//! on the card, so after a delete a new file can take an old copy's name. Refusing keeps that copy;
//! `--force` fetches the file again from the start.
//!
//! **Every file is checked before any is touched.** A number missing from the listing, or an
//! existing copy, stops the command before it pulls or deletes anything.
//!
//! **A delete asks no confirmation**, as `sd format` does not. Deleting the open file is allowed:
//! the bridge closes it first and logs on in a new file. Files go in number order, the open file
//! last, so with the log on, `--all` leaves one file behind, the new one, numbered 1.
//!
//! Each command reads a `Status` first, which says whether the card holds a volume and which file
//! the log has open. A pull shows its progress as `wartui update-nodes` does: a line redrawn in
//! place on a terminal, and a line per file otherwise.

use std::collections::BTreeSet;
use std::fs::File;
use std::io::{BufWriter, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{Args as ClapArgs, Subcommand};
use wartui_app::ops::{self, Listing, PullError, SD_DELETE_TIMEOUT};
use wartui_bridge::LinkHandle;
use wartui_proto::link::{SdFile, SdFileOutcome, SdState};

use crate::sd::{Target, card_line, connect, sd_status};
use crate::status::{link_error, print_fault};
use crate::text::{SdForm, bytes_text, sd_text};

#[derive(ClapArgs)]
#[command(args_conflicts_with_subcommands = true)]
pub struct Args {
    #[command(subcommand)]
    action: Option<Action>,

    #[command(flatten)]
    target: Target,
}

#[derive(Subcommand)]
enum Action {
    /// Save exact copies of log files, as `DIR/NNNNNNNN.BIN`, for `wartui sd-log DIR`.
    Pull {
        #[command(flatten)]
        which: Which,

        /// The directory to save into, created if missing.
        #[arg(long, value_name = "DIR", default_value = ".")]
        to: PathBuf,

        /// Fetch a file again from the start when its copy exists.
        #[arg(long)]
        force: bool,

        #[command(flatten)]
        target: Target,
    },
    /// Delete log files from the card. Asks no confirmation.
    Delete {
        #[command(flatten)]
        which: Which,

        #[command(flatten)]
        target: Target,
    },
}

/// The files a pull or a delete names.
#[derive(ClapArgs)]
#[group(required = true, multiple = false)]
struct Which {
    /// A log file, by number (`7`) or name (`00000007.BIN`, `LOG/00000007.BIN`).
    #[arg(value_name = "FILE", value_parser = parse_file)]
    files: Vec<u32>,

    /// Every file on the card.
    #[arg(long)]
    all: bool,
}

/// The number of the log file `given` names: its number, or its name with or without `LOG/`.
fn parse_file(given: &str) -> Result<u32, String> {
    let number = if given.bytes().all(|b| b.is_ascii_digit()) && (1..=8).contains(&given.len()) {
        given.parse().ok()
    } else {
        Path::new(given).file_name().and_then(crate::sd_log::log_number)
    };
    number.ok_or_else(|| {
        format!("not a log file: give its number (7) or its name (00000007.BIN), not `{given}`")
    })
}

pub async fn run(args: Args) -> Result<()> {
    let mut out = Out::stdout();
    match args.action {
        None => {
            let (mut link, _) = connect(&args.target).await?;
            list(&mut link, &mut out).await
        }
        Some(Action::Pull { which, to, force, target }) => {
            let (mut link, _) = connect(&target).await?;
            pull(&mut link, &which.picked(), &to, force, &mut out).await
        }
        Some(Action::Delete { which, target }) => {
            let (mut link, _) = connect(&target).await?;
            delete(&mut link, &which.picked(), &mut out).await
        }
    }
}

/// The files picked: every one, or those named.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Picked {
    All,
    Named(BTreeSet<u32>),
}

impl Which {
    fn picked(&self) -> Picked {
        if self.all { Picked::All } else { Picked::Named(self.files.iter().copied().collect()) }
    }
}

/// Where the command's lines go: standard output, a terminal or not, or a test's list.
struct Out {
    tty: bool,
    captured: Option<Vec<String>>,
    /// Whether a progress line is drawn and not yet ended.
    drawn: bool,
}

impl Out {
    fn stdout() -> Self {
        Self { tty: std::io::stdout().is_terminal(), captured: None, drawn: false }
    }

    /// A line that stays.
    fn line(&mut self, line: String) {
        match &mut self.captured {
            Some(lines) => lines.push(line),
            None if self.drawn => println!("\r\x1b[K{line}"),
            None => println!("{line}"),
        }
        self.drawn = false;
    }

    /// A progress line, drawn in place on a terminal and nowhere else.
    fn progress(&mut self, line: &str) {
        if self.tty && self.captured.is_none() {
            print!("\r\x1b[K{line}");
            let _ = std::io::stdout().flush();
            self.drawn = true;
        }
    }
}

/// What a `Status` says of the card: the file the log has open. Fails with the `sd card` line when
/// the card holds no volume to read.
async fn ready_card(link: &mut LinkHandle) -> Result<Option<u32>> {
    let sd = sd_status(link).await?;
    match sd {
        Some(card) if card.state == SdState::Ready => Ok(card.log.file),
        _ => bail!("sd card    {}", sd_text(sd, SdForm::Line)),
    }
}

/// The card's log files, in number order, and the file the log has open.
async fn listing(link: &mut LinkHandle) -> Result<(Vec<SdFile>, Option<u32>)> {
    let open = ready_card(link).await?;
    let no_answer = "the device did not list the log's files";
    let Listing { files, outcome } = ops::list_sd_files(link, &mut print_fault)
        .await
        .map_err(|error| link_error(error, no_answer))?;
    if outcome != SdFileOutcome::Done {
        bail!("listing the log's files: {}", outcome_text(outcome));
    }
    Ok((files, open))
}

/// `wartui sd files`: a line per file, then the total.
async fn list(link: &mut LinkHandle, out: &mut Out) -> Result<()> {
    let (files, open) = listing(link).await?;
    for file in &files {
        let mark = if Some(file.number) == open { "  open" } else { "" };
        out.line(format!("{}  {:>8}{mark}", name(file.number), bytes_text(file.size.into())));
    }
    let total: u64 = files.iter().map(|file| u64::from(file.size)).sum();
    out.line(match files.len() {
        0 => "no log files".to_owned(),
        1 => format!("1 file, {}", bytes_text(total)),
        n => format!("{n} files, {}", bytes_text(total)),
    });
    Ok(())
}

/// The files `picked` names in `files`, in the listing's number order. Fails naming every number
/// the card does not hold.
fn resolve(files: &[SdFile], picked: &Picked) -> Result<Vec<SdFile>> {
    Ok(match picked {
        Picked::All => files.to_vec(),
        Picked::Named(numbers) => {
            let missing: Vec<String> = numbers
                .iter()
                .filter(|&&number| files.iter().all(|file| file.number != number))
                .map(|&number| name(number))
                .collect();
            if !missing.is_empty() {
                bail!("not on the card: {}", missing.join(", "));
            }
            files.iter().filter(|file| numbers.contains(&file.number)).copied().collect()
        }
    })
}

/// `wartui sd files pull`: save a copy of each file `picked` names into `dir`.
async fn pull(
    link: &mut LinkHandle,
    picked: &Picked,
    dir: &Path,
    force: bool,
    out: &mut Out,
) -> Result<()> {
    let (files, _) = listing(link).await?;
    let chosen = resolve(&files, picked)?;
    if chosen.is_empty() {
        out.line("no log files".to_owned());
        return Ok(());
    }
    let existing: Vec<String> = chosen
        .iter()
        .map(|file| copy_path(dir, file.number))
        .filter(|path| path.exists())
        .map(|path| path.display().to_string())
        .collect();
    if !existing.is_empty() && !force {
        let (verb, it) = if existing.len() == 1 { ("exists", "it") } else { ("exist", "them") };
        bail!("{} already {verb}; --force fetches {it} again", existing.join(", "));
    }
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let mut failed = 0;
    for file in &chosen {
        if let Err(outcome) = pull_one(link, *file, dir, out).await? {
            out.line(format!("{}  not pulled: {}", name(file.number), outcome_text(outcome)));
            failed += 1;
        }
    }
    let pulled = chosen.len() - failed;
    out.line(format!("pulled {pulled} of {} to {}", files_text(chosen.len()), dir.display()));
    if failed > 0 {
        bail!("{} not pulled", files_text(failed));
    }
    Ok(())
}

/// Pull `file` into `dir`: through its `.part`, renamed once whole. `Err` inside is the bridge's
/// outcome when it sent no more.
async fn pull_one(
    link: &mut LinkHandle,
    file: SdFile,
    dir: &Path,
    out: &mut Out,
) -> Result<Result<(), SdFileOutcome>> {
    let path = copy_path(dir, file.number);
    let part = path.with_extension("BIN.part");
    let created = File::create(&part).with_context(|| format!("cannot create {}", part.display()));
    let mut sink = BufWriter::new(created?);
    let started = Instant::now();
    let mut drawn: Option<Instant> = None;
    let mut progress = |at: u32| {
        let now = Instant::now();
        if drawn.is_none_or(|last| now.duration_since(last) >= Duration::from_millis(250)) {
            out.progress(&progress_text(file, at, now.duration_since(started)));
            drawn = Some(now);
        }
    };
    let pulled = ops::read_sd_range(
        link,
        file.number,
        0..file.size,
        &mut sink,
        &mut progress,
        &mut print_fault,
    )
    .await;
    let outcome = match pulled {
        Ok(outcome) => outcome,
        Err(PullError::Link(error)) => {
            let no_answer = format!("the device stopped sending {}", name(file.number));
            return Err(link_error(error, &no_answer));
        }
        Err(PullError::Write(error)) => {
            return Err(error).with_context(|| format!("cannot write {}", part.display()));
        }
    };
    if outcome != SdFileOutcome::Done {
        return Ok(Err(outcome));
    }
    let written = sink.into_inner().map_err(std::io::IntoInnerError::into_error);
    let written = written.with_context(|| format!("cannot write {}", part.display()))?;
    written.sync_all().with_context(|| format!("cannot write {}", part.display()))?;
    drop(written);
    std::fs::rename(&part, &path).with_context(|| format!("cannot write {}", path.display()))?;
    out.line(pulled_text(file, started.elapsed()));
    Ok(Ok(()))
}

/// `wartui sd files delete`: delete each file `picked` names, the open file last, then show the
/// card.
async fn delete(link: &mut LinkHandle, picked: &Picked, out: &mut Out) -> Result<()> {
    let (files, open) = listing(link).await?;
    let mut chosen = resolve(&files, picked)?;
    // A stable sort: number order, the open file moved last.
    chosen.sort_by_key(|file| Some(file.number) == open);
    if chosen.is_empty() {
        out.line("no log files".to_owned());
        return Ok(());
    }
    let no_answer =
        format!("the device did not answer a delete within {}s", SD_DELETE_TIMEOUT.as_secs());
    let mut failed = 0;
    for file in &chosen {
        let deleted = ops::delete_sd_file(link, file.number, &mut print_fault).await;
        match deleted.map_err(|error| link_error(error, &no_answer))? {
            SdFileOutcome::Done => out.line(format!("deleted {}", name(file.number))),
            outcome => {
                out.line(format!("{}  not deleted: {}", name(file.number), outcome_text(outcome)));
                failed += 1;
            }
        }
    }
    out.line(card_line(link).await?);
    if failed > 0 {
        bail!("{} not deleted", files_text(failed));
    }
    Ok(())
}

/// Log file `number`'s name on the card.
fn name(number: u32) -> String {
    format!("LOG/{number:08}.BIN")
}

/// Where a copy of file `number` goes in `dir`.
fn copy_path(dir: &Path, number: u32) -> PathBuf {
    dir.join(format!("{number:08}.BIN"))
}

/// `1 file`, or `n files`.
fn files_text(n: usize) -> String {
    if n == 1 { "1 file".to_owned() } else { format!("{n} files") }
}

/// `LOG/00000007.BIN  12.3 of 64.0 MB  19%  312 KB/s`: `at` of `file` pulled `took` after it
/// started.
fn progress_text(file: SdFile, at: u32, took: Duration) -> String {
    let mb = |bytes: u32| f64::from(bytes) / (1024.0 * 1024.0);
    let percent = if file.size == 0 { 100 } else { u64::from(at) * 100 / u64::from(file.size) };
    format!(
        "{}  {:.1} of {:.1} MB  {percent:>3}%  {:>4} KB/s",
        name(file.number),
        mb(at),
        mb(file.size),
        rate(at, took)
    )
}

/// `LOG/00000007.BIN  64.0 MB in 3.2 s, 312 KB/s`: `file` pulled whole in `took`.
fn pulled_text(file: SdFile, took: Duration) -> String {
    format!(
        "{}  {} in {:.1} s, {} KB/s",
        name(file.number),
        bytes_text(file.size.into()),
        took.as_secs_f64(),
        rate(file.size, took)
    )
}

/// Whole KB/s for `bytes` in `took`, 0 for no time.
fn rate(bytes: u32, took: Duration) -> u64 {
    let secs = took.as_secs_f64();
    // Whole KB/s, from at most 4 GiB.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let rate = if secs > 0.0 { (f64::from(bytes) / secs / 1024.0) as u64 } else { 0 };
    rate
}

/// What the operator reads of a file request's `outcome`.
fn outcome_text(outcome: SdFileOutcome) -> &'static str {
    match outcome {
        SdFileOutcome::Done => "done",
        SdFileOutcome::NoCard => "no SD card",
        SdFileOutcome::NoVolume => "the SD card holds no FAT32 volume",
        SdFileOutcome::NoFile => "no such file on the card",
        SdFileOutcome::PastEnd => "the file ends before the offset asked for",
        SdFileOutcome::Gone => "the file was deleted while it was read",
        SdFileOutcome::Busy => {
            "the SD card is busy: formatting, giving way to an update, or with requests queued"
        }
        SdFileOutcome::Failed => "the SD card failed a transfer, or its volume is corrupt",
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use wartui_app::ops;
    use wartui_bridge::LinkHandle;
    use wartui_bridge::sim::{SimConfig, SimTransport};

    use super::{Out, Picked, delete, list, parse_file, pull};

    /// A simulated bridge, connected, its card formatted: the log has file 1 open.
    async fn formatted() -> LinkHandle {
        let mut link = SimTransport::new(SimConfig::default()).start().expect("the simulator");
        let ready = crate::status::wait_for_ready(
            &mut link,
            crate::config::Link::Usb,
            wartui_app::ops::REPLY_TIMEOUT,
        );
        ready.await.expect("the simulator connects").expect("in time");
        let formatted = ops::format_sd(&mut link, &mut |_| {}).await.expect("the format");
        assert_eq!(formatted, wartui_proto::link::SdFormatOutcome::Done);
        link
    }

    /// Close file 1 and open file 2, by turning the log off and on.
    async fn rotate(link: &mut LinkHandle) {
        for on in [false, true] {
            ops::set_sd_log(link, on, &mut |_| {}).await.expect("the setting");
        }
    }

    /// Lines captured, as a test reads them.
    fn captured() -> Out {
        Out { tty: false, captured: Some(Vec::new()), drawn: false }
    }

    fn lines(out: Out) -> Vec<String> {
        out.captured.expect("captured")
    }

    fn named(numbers: &[u32]) -> Picked {
        Picked::Named(numbers.iter().copied().collect::<BTreeSet<_>>())
    }

    #[tokio::test(start_paused = true)]
    async fn sd_files_cmd_lists_open_file_when_card_is_formatted() {
        let mut link = formatted().await;
        rotate(&mut link).await;
        let mut out = captured();
        list(&mut link, &mut out).await.expect("the listing");
        let lines = lines(out);
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(lines[0].starts_with("LOG/00000001.BIN  ") && !lines[0].ends_with("open"));
        assert!(lines[1].starts_with("LOG/00000002.BIN  ") && lines[1].ends_with("  open"));
        assert!(lines[2].starts_with("2 files, "), "{lines:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn sd_files_cmd_pulls_copy_sd_log_reads_when_pulling_all() {
        let mut link = formatted().await;
        rotate(&mut link).await;
        let dir = tempfile::tempdir().expect("a directory");
        let to = dir.path().join("logs");
        let mut out = captured();
        pull(&mut link, &Picked::All, &to, false, &mut out).await.expect("the pull");
        let lines = lines(out);
        assert!(lines[0].starts_with("LOG/00000001.BIN  "), "{lines:?}");
        assert!(lines[1].starts_with("LOG/00000002.BIN  "), "{lines:?}");
        assert_eq!(lines[2], format!("pulled 2 of 2 files to {}", to.display()));

        let report = crate::sd_log::report(std::slice::from_ref(&to), false).expect("it reads");
        let text = report.join("\n");
        assert!(text.contains("file 1, part 0"), "{text}");
        assert!(text.contains("file 2, part 1"), "{text}");
        assert!(text.contains("sim: line 40 of a simulated log"), "{text}");
        assert!(text.contains("closed      logging turned off"), "{text}");
        assert!(!text.contains("unreadable  "), "every record whole: {text}");
        assert!(!to.join("00000001.BIN.part").exists(), "renamed once whole");
    }

    #[tokio::test(start_paused = true)]
    async fn sd_files_cmd_refuses_existing_file_when_not_forced() {
        let mut link = formatted().await;
        let dir = tempfile::tempdir().expect("a directory");
        let copy = dir.path().join("00000001.BIN");
        std::fs::write(&copy, b"kept").expect("a copy");
        let refused = pull(&mut link, &named(&[1]), dir.path(), false, &mut captured()).await;
        let error = refused.expect_err("refused").to_string();
        assert_eq!(error, format!("{} already exists; --force fetches it again", copy.display()));
        assert_eq!(std::fs::read(&copy).expect("the copy"), b"kept", "left as it was");
    }

    #[tokio::test(start_paused = true)]
    async fn sd_files_cmd_overwrites_existing_file_when_forced() {
        let mut link = formatted().await;
        let dir = tempfile::tempdir().expect("a directory");
        let copy = dir.path().join("00000001.BIN");
        std::fs::write(&copy, b"stale").expect("a copy");
        // A `.part` left by a pull cut short is overwritten too.
        std::fs::write(dir.path().join("00000001.BIN.part"), b"cut short").expect("a part");
        pull(&mut link, &named(&[1]), dir.path(), true, &mut captured()).await.expect("the pull");
        let bytes = std::fs::read(&copy).expect("the copy");
        assert!(bytes.len() > 1024, "fetched again from the start: {} bytes", bytes.len());
        assert!(!dir.path().join("00000001.BIN.part").exists());
    }

    #[tokio::test(start_paused = true)]
    async fn sd_files_cmd_deletes_open_file_and_lists_next_when_deleting_it() {
        let mut link = formatted().await;
        rotate(&mut link).await;
        let mut out = captured();
        delete(&mut link, &named(&[2]), &mut out).await.expect("the delete");
        let deleted = lines(out);
        assert_eq!(deleted[0], "deleted LOG/00000002.BIN");
        assert!(deleted[1].starts_with("sd card    "), "{deleted:?}");

        // The log goes on in a new file, one past the highest left.
        let mut out = captured();
        list(&mut link, &mut out).await.expect("the listing");
        let listed = lines(out);
        assert!(listed[0].starts_with("LOG/00000001.BIN  ") && !listed[0].ends_with("open"));
        assert!(listed[1].starts_with("LOG/00000002.BIN  ") && listed[1].ends_with("  open"));
    }

    #[tokio::test(start_paused = true)]
    async fn sd_files_cmd_deletes_every_file_when_given_all() {
        let mut link = formatted().await;
        rotate(&mut link).await;
        rotate(&mut link).await;
        // Off, so nothing opens behind the delete.
        ops::set_sd_log(&mut link, false, &mut |_| {}).await.expect("the setting");
        let mut out = captured();
        delete(&mut link, &Picked::All, &mut out).await.expect("the delete");
        let deleted = lines(out);
        let names =
            ["deleted LOG/00000001.BIN", "deleted LOG/00000002.BIN", "deleted LOG/00000003.BIN"];
        assert_eq!(deleted[..3], names, "in number order");

        let mut out = captured();
        list(&mut link, &mut out).await.expect("the listing");
        assert_eq!(lines(out), ["no log files"]);
    }

    #[tokio::test(start_paused = true)]
    async fn sd_files_cmd_leaves_new_open_file_when_deleting_all_with_log_on() {
        let mut link = formatted().await;
        rotate(&mut link).await;
        let mut out = captured();
        delete(&mut link, &Picked::All, &mut out).await.expect("the delete");
        let deleted = lines(out);
        assert_eq!(deleted[..2], ["deleted LOG/00000001.BIN", "deleted LOG/00000002.BIN"]);

        // With the log on, the writer opens a new file behind the delete, past an empty card.
        let mut out = captured();
        list(&mut link, &mut out).await.expect("the listing");
        let listed = lines(out);
        assert_eq!(listed.len(), 2, "one file, then the total: {listed:?}");
        assert!(listed[0].starts_with("LOG/00000001.BIN  ") && listed[0].ends_with("  open"));
    }

    #[tokio::test(start_paused = true)]
    async fn sd_files_cmd_fails_naming_file_when_number_is_absent() {
        let mut link = formatted().await;
        let dir = tempfile::tempdir().expect("a directory");
        let pulled = pull(&mut link, &named(&[1, 9]), dir.path(), false, &mut captured()).await;
        assert_eq!(pulled.expect_err("missing").to_string(), "not on the card: LOG/00000009.BIN");
        assert!(!dir.path().join("00000001.BIN").exists(), "nothing pulled");

        let deleted = delete(&mut link, &named(&[9]), &mut captured()).await;
        assert_eq!(deleted.expect_err("missing").to_string(), "not on the card: LOG/00000009.BIN");
    }

    #[tokio::test(start_paused = true)]
    async fn sd_files_cmd_stops_with_card_line_when_card_holds_no_volume() {
        let mut link = SimTransport::new(SimConfig::default()).start().expect("the simulator");
        let ready =
            crate::status::wait_for_ready(&mut link, crate::config::Link::Usb, ops::REPLY_TIMEOUT);
        ready.await.expect("the simulator connects").expect("in time");
        let listed = list(&mut link, &mut captured()).await;
        assert_eq!(listed.expect_err("no volume").to_string(), "sd card    29.7 GB, not FAT32");
    }

    #[test]
    fn sd_files_cmd_parses_file_when_given_number_or_name() {
        for given in ["7", "00000007", "00000007.BIN", "00000007.bin", "LOG/00000007.BIN"] {
            assert_eq!(parse_file(given), Ok(7), "{given}");
        }
        for given in ["", "seven", "123456789", "0000007.BIN", "00000007.TXT", "LOG/", "-7"] {
            assert!(parse_file(given).is_err(), "{given} should be refused");
        }
    }
}
