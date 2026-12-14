//! `wartui ble-bench`, hidden — load the device's link and measure it (issue #641). Throwaway, on
//! `bench/ble-pool-mtu` alone.
//!
//! `up` and `burst` have the P4 fill its own host queue with numbered records
//! (`firmware/p4-bridge/src/bench.rs`), and count what arrives. `down` uploads random bytes into
//! the P4's node image cache, as `update-nodes` uploads an image, and aborts the session once the
//! P4 has checked their digest, which drops them: no node is sent any. The image, the pacing and
//! the transport are the product's; `--write` alone changes the size of the writes
//! (`wartui_bridge::bench`).
//!
//! Rates count 1 KB as 1,000 bytes, and leave the framing out: a record is
//! [`BENCH_RECORD_LEN`] bytes of about 1,035 on the link, an upload its image.
//!
//! Any link drop or restart of the device ends the command with an error, and so does a failed
//! check. The device's own `Log` and `Error` messages are printed as they come, the C6's chain
//! count (`firmware/p4-radio/src/bench.rs`) among them. During `up` a `Log` waits its turn in the
//! same queue as the records, so it comes seconds late.

use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Result, bail, ensure};
use clap::{Args as ClapArgs, Subcommand, ValueEnum};
use sha2::{Digest, Sha256};
use tokio::time::Instant;
use wartui_app::ops::Status;
use wartui_bridge::pace::{self, PacedSender};
use wartui_bridge::{BridgeInfo, LinkEvent, LinkHandle};
use wartui_proto::bus::{UPDATE_CHUNK, UpdateStatus};
use wartui_proto::link::{BENCH_RECORD_LEN, BenchLoad, BridgeToHost, HostToBridge, QueueId};
use wartui_proto::mac;
use wartui_proto::radio_link::update::{Sender, Stage};

use crate::config::Link;

/// The span of one rate window.
const WINDOW: Duration = Duration::from_secs(2);

/// How long the link may carry no record before a load counts as over. Past the credit resync.
const STALL: Duration = Duration::from_secs(10);

/// How long a `Status` may take. It jumps the bulk queue, so a full one delays it little.
const STATUS_WITHIN: Duration = Duration::from_secs(10);

/// How long to go on listening once a load is over, so the C6's next count arrives: it says one
/// at most 5 s after the last packet.
const LINGER: Duration = Duration::from_secs(6);

/// How often an upload looks at its timers.
const TICK: Duration = Duration::from_millis(50);

/// How far the device's clock may drift from this host's over a run before it reads as a restart.
const UPTIME_SLACK_MS: u64 = 2_000;

/// The most one upload carries: the P4's `CACHE_MAX` (`firmware/p4-bridge/src/cache.rs`).
const UPLOAD_MAX: usize = 2 * 1024 * 1024;

/// The smallest and largest write `--write` takes: what ATT MTUs of 23 and 251 carry.
const WRITE_SIZES: RangeInclusive<usize> = 20..=248;

#[derive(ClapArgs)]
pub struct Args {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Saturate the link from the device to this host, and measure what arrives.
    Up {
        /// How long the device keeps its queue full. What is queued at the end drains after it.
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u16).range(1..))]
        secs: u16,
        /// Report missing records without failing: for a C6 built to drop some of the stream.
        #[arg(long)]
        allow_loss: bool,
        #[command(flatten)]
        target: Target,
    },
    /// Have the device send a number of records at a rate, and time their arrival.
    Burst {
        /// How many records.
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
        records: u32,
        /// How many a second the device queues.
        #[arg(long, value_name = "R", value_parser = clap::value_parser!(u32).range(1..))]
        rate: u32,
        /// Report missing records without failing.
        #[arg(long)]
        allow_loss: bool,
        #[command(flatten)]
        target: Target,
    },
    /// Upload random bytes to the device's node image cache, check their digest there, and drop
    /// them.
    Down {
        /// How many bytes a pass uploads. More than the cache's 2 MiB goes in several uploads.
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
        bytes: u32,
        /// The size of the Bluetooth writes, or a range to sweep, one size a write group. The
        /// product's 179 if omitted.
        #[arg(long, value_name = "A[..B]", value_parser = parse_sizes)]
        write: Option<RangeInclusive<usize>>,
        /// Whether `--write` names a range to sweep or one size. Read off `--write` if omitted.
        #[arg(long, value_name = "PATTERN", requires = "write")]
        pattern: Option<Pattern>,
        /// How many passes.
        #[arg(long, value_name = "K", default_value_t = 1,
              value_parser = clap::value_parser!(u32).range(1..))]
        repeat: u32,
        #[command(flatten)]
        target: Target,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Pattern {
    /// Each size from A to B in turn.
    Sweep,
    /// Every write A bytes.
    Fixed,
}

#[derive(ClapArgs)]
struct Target {
    /// The device, as a serial port's path, its address, or the end of it (`00:08`). Detected
    /// if omitted.
    #[arg(long = "device", value_name = "PATH|MAC")]
    bridge: Option<String>,

    /// Which link reaches the device. Bluetooth if omitted, whatever `wartui.toml` says, but a
    /// `--device` path is always USB.
    #[arg(long, value_name = "LINK", value_parser = crate::config::link_parser())]
    link: Option<Link>,

    /// Read the remembered device from this file instead of the default `wartui.toml`. Never
    /// written.
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,

    /// Load the simulator instead of hardware, which tries the command and measures nothing.
    #[arg(long, conflicts_with_all = ["link", "bridge"])]
    sim: bool,
}

/// `--write`'s `A` or `A..B`, both ends written.
fn parse_sizes(text: &str) -> Result<RangeInclusive<usize>, String> {
    let (first, last) = text.split_once("..").unwrap_or((text, text));
    let size = |text: &str| {
        let size: usize = text.parse().map_err(|_| format!("'{text}' is not a size in bytes"))?;
        if WRITE_SIZES.contains(&size) {
            Ok(size)
        } else {
            Err(format!("{size} is outside {}..{}", WRITE_SIZES.start(), WRITE_SIZES.end()))
        }
    };
    let sizes = size(first)?..=size(last)?;
    if sizes.is_empty() { Err(format!("{text} is empty")) } else { Ok(sizes) }
}

pub async fn run(args: Args) -> Result<()> {
    match args.action {
        Action::Up { secs, allow_loss, target } => {
            load(&target, BenchLoad::Saturate { secs }, allow_loss).await
        }
        Action::Burst { records, rate, allow_loss, target } => {
            load(&target, BenchLoad::Burst { records, rate }, allow_loss).await
        }
        Action::Down { bytes, write, pattern, repeat, target } => {
            if let (Some(sizes), Some(pattern)) = (&write, pattern) {
                let single = sizes.start() == sizes.end();
                ensure!(
                    single || pattern == Pattern::Sweep,
                    "--pattern fixed takes one size: --write {}",
                    sizes.start()
                );
            }
            down(&target, usize::try_from(bytes)?, write, repeat).await
        }
    }
}

/// `n` bytes over `over`, in KB/s.
fn rate(n: u64, over: Duration) -> f64 {
    let secs = over.as_secs_f64();
    if secs > 0.0 { n as f64 / 1_000.0 / secs } else { 0.0 }
}

/// The host's clock, for a line that may be read beside another log.
fn stamp() -> String {
    chrono::Local::now().format("%H:%M:%S%.3f").to_string()
}

/// What arrived of one load.
#[derive(Debug)]
struct Tally {
    run: u8,
    records: u64,
    /// When the first and the last came.
    span: Option<(Instant, Instant)>,
    /// The number after the highest heard.
    next: u64,
    /// Numbers passed over, less those that came late.
    missing: u64,
    /// Runs of numbers passed over.
    gaps: u64,
    /// Records whose number had already been passed.
    late: u64,
    /// Whether the load's last record came.
    ended: bool,
    /// The bytes heard in each [`WINDOW`] from the first record, which starts the clock and is in
    /// none.
    windows: Vec<u64>,
}

impl Tally {
    fn new(run: u8) -> Self {
        Self {
            run,
            records: 0,
            span: None,
            next: 0,
            missing: 0,
            gaps: 0,
            late: 0,
            ended: false,
            windows: Vec::new(),
        }
    }

    /// Count the record `seq` of load `run`, heard at `now`.
    fn note(&mut self, run: u8, seq: u32, end: bool, now: Instant) {
        if run != self.run {
            return;
        }
        self.records += 1;
        self.ended |= end;
        match &mut self.span {
            None => self.span = Some((now, now)),
            Some((first, last)) => {
                *last = now;
                let at = usize::try_from((now - *first).as_millis() / WINDOW.as_millis())
                    .unwrap_or(usize::MAX - 1);
                if self.windows.len() <= at {
                    self.windows.resize(at + 1, 0);
                }
                self.windows[at] += BENCH_RECORD_LEN as u64;
            }
        }
        let seq = u64::from(seq);
        if seq < self.next {
            self.late += 1;
            self.missing = self.missing.saturating_sub(1);
        } else {
            if seq > self.next {
                self.missing += seq - self.next;
                self.gaps += 1;
            }
            self.next = seq + 1;
        }
    }

    /// From the first record to the last.
    fn took(&self) -> Duration {
        self.span.map_or(Duration::ZERO, |(first, last)| last - first)
    }

    /// The KB/s from the first record to the last, the first not counted.
    fn overall(&self) -> f64 {
        rate(self.records.saturating_sub(1) * BENCH_RECORD_LEN as u64, self.took())
    }

    /// The slowest and the fastest whole window, in KB/s.
    fn extremes(&self) -> Option<(f64, f64)> {
        // The last one is cut short by the load's end.
        let whole = self.windows.get(..self.windows.len().checked_sub(1)?)?;
        let least = rate(*whole.iter().min()?, WINDOW);
        Some((least, rate(*whole.iter().max()?, WINDOW)))
    }
}

/// What the link brought.
enum Heard {
    /// A bench record, already counted.
    Record,
    /// Anything else the command may want.
    Message(Box<BridgeToHost>),
}

/// The open link, and what is counted off it.
struct Bench {
    link: LinkHandle,
    over: Link,
    started: Instant,
    tally: Tally,
    garbled: u32,
    /// The C6's last count line.
    chain: Option<String>,
}

impl Bench {
    /// Open the link `target` names and name the device.
    async fn open(target: &Target) -> Result<Self> {
        let path = target.bridge.as_deref().is_some_and(|named| {
            matches!(crate::spec(named), wartui_bridge::spec::BridgeSpec::Path(_))
        });
        let over =
            target.link.unwrap_or(if path || target.sim { Link::Usb } else { Link::Bluetooth });
        let (link, info) = if target.sim {
            simulator().await?
        } else {
            let config = target.config.as_deref();
            crate::connect_one(target.bridge.as_deref(), Some(over), config).await?
        };
        println!(
            "device {}, firmware {}, C6 {}, {}",
            mac::short(&info.mac),
            info.version,
            info.radio.as_ref().map_or("unknown", |radio| radio.fw_version.as_str()),
            match over {
                Link::Usb if target.sim => "simulated",
                Link::Usb => "over USB",
                Link::Bluetooth => "over Bluetooth",
            }
        );
        let run = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() % 256);
        Ok(Self {
            link,
            over,
            started: Instant::now(),
            tally: Tally::new(u8::try_from(run)?),
            garbled: 0,
            chain: None,
        })
    }

    /// Take one event: print what the device says, count a record, and fail on a drop or a
    /// restart.
    fn take(&mut self, event: Option<LinkEvent>) -> Result<Option<Heard>> {
        let at = format!("{} +{:.1}s", stamp(), self.started.elapsed().as_secs_f64());
        match event {
            Some(LinkEvent::Message(BridgeToHost::BenchRecord { run, seq, end, .. })) => {
                self.tally.note(run, seq, end, Instant::now());
                Ok(Some(Heard::Record))
            }
            Some(LinkEvent::Message(BridgeToHost::Log { message })) => {
                println!("[{at}] log: {message}");
                if message.starts_with("acl ") {
                    self.chain = Some(message.to_string());
                }
                Ok(None)
            }
            Some(LinkEvent::Message(BridgeToHost::Error { message })) => {
                println!("[{at}] error: {message}");
                Ok(None)
            }
            Some(LinkEvent::Message(message)) => Ok(Some(Heard::Message(Box::new(message)))),
            Some(LinkEvent::Garbled(error)) => {
                self.garbled += 1;
                println!("[{at}] undecodable frame: {error}");
                Ok(None)
            }
            Some(LinkEvent::Again(_)) => Ok(None),
            Some(LinkEvent::Disconnected { reason, .. }) => {
                bail!("[{at}] the link dropped: {reason}")
            }
            Some(LinkEvent::Connected(info)) => {
                bail!("[{at}] the device restarted: {}", crate::last_reset_line(&info))
            }
            Some(LinkEvent::Incompatible { core, .. }) => {
                bail!("[{at}] the device came back running version {}", core.version)
            }
            None => bail!("[{at}] the link closed"),
        }
    }

    /// The next thing worth looking at, or `None` at `until`.
    async fn next(&mut self, until: Instant) -> Result<Option<Heard>> {
        loop {
            let Ok(event) = tokio::time::timeout_at(until, self.link.recv()).await else {
                return Ok(None);
            };
            if let Some(heard) = self.take(event)? {
                return Ok(Some(heard));
            }
        }
    }

    /// Print what comes until `until`.
    async fn listen(&mut self, until: Instant) -> Result<()> {
        while self.next(until).await?.is_some() {}
        Ok(())
    }

    /// A fresh `Status`, and when it came.
    async fn status(&mut self) -> Result<(Status, Instant)> {
        self.link.send_bulk(HostToBridge::GetStatus)?;
        let until = Instant::now() + STATUS_WITHIN;
        while let Some(heard) = self.next(until).await? {
            if let Heard::Message(message) = heard
                && let Some(status) = Status::from_message(*message)
            {
                return Ok((status, Instant::now()));
            }
        }
        bail!("{}", crate::status::NO_STATUS)
    }

    /// Wait for the C6's next count, over the link it counts.
    async fn linger(&mut self) -> Result<()> {
        if self.over == Link::Bluetooth {
            self.listen(Instant::now() + LINGER).await?;
        }
        Ok(())
    }

    /// Print how the device's counters moved from `before` to `after`, and fail if it restarted
    /// in between.
    fn compare(&self, before: &(Status, Instant), after: &(Status, Instant)) -> Result<()> {
        let ((was, was_at), (is, is_at)) = (before, after);
        let bulk = |status: &Status| {
            let queues = status.queues.iter();
            queues.filter(|q| q.queue == QueueId::HostBulk).map(|q| q.dropped).sum::<u32>()
        };
        let (ble_was, ble_is) = (&was.bluetooth.counters, &is.bluetooth.counters);
        let central = is.bluetooth.central.as_ref();
        println!(
            "central          {}",
            central.map_or("none".to_owned(), crate::status::central_text)
        );
        for (name, was, is) in [
            ("host-bulk drops", bulk(was), bulk(is)),
            ("resynced_bytes", ble_was.resynced_bytes, ble_is.resynced_bytes),
            ("dropped_writes", ble_was.dropped_writes, ble_is.dropped_writes),
            ("link crc_fail", was.radio_link.crc_fail, is.radio_link.crc_fail),
            ("link seq_gap", was.radio_link.seq_gap, is.radio_link.seq_gap),
            ("C6 crc_fail", was.radio_link.radio_crc_fail, is.radio_link.radio_crc_fail),
            ("C6 seq_gap", was.radio_link.radio_seq_gap, is.radio_link.radio_seq_gap),
        ] {
            println!("{name:<15}  +{} ({was} to {is})", is.wrapping_sub(was));
        }
        println!("garbled frames   {}", self.garbled);
        println!("C6 count         {}", self.chain.as_deref().unwrap_or("not heard"));
        let passed = u64::try_from((*is_at - *was_at).as_millis()).unwrap_or(u64::MAX);
        println!(
            "uptime           {} ms to {} ms, over {passed} ms here",
            was.uptime_ms, is.uptime_ms
        );
        let up = u64::from(is.uptime_ms).checked_sub(was.uptime_ms.into());
        ensure!(
            up.is_some_and(|up| up.abs_diff(passed) <= UPTIME_SLACK_MS),
            "the device's uptime does not account for the run, so a chip restarted"
        );
        Ok(())
    }
}

/// The simulator, announced.
async fn simulator() -> Result<(LinkHandle, BridgeInfo)> {
    let saved = crate::config::Bridge::default();
    let mut link = crate::open(None, Some(0), Link::Usb, crate::unsaved_memory(&saved))?;
    let wait = crate::connect_wait(Link::Usb);
    match crate::status::wait_for_ready(&mut link, Link::Usb, wait).await? {
        Some(info) => Ok((link, info)),
        None => bail!("the simulator did not start"),
    }
}

/// Run one load toward this host and report it.
async fn load(target: &Target, load: BenchLoad, allow_loss: bool) -> Result<()> {
    let mut bench = Bench::open(target).await?;
    let before = bench.status().await?;
    let asked = Instant::now();
    bench.link.send_bulk(HostToBridge::Bench { run: bench.tally.run, load })?;

    let mut until = asked + STALL;
    while !bench.tally.ended {
        match bench.next(until).await? {
            Some(Heard::Record) => until = Instant::now() + STALL,
            Some(Heard::Message(_)) => {}
            None => break,
        }
    }
    // For a load whose last record was lost, or that never started.
    if !bench.tally.ended {
        let run = bench.tally.run;
        bench.link.send_bulk(HostToBridge::Bench { run, load: BenchLoad::Stop })?;
    }
    let after = bench.status().await?;
    bench.linger().await?;

    let tally = &bench.tally;
    println!();
    println!("records          {} of {BENCH_RECORD_LEN} bytes", tally.records);
    println!("missing          {} in {} gaps, {} late", tally.missing, tally.gaps, tally.late);
    println!(
        "rate             {:.1} KB/s over {:.2} s",
        tally.overall(),
        tally.took().as_secs_f64()
    );
    match tally.extremes() {
        Some((least, most)) => println!(
            "{} s windows      {least:.1} to {most:.1} KB/s, over {}",
            WINDOW.as_secs(),
            tally.windows.len() - 1
        ),
        None => println!("{} s windows      none whole", WINDOW.as_secs()),
    }
    if let Some((first, last)) = tally.span {
        println!(
            "from the command {:.2} s to the first record, {:.2} s to the last",
            (first - asked).as_secs_f64(),
            (last - asked).as_secs_f64()
        );
    }
    bench.compare(&before, &after)?;

    ensure!(tally.records > 0, "no record arrived in {} s", STALL.as_secs());
    if !allow_loss {
        ensure!(
            tally.ended,
            "no record came for {} s, and the load's last never did",
            STALL.as_secs()
        );
        ensure!(tally.missing == 0, "{} records are missing", tally.missing);
        ensure!(bench.garbled == 0, "{} frames did not decode", bench.garbled);
    }
    println!("ok");
    Ok(())
}

/// `len` bytes of xorshift from `seed`, which is never 0.
fn random(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed | 1;
    let words = std::iter::repeat_with(|| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state.to_le_bytes()
    });
    words.flatten().take(len).collect()
}

/// How one upload went.
struct Uploaded {
    /// From `Begin` to the P4's verdict on the digest.
    took: Duration,
    /// Ops sent past one of each, for a chunk or an answer that went missing.
    resent: u64,
}

/// Upload `image`, wait for the P4 to check its digest, then end the session, which drops it.
async fn upload(bench: &mut Bench, image: &[u8]) -> Result<Uploaded> {
    let sha256: [u8; 32] = Sha256::digest(image).into();
    let mut sender = PacedSender::new(Sender::new(image, sha256, &sha256));
    let sent = std::cell::Cell::new(0u64);
    let wrap = |op| {
        sent.set(sent.get() + 1);
        HostToBridge::CacheImage(op)
    };
    let mut written = bench.link.written();
    let mut tick = tokio::time::interval(TICK);
    let began = Instant::now();
    let failed = loop {
        if sender.is_verified() {
            break None;
        }
        if let Stage::Failed(failure) = sender.stage() {
            break Some(failure);
        }
        let now = u64::try_from(began.elapsed().as_millis())?;
        sender.pump(&bench.link, now, wrap)?;
        let event = tokio::select! {
            _ = tick.tick() => continue,
            () = written.changed(), if sender.is_waiting() => continue,
            event = bench.link.recv() => event,
        };
        if let Some(Heard::Message(message)) = bench.take(event)?
            && let Some(status) = cache_status(&message)
        {
            sender.on_status(&status);
        }
    };
    let took = began.elapsed();
    let session = sender.session();
    let dropped =
        pace::abort(&mut bench.link, session, HostToBridge::CacheImage, cache_status).await;
    if let Some(failure) = failed {
        bail!("the upload failed after {:.1} s: {failure:?}", took.as_secs_f64());
    }
    ensure!(dropped, "the device did not confirm dropping the image");
    // A `Begin`, every chunk and a `Commit`.
    let needed = 2 + u64::try_from(image.len().div_ceil(UPDATE_CHUNK))?;
    Ok(Uploaded { took, resent: sent.get().saturating_sub(needed) })
}

/// The status in an answer to `CacheImage`.
fn cache_status(message: &BridgeToHost) -> Option<UpdateStatus> {
    match message {
        BridgeToHost::CacheImage(bytes) => pace::status_in(bytes),
        _ => None,
    }
}

/// Upload `bytes` random bytes `repeat` times and report each.
async fn down(
    target: &Target,
    bytes: usize,
    write: Option<RangeInclusive<usize>>,
    repeat: u32,
) -> Result<()> {
    // Before the link opens: a connection takes its write sizes as it is made.
    if let Some(sizes) = &write {
        wartui_bridge::bench::set_write_sizes(sizes.clone());
    }
    let mut bench = Bench::open(target).await?;
    let over_bluetooth = bench.over == Link::Bluetooth;
    ensure!(
        write.is_none() || over_bluetooth || target.sim,
        "--write sizes Bluetooth writes alone"
    );
    let before = bench.status().await?;
    if let (Some(sizes), Some(central)) = (&write, &before.0.bluetooth.central) {
        let most = usize::from(central.mtu.saturating_sub(3));
        ensure!(
            *sizes.end() <= most,
            "the device serves ATT MTU {}, whose writes carry at most {most} bytes",
            central.mtu
        );
    }

    let seed = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
    let mut total = (0u64, Duration::ZERO, 0u64);
    for pass in 0..repeat {
        let mut left = bytes;
        while left > 0 {
            let len = left.min(UPLOAD_MAX);
            left -= len;
            let image = random(len, seed.wrapping_add(total.0.wrapping_mul(0x9E37_79B9)));
            let Uploaded { took, resent } = upload(&mut bench, &image).await?;
            let len = u64::try_from(len)?;
            println!(
                "pass {} of {repeat}: {len} bytes in {:.2} s, {:.1} KB/s, digest ok, {resent} ops \
                 re-sent",
                pass + 1,
                took.as_secs_f64(),
                rate(len, took)
            );
            total = (total.0 + len, total.1 + took, total.2 + resent);
        }
    }
    let after = bench.status().await?;
    bench.linger().await?;

    println!();
    println!("rate             {:.1} KB/s over {} bytes", rate(total.0, total.1), total.0);
    println!("ops re-sent      {}", total.2);
    let mut unsent = Vec::new();
    if let Some(sizes) = write.filter(|_| over_bluetooth) {
        let counts: Vec<(usize, u32)> =
            sizes.map(|size| (size, wartui_bridge::bench::full_writes(size))).collect();
        unsent = counts.iter().filter(|(_, n)| *n == 0).map(|(size, _)| *size).collect();
        println!("full writes      {}", counts_text(&counts));
    }
    bench.compare(&before, &after)?;
    ensure!(unsent.is_empty(), "no full write went out of these sizes: {unsent:?}; raise --bytes");
    println!("ok");
    Ok(())
}

/// `counts` as `size x writes`, sizes in a row with the same count together.
fn counts_text(counts: &[(usize, u32)]) -> String {
    let runs = counts.chunk_by(|a, b| a.1 == b.1).filter_map(|run| {
        let ((first, n), (last, _)) = (run.first()?, run.last()?);
        Some(if first == last { format!("{first} x{n}") } else { format!("{first}-{last} x{n}") })
    });
    runs.collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_sizes_reads_one_size_or_both_ends_when_given() {
        assert_eq!(parse_sizes("179"), Ok(179..=179));
        assert_eq!(parse_sizes("182..244"), Ok(182..=244));
    }

    #[test]
    fn parse_sizes_refuses_when_a_size_is_out_of_range_or_the_range_is_empty() {
        for text in ["19", "249", "200..190", "x", "182..", ""] {
            assert!(parse_sizes(text).is_err(), "{text}");
        }
    }

    #[test]
    fn tally_counts_missing_records_and_gaps_when_numbers_skip() {
        let now = Instant::now();
        let mut tally = Tally::new(7);
        for seq in [0, 1, 4, 5, 9] {
            tally.note(7, seq, seq == 9, now);
        }
        assert_eq!((tally.records, tally.missing, tally.gaps, tally.late), (5, 5, 2, 0));
        assert!(tally.ended);
    }

    #[test]
    fn tally_takes_back_a_missing_record_when_it_comes_late() {
        let now = Instant::now();
        let mut tally = Tally::new(7);
        for seq in [0, 2, 1] {
            tally.note(7, seq, false, now);
        }
        assert_eq!((tally.missing, tally.gaps, tally.late), (0, 1, 1));
    }

    #[test]
    fn tally_skips_record_when_it_belongs_to_an_earlier_load() {
        let mut tally = Tally::new(7);
        tally.note(6, 900, true, Instant::now());
        assert_eq!((tally.records, tally.missing, tally.ended), (0, 0, false));
    }

    #[test]
    fn tally_leaves_the_last_window_out_of_the_extremes_when_it_is_cut_short() {
        let start = Instant::now();
        let mut tally = Tally::new(7);
        // The first starts the clock; then two in the first window, four in the second, one after.
        for (seq, ms) in [0, 500, 1_000, 2_100, 2_200, 2_300, 2_400, 4_100].into_iter().enumerate()
        {
            tally.note(7, u32::try_from(seq).unwrap(), false, start + Duration::from_millis(ms));
        }
        let record = BENCH_RECORD_LEN as f64 / 1_000.0;
        assert_eq!(tally.extremes(), Some((record, 2.0 * record)));
        assert!((tally.overall() - 7.0 * record / 4.1).abs() < 1e-9);
    }

    #[test]
    fn tally_has_no_extremes_when_no_window_is_whole() {
        let mut tally = Tally::new(7);
        tally.note(7, 0, false, Instant::now());
        tally.note(7, 1, true, Instant::now());
        assert_eq!(tally.extremes(), None);
    }

    #[test]
    fn counts_text_joins_sizes_when_their_counts_match() {
        assert_eq!(counts_text(&[(182, 5), (183, 5), (184, 4)]), "182-183 x5, 184 x4");
    }
}
