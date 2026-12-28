//! `wartui bench` — run the simulated fleet into a store with nothing drawn, and report
//! what it cost the disk.
//!
//! The store's batching and SQLite's settings were never measured on the kind of card a
//! wardriving box boots from, where many small scattered writes cost far more than the
//! same bytes written in a few long runs. Whether a change helps can only be told by
//! measuring on that card, and a real drive is not repeatable. This runs the pipeline
//! `run` does — simulator, engine, store, started as one [`Session`] — for a fixed time against
//! a seeded world, so two builds or two settings can be compared on one device.
//!
//! The figures are only comparable if the load is the same throughout, so every node is
//! kept busy for the whole measured window, and the report proves it rather than
//! assuming it. Two things would otherwise leave nodes idle:
//!
//! - **The dedup ring.** The simulator's nodes suppress repeats through the same ring the
//!   firmware links, so a node that hears no more networks than the ring holds reports
//!   them once and goes quiet. [`busy_networks`] sizes the neighborhood from the node
//!   count so the node with the thinnest share still overflows its ring.
//! - **Joining.** A node parks until assigned, and every node that joins re-cuts the
//!   plan for all of them. [`settle`] waits for the whole fleet to hold its assignment
//!   before the clock, the kernel counters and the commit timings start.
//!
//! Every [`SAMPLE`], each sniffing node's observation count is compared with the last,
//! and a node that heard nothing in a window is counted in `idle_node_windows`. Anything
//! but zero means the run did not measure what its profile says. The Bluetooth node is
//! not among them: it sweeps nothing, so its rate is `--ble-chance` times a constant
//! rather than anything the store did, and counting it would put a number set on the
//! command line into a figure about how the fleet kept up.
//!
//! A capture that ends itself when the disk runs short fails the run rather than reporting: the
//! rates would be over a window the fleet did not fill.
//!
//! Hidden, because it is for judging changes to the store rather than for capturing.

mod io;
mod timeline;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{Args as ClapArgs, ValueEnum};
use tokio::sync::watch;
use wartui_app::disk::DiskSpace;
use wartui_app::session::{Refusal, Session, SessionConfig};
use wartui_app::settings::Settings;
use wartui_bridge::sim::{SimConfig, SimTransport};
use wartui_core::engine::Snapshot;
use wartui_core::export::{ExportFilter, wigle_csv};
use wartui_core::position::{DEFAULT_MAX_AGE, PositionChain, Tier};
use wartui_core::store::{Checkpoint, CheckpointPass, StoreConfig, open_readonly};
use wartui_core::ubx;
use wartui_proto::bus::Slot;
use wartui_proto::dedup::DEDUP_RING;
use wartui_proto::fleet::ScanMode;
use wartui_proto::plan::{ChannelPool, MAX_NODES, NUM_SCAN_CHANNELS};

use self::timeline::{Mark, Slice, Timeline};

/// How often each node's progress is checked during the measured window.
///
/// Longer than the slowest sweep a fleet of one to [`MAX_NODES`] nodes has, so a node doing its
/// job always reports something inside one.
const SAMPLE: Duration = Duration::from_secs(2);

/// How long the fleet may take to hold its assignments before the run is abandoned.
const SETTLE_TIMEOUT: Duration = Duration::from_secs(120);

/// The pool the benchmark fleet scans, which the simulated bridge holds.
///
/// Named rather than taken from the default, so the workload does not move when
/// the default does. The channel count still feeds it — `busy_networks` scales
/// on `channel_count`, and a node's sweep is as long as its share — so a run is
/// comparable with `docs/store-io-findings.md` only where that count matches.
const POOL: ChannelPool = ChannelPool::Us;

/// Sightings per address in the simulated drive.
///
/// The drive the store is sized for is two million sightings of half a million networks:
/// four to one is the ratio of the operator's own drives, and half a million is the most
/// WDGWars accepts in a day. `drive` produces about 5,750 sightings a second, so a run of
/// 350 s is one such drive.
const SIGHTINGS_PER_ADDRESS: u32 = 4;

/// A named load, so runs on different machines are comparable.
#[derive(Debug, Clone, Copy, ValueEnum, Default)]
pub enum Profile {
    /// Ten nodes in real time, scanning Wi-Fi and Bluetooth, which the bridge gives one of
    /// them: a busy street, sustained.
    #[default]
    Drive,
    /// The fleet maximum in real time, scanning the same, to find where the store stops
    /// keeping up and starts dropping.
    Burst,
}

impl Profile {
    /// Nodes, time scale and Bluetooth chance. The neighborhood follows from the
    /// node count; see [`busy_networks`].
    const fn load(self) -> (u8, f64, f64) {
        match self {
            Self::Drive => (10, 1.0, 1.0),
            Self::Burst => (MAX_NODES as u8, 1.0, 1.0),
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Drive => "drive",
            Self::Burst => "burst",
        }
    }
}

#[derive(ClapArgs, Debug)]
pub struct Args {
    /// Where to write the benchmark's database. Put it on the card being measured.
    #[arg(long, value_name = "PATH")]
    db: PathBuf,

    /// Delete the database and its `-wal` and `-shm` first. Without this an existing
    /// file is refused, since a capture holds one run.
    #[arg(long)]
    fresh: bool,

    /// How long to measure, in seconds, once the fleet is at work.
    #[arg(long, value_name = "SECONDS", default_value_t = 60)]
    duration: u64,

    /// The load to run. The flags below override its parts.
    #[arg(long, value_enum, default_value_t = Profile::Drive)]
    profile: Profile,

    /// Simulated nodes.
    #[arg(long, value_name = "N")]
    nodes: Option<u8>,

    /// Simulated time scale; 1 is real time.
    #[arg(long, value_name = "X")]
    speed: Option<f64>,

    /// Wi-Fi networks in the simulated neighborhood. By default, enough that every
    /// node overflows its dedup ring on every sweep.
    #[arg(long, value_name = "N")]
    networks: Option<u16>,

    /// Chance per advertiser slot in a scan that the Bluetooth node, the one the device picks,
    /// hears one. Such a node dwells on nothing, so its whole second is one scan with a fixed
    /// number of slots in it; zero means it reports nothing at all.
    #[arg(long, value_name = "P")]
    ble_chance: Option<f64>,

    /// Seed for the simulated neighborhood.
    #[arg(long, value_name = "N")]
    seed: Option<u64>,

    /// Sightings of a network before it gives way to a new address, as a moving fleet
    /// leaves networks behind. 4 by default; 0 keeps the neighborhood fixed.
    #[arg(long, value_name = "N")]
    sightings_per_address: Option<u32>,

    /// Also keep every frame's undecoded bytes, as `run --record-raw` does.
    #[arg(long)]
    record_raw: bool,

    /// Commit at least this often, in milliseconds.
    #[arg(long, value_name = "MS")]
    commit_interval: Option<u64>,

    /// Commit once this many rows are pending.
    #[arg(long, value_name = "ROWS")]
    commit_rows: Option<usize>,

    /// Records that may wait between the engine and the writer before dropping.
    #[arg(long, value_name = "RECORDS")]
    queue_depth: Option<usize>,

    /// SQLite page cache for the writer, in MiB.
    #[arg(long, value_name = "MIB")]
    cache_mib: Option<u32>,

    /// WAL pages before a commit checkpoints. Only SQLite's own checkpoint reads it, so it
    /// needs --inline-checkpoint: the background checkpointer turns that one off.
    #[arg(long, value_name = "PAGES", requires = "inline_checkpoint")]
    wal_autocheckpoint: Option<u32>,

    /// Page size for the new database, in bytes.
    #[arg(long, value_name = "BYTES")]
    page_size: Option<u32>,

    /// Space the store's background checkpoints at least this many milliseconds apart.
    /// They run right after a commit, and by default after every one.
    #[arg(long, value_name = "MS", conflicts_with = "inline_checkpoint")]
    checkpoint_every: Option<u64>,

    /// Truncate the WAL once it passes this many MiB, and a pass has caught up.
    #[arg(long, value_name = "MIB", default_value_t = 64, conflicts_with = "inline_checkpoint")]
    truncate_wal_mib: u64,

    /// Leave checkpoints to SQLite, inside whichever commit fills the WAL, rather than to
    /// the store's checkpoint thread. For comparison.
    #[arg(long)]
    inline_checkpoint: bool,

    /// Cut the run into slices this long, in seconds, so a long run shows when it
    /// slowed down rather than only that it did.
    #[arg(long, value_name = "SECONDS", default_value_t = 60)]
    interval: u64,

    /// Print the report as one JSON object, for tabulating repeated runs.
    #[arg(long)]
    json: bool,
}

pub async fn run(args: Args) -> Result<()> {
    let (nodes, speed, ble_chance) = args.profile.load();
    let nodes = args.nodes.unwrap_or(nodes);
    if nodes == 0 {
        bail!("--nodes must be at least 1");
    }
    if usize::from(nodes) > MAX_NODES {
        bail!("--nodes must be at most {MAX_NODES}, one per node-bus slot");
    }
    if args.interval < SAMPLE.as_secs() {
        bail!("--interval must be at least {}s, the sampling period", SAMPLE.as_secs());
    }
    // After the arguments are known to be good, so a mistyped flag does not cost the
    // file `--fresh` was about to replace.
    make_room(&args.db, args.fresh)?;
    let sim = SimConfig {
        node_count: nodes,
        speed: args.speed.unwrap_or(speed),
        wifi_networks: args.networks.unwrap_or_else(|| busy_networks(nodes, POOL)),
        ble_chance: args.ble_chance.unwrap_or(ble_chance),
        seed: args.seed.unwrap_or(SimConfig::default().seed),
        sightings_per_address: Some(args.sightings_per_address.unwrap_or(SIGHTINGS_PER_ADDRESS))
            .filter(|&n| n > 0),
        pool: POOL,
        ..SimConfig::default()
    };

    let mut store_config = StoreConfig::new(&args.db);
    if let Some(ms) = args.commit_interval {
        // At least a millisecond: a zero wait would spin the writer whenever it is idle
        // and skew the very numbers this measures.
        store_config.batch_interval = Duration::from_millis(ms.max(1));
    }
    if let Some(rows) = args.commit_rows {
        store_config.batch_rows = rows;
    }
    if let Some(depth) = args.queue_depth {
        store_config.queue_depth = depth;
    }
    store_config.cache_kib = args.cache_mib.map(|mib| mib.saturating_mul(1024));
    store_config.wal_autocheckpoint_pages = args.wal_autocheckpoint;
    store_config.page_size = args.page_size;
    store_config.timings = true;
    if args.inline_checkpoint {
        store_config.checkpoint = Checkpoint::Inline;
    } else if let Checkpoint::Background { every, truncate_at } = &mut store_config.checkpoint {
        if let Some(ms) = args.checkpoint_every {
            *every = Duration::from_millis(ms);
        }
        *truncate_at = args.truncate_wal_mib.saturating_mul(1024 * 1024);
    }

    // The directory rather than the file, which does not exist yet.
    let dir = args.db.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let device = io::Device::holding(dir);
    let mount = io::Mount::holding(dir);
    let on_battery = io::on_battery();

    let link = SimTransport::new(sim.clone()).start().context("starting the simulator")?;
    // Bluetooth, since the node the bridge gives it is the only source of addresses that never
    // dedup. A fleet of one, which the flags allow, keeps Wi-Fi: the bridge deals Bluetooth only
    // once two nodes can scan.
    let bluetooth = nodes > 1;
    let session = SessionConfig {
        // A copy, since the report names what the store was tuned with.
        store: store_config.clone(),
        space: Box::new(DiskSpace::holding(&args.db)),
        notes: Some(format!("wartui bench, profile {}", args.profile.name())),
        test_data: true,
        // The simulator stands in for the link.
        link: None,
        // Somewhere, so every row is exportable and the export timing below is of a
        // real export. Null Island, so nobody mistakes it for a place.
        position: PositionChain::new(vec![Tier::fixed(0.0, 0.0, None)], DEFAULT_MAX_AGE),
        bluetooth,
        wait_for_fix: false,
        record_raw: args.record_raw,
        recover_deaf: true,
        excluded_ssids: Vec::new(),
        gps_rate_hz: ubx::DEFAULT_RATE_HZ,
        // The simulated bridge has no receiver to aid.
        gps_aid_dir: None,
        clock_trusted: false,
        // A benchmark records no provenance.
        build: None,
        sources: Vec::new(),
        bluetooth_source: None,
    };
    let health = Box::new(wartui_desktop::health::read);
    // Its settings are saved nowhere: a benchmark remembers no bridge.
    let session = Session::start(session, link, None, Some(health), Settings::default())
        .map_err(|refused| match refused.reason {
            Refusal::Store(error) => anyhow::Error::new(error),
            // The simulator's bridge is this build's.
            Refusal::Incompatible(core) => anyhow::anyhow!("the simulator ran {}", core.version),
            Refusal::NoSpace { free } => anyhow::anyhow!("{}", crate::text::no_space_text(free)),
            // A bench always has a link, so it is never asked for a source.
            Refusal::NoSource(missing) => {
                anyhow::anyhow!("{}", crate::text::no_source_text(missing))
            }
        })
        .with_context(|| format!("creating {}", args.db.display()))?;
    let mut snapshot_rx = session.snapshots();
    let scan =
        crate::status::scan_text(if bluetooth { ScanMode::WifiBluetooth } else { ScanMode::Wifi });

    if !args.json {
        eprintln!("scanning {scan}; waiting for {nodes} nodes to take their shares ...");
    }
    let warmup = Instant::now();
    let Ok(settled) = tokio::time::timeout(
        SETTLE_TIMEOUT,
        settle(&mut snapshot_rx, usize::from(nodes), bluetooth),
    )
    .await
    else {
        let _ = session.stop().await;
        bail!(
            "the fleet did not settle within {}s; nothing was measured",
            SETTLE_TIMEOUT.as_secs()
        );
    };
    let Ok(before) = settled else {
        if let Some(reason) = session.stop().await?.reason {
            bail!("{}; nothing was measured", crate::text::stop_text(reason));
        }
        bail!("the capture stopped while the fleet was joining");
    };
    let warmup = warmup.elapsed();
    let ble_node = before
        .nodes
        .iter()
        .find(|node| node.share.is_some_and(|share| share.ble))
        .map(|node| node.state.slot);

    // Everything from here is the measured window.
    let measured_from = Instant::now();
    let wal = with_suffix(&args.db, "-wal");
    let start = mark(Duration::ZERO, &before, 0, device.as_ref(), &wal);
    let (process_before, device_before) = (start.process, start.device);
    if !args.json {
        eprintln!("benchmarking for {}s into {} ...", args.duration, args.db.display());
    }

    let (busy, slices) = watch_the_fleet(
        &snapshot_rx,
        start,
        ble_node,
        (device.as_ref(), &wal),
        measured_from,
        Duration::from_secs(args.interval),
        Duration::from_secs(args.duration),
    )
    .await;
    let last = snapshot_rx.borrow().clone();

    // Includes the final flush and the checkpoint SQLite runs when the last connection
    // closes, both of which a real capture pays too.
    let end = session.stop().await?;
    let elapsed = measured_from.elapsed();
    // A capture that ended itself ran for less than the window its rates are worked out over.
    if let Some(reason) = end.reason {
        bail!("{}; the run was cut short, so it has no figures", crate::text::stop_text(reason));
    }
    let store_report = end.report;

    let process =
        process_before.zip(io::ProcessIo::read()).map(|(before, after)| after.since(before));
    // What SQLite handed the kernel may not have reached the card yet. Syncing puts the
    // delayed writeback into this run's count rather than into whatever runs next.
    let device_io = device.as_ref().and_then(|device| {
        let _ = std::process::Command::new("sync").status();
        Some(device.stat()?.since(device_before?))
    });
    let peak_rss = io::peak_rss_kib();

    let db_bytes = std::fs::metadata(&args.db).map(|m| m.len()).ok();
    let wal_bytes = std::fs::metadata(with_suffix(&args.db, "-wal")).map(|m| m.len()).ok();

    // Last, so reading the capture back cannot count against its writing.
    let conn = open_readonly(&args.db).context("reopening the benchmark database")?;
    let observation_rows: i64 =
        conn.query_row("SELECT COUNT(*) FROM observation", [], |r| r.get(0))?;
    let exporting = Instant::now();
    let exported = wigle_csv(
        &conn,
        &ExportFilter::default(),
        &mut std::io::sink(),
        env!("CARGO_PKG_VERSION"),
    )?;
    let export_time = exporting.elapsed();
    // The high-water mark never falls, so this is the higher of the capture's peak and the
    // export's. An export that stays under the capture's peak reads the same as the capture.
    let export_peak_rss = io::peak_rss_kib();

    // The warm-up's commits are left out along with its I/O. A batch that began
    // before the window and committed inside it counts, which is one batch in hundreds.
    let batches: Vec<_> =
        store_report.batches.iter().filter(|b| b.committed_at >= measured_from).collect();
    let rows_written: u64 = batches.iter().map(|b| b.rows as u64).sum();
    let rows_dropped = store_report.lost().saturating_sub(before.store.lost());

    let timeline: Vec<Report> = slices
        .iter()
        .map(|slice| {
            let window = measured_from + slice.start..measured_from + slice.end;
            let mut commits: Vec<Duration> = batches
                .iter()
                .filter(|b| window.contains(&b.committed_at))
                .map(|b| b.commit)
                .collect();
            commits.sort_unstable();
            let seconds = slice.seconds();
            let mut row = Report::default();
            row.put("t_s", slice.end.as_secs());
            row.put("obs_per_s", ratio(slice.observations, seconds));
            row.put("rows_per_s", ratio(slice.written, seconds));
            row.put("dropped", slice.dropped);
            row.put("commits", commits.len());
            row.put("commit_p50_ms", percentile(&commits, 50).map(ms));
            row.put("commit_p99_ms", percentile(&commits, 99).map(ms));
            row.put("write_calls", slice.process.map(|p| p.write_calls));
            row.put("dev_writes", slice.device.map(|d| d.writes));
            row.put("dev_mib", slice.device.map(|d| mib(d.sectors * 512)));
            row.put(
                "dev_kib_per_write",
                slice.device.and_then(|d| ratio(d.sectors / 2, d.writes as f64)),
            );
            row.put("dev_write_ms", slice.device.map(|d| d.write_ms));
            row.put("wal_mib", slice.wal.map(mib));
            row.put("idle", slice.idle_windows);
            row
        })
        .collect();
    let timeline_table = table(&timeline);

    let mut report = Report::default();
    report.put("wartui", env!("CARGO_PKG_VERSION"));
    report.put("os", format!("{} {}", std::env::consts::OS, std::env::consts::ARCH));
    report.put("kernel", io::kernel_release());
    report.put("device", device.as_ref().map(|d| d.name.clone()));
    report.put("filesystem", mount.as_ref().map(|m| m.fstype.clone()));
    report.put("mount_options", mount.as_ref().map(|m| m.options.clone()));
    report.put("fs_options", mount.as_ref().map(|m| m.fs_options.clone()));
    report.put("on_battery", on_battery.map(|yes| if yes { "yes" } else { "no" }));
    report.put("profile", args.profile.name());
    report.put("scan", scan);
    report.put("duration_s", args.duration);

    report.put("sim_nodes", u64::from(sim.node_count));
    report.put("sim_speed", sim.speed);
    report.put("sim_networks", u64::from(sim.wifi_networks));
    report.put("sim_ble_chance", sim.ble_chance);
    report.put("sim_seed", sim.seed);
    report.put("sim_sightings_per_address", sim.sightings_per_address.map(u64::from));
    report.put("record_raw", if args.record_raw { "on" } else { "off" });

    report.put("commit_rows", store_config.batch_rows);
    report.put("commit_interval_ms", millis(store_config.batch_interval));
    report.put("queue_depth", store_config.queue_depth);
    report.put("cache_kib", store_config.cache_kib.map(u64::from));
    report.put("wal_autocheckpoint_pages", store_config.wal_autocheckpoint_pages.map(u64::from));
    report.put("page_size", store_config.page_size.map(u64::from));
    let (checkpoint, every_ms, truncate_mib) = match store_config.checkpoint {
        Checkpoint::Inline => ("inline", None, None),
        Checkpoint::Background { every, truncate_at } => {
            ("background", Some(millis(every)), Some(truncate_at / (1024 * 1024)))
        }
    };
    report.put("checkpoint", checkpoint);
    report.put("checkpoint_every_ms", every_ms);
    report.put("truncate_wal_mib", truncate_mib);

    let seconds = elapsed.as_secs_f64();
    report.put("warmup_s", warmup.as_secs_f64());
    report.put("elapsed_s", seconds);
    report.put("idle_node_windows", busy.idle_windows);
    report.put("node_obs_per_s_min", ratio(busy.slowest, seconds));
    report.put("node_obs_per_s_max", ratio(busy.fastest, seconds));
    report.put("frames", last.counters.frames.saturating_sub(before.counters.frames));
    report.put(
        "observations_heard",
        last.counters.observations.saturating_sub(before.counters.observations),
    );
    // Over the whole run, warm-up included, as the engine estimates them: within about 1%.
    report.put("unique_addresses", last.unique_wifi_aps + last.unique_ble_aps);
    report.put("rows_written", rows_written);
    report.put("rows_dropped", rows_dropped);
    report.put("rows_per_s", ratio(rows_written, seconds));

    let commits = batches.len();
    report.put("commits", commits);
    report.put("commits_per_s", ratio(commits as u64, seconds));
    report.put("rows_per_commit", ratio(rows_written, commits as f64));
    let mut batch_times: Vec<Duration> = batches.iter().map(|b| b.batch).collect();
    let mut commit_times: Vec<Duration> = batches.iter().map(|b| b.commit).collect();
    for (name, times) in [("batch", &mut batch_times), ("commit", &mut commit_times)] {
        times.sort_unstable();
        for (label, p) in [("p50", 50), ("p95", 95), ("p99", 99), ("max", 100)] {
            report.put_owned(format!("{name}_ms_{label}"), percentile(times, p).map(ms));
        }
    }

    report.put("write_syscalls", process.map(|p| p.write_calls));
    report.put("write_mib", process.map(|p| mib(p.written)));
    report.put("storage_write_mib", process.map(|p| mib(p.storage_bytes)));

    report.put("device_writes", device_io.map(|d| d.writes));
    report.put("device_write_mib", device_io.map(|d| mib(d.sectors * 512)));
    report
        .put("device_kib_per_write", device_io.and_then(|d| ratio(d.sectors / 2, d.writes as f64)));
    report.put("device_write_ms", device_io.map(|d| d.write_ms));
    report.put("device_flushes", device_io.and_then(|d| d.flushes));
    report.put("peak_rss_mib", peak_rss.map(|kib| mib(kib * 1024)));

    report.put("db_mib", db_bytes.map(mib));
    report.put("wal_mib", wal_bytes.map(mib));
    report.put("observation_rows", u64::try_from(observation_rows).unwrap_or(0));
    report.put("export_rows", exported.rows);
    // Only the measured window's, like the commits.
    let in_window = |passes: &[CheckpointPass]| -> Vec<Duration> {
        let mut took: Vec<Duration> = passes
            .iter()
            .filter(|pass| pass.finished_at >= measured_from)
            .map(|pass| pass.took)
            .collect();
        took.sort_unstable();
        took
    };
    let passes = in_window(&store_report.checkpoints.passes);
    report.put("checkpoint_passes", passes.len());
    report.put("checkpoint_ms_p50", percentile(&passes, 50).map(ms));
    report.put("checkpoint_ms_p99", percentile(&passes, 99).map(ms));
    report.put("checkpoint_ms_max", percentile(&passes, 100).map(ms));
    let truncations = in_window(&store_report.checkpoints.truncations);
    report.put("wal_truncations", truncations.len());
    report.put("wal_truncation_ms_max", percentile(&truncations, 100).map(ms));
    // Passes that could not copy everything, for want of a lock or outrun by commits.
    let behind = store_report
        .checkpoints
        .passes
        .iter()
        .filter(|pass| pass.finished_at >= measured_from)
        .filter(|pass| pass.busy || pass.copied < pass.frames)
        .count();
    report.put("checkpoints_behind", behind);
    // Sampled every couple of seconds, so a peak between samples is missed.
    report.put("wal_peak_mib", slices.iter().filter_map(|slice| slice.wal).max().map(mib));
    report.put("export_ms", ms(export_time));
    report.put("export_peak_rss_mib", export_peak_rss.map(|kib| mib(kib * 1024)));
    report.put("interval_s", args.interval);
    report.put("timeline", Value::List(timeline));

    if args.json {
        println!("{}", report.json());
    } else {
        print!("{}", report.human());
        println!();
        println!(
            "Every {}s. Device figures trail the store by the kernel's writeback delay.",
            args.interval
        );
        print!("{timeline_table}");
        println!();
        if busy.idle_windows > 0 {
            println!(
                "WARNING: {} node-windows of {}s heard nothing, so the fleet was not busy \
                 throughout. Raise --networks or lower --nodes.",
                busy.idle_windows,
                SAMPLE.as_secs()
            );
        }
        println!("— is SQLite's default, or a counter this system does not keep.");
        if device_io.is_some() {
            println!(
                "Device counters include every other writer on {}; compare medians of 3+ runs.",
                device.as_ref().map_or("the device", |d| d.name.as_str())
            );
        } else {
            println!("No kernel I/O counters here; they are read from Linux's /proc and /sys.");
        }
    }
    Ok(())
}

/// Enough networks that every node hears more than its dedup ring holds, on every sweep.
///
/// Past that point a node re-reports everything it hears each sweep, not merely the
/// overflow: eviction is oldest-inserted and a node sweeps in the same order every time,
/// so each address it reports evicts exactly the one it will come to next. At or below
/// it, a node reports its share once and falls silent.
///
/// Networks are scattered over the whole scan table but the plan deals only the pool,
/// round-robin, so the node to size for is the one holding the fewest channels. Half as
/// much again as the ring covers a thin draw of networks on that node's channels.
fn busy_networks(nodes: u8, pool: ChannelPool) -> u16 {
    let fewest = usize::from((pool.channel_count() / u16::from(nodes.max(1))).max(1));
    let per_channel = (DEDUP_RING * 3 / 2).div_ceil(fewest);
    u16::try_from(per_channel * usize::from(NUM_SCAN_CHANNELS)).unwrap_or(u16::MAX)
}

/// Wait until the fleet is at work, and return the snapshot it was at work in.
///
/// At work means every node has been heard, holds the share the bridge's plan gives it, as
/// its heartbeat's epoch shows, and has reported a sighting; and, when `bluetooth`, one node
/// holds the scan. Nodes join one at a time and each join re-cuts every share, so nothing
/// short of the whole fleet holding the plan will do.
///
/// A sighting is not asked of the Bluetooth node. Its only sightings are advertisers, at
/// a rate `--ble-chance` sets and may set to zero, so waiting for one would wait out the
/// timeout and abort a run the flags allow. Holding the scan is what settled means for
/// it, which is the same evidence for the same thing: the assignment arrived.
async fn settle(
    snapshots: &mut watch::Receiver<Arc<Snapshot>>,
    nodes: usize,
    bluetooth: bool,
) -> Result<Arc<Snapshot>, watch::error::RecvError> {
    let settled = snapshots
        .wait_for(|snapshot| {
            snapshot.nodes.len() == nodes
                && snapshot.nodes.iter().any(|node| node.share.is_some_and(|s| s.ble)) == bluetooth
                && snapshot.nodes.iter().all(|node| {
                    // The Bluetooth node on its own terms: its whole job is the scan, so
                    // holding it is what "settled" looks like for it.
                    let scanner = node.share.is_some_and(|share| share.ble);
                    node.adopted && (node.state.observations > 0 || scanner)
                })
        })
        .await?;
    Ok(Arc::clone(&settled))
}

/// How busy the fleet stayed over the measured window.
///
/// Every figure is over the sniffing nodes only; [`watch_the_fleet`] says why.
#[derive(Debug, Default)]
struct Busy {
    /// Windows of [`SAMPLE`] in which a node reported nothing, summed over nodes.
    idle_windows: u64,
    /// Observations from the least productive node.
    slowest: u64,
    /// Observations from the most productive node.
    fastest: u64,
}

/// Sleep out the measured window, checking every [`SAMPLE`] that each node is still
/// reporting, and cutting the run into slices of `every`.
///
/// The Bluetooth node is left out of every figure [`Busy`] carries. It sweeps nothing, so
/// what it reports is `--ble-chance` of a fixed number of slots a second whatever the
/// store is doing: it is never the node that stopped keeping up, and it is always the
/// slowest, which would leave `node_obs_per_s_min` describing a number off the command
/// line rather than the thinnest Wi-Fi share.
async fn watch_the_fleet(
    snapshots: &watch::Receiver<Arc<Snapshot>>,
    start: Mark,
    ble_node: Option<Slot>,
    (device, wal): (Option<&io::Device>, &Path),
    measured_from: Instant,
    every: Duration,
    duration: Duration,
) -> (Busy, Vec<Slice>) {
    let counts = |snapshot: &Snapshot| -> HashMap<Slot, u64> {
        snapshot
            .nodes
            .iter()
            .filter(|node| Some(node.state.slot) != ble_node)
            .map(|node| (node.state.slot, node.state.observations))
            .collect()
    };
    let first = counts(&snapshots.borrow());
    let mut previous = first.clone();
    let mut busy = Busy::default();
    let mut timeline = Timeline::new(every, start);
    let mut latest = start;

    let deadline = tokio::time::Instant::now() + duration;
    loop {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            break;
        }
        let step = SAMPLE.min(deadline - now);
        tokio::time::sleep(step).await;
        let snapshot = Arc::clone(&snapshots.borrow());
        // The caller fails the run, so there is nothing to wait out.
        if snapshot.stopping.is_some() {
            break;
        }
        let current = counts(&snapshot);
        // A trailing sliver shorter than a sweep would accuse a node doing its job.
        if step == SAMPLE {
            busy.idle_windows += first
                .keys()
                .filter(|&mac| current.get(mac).copied().unwrap_or(0) <= previous[mac])
                .count() as u64;
        }
        previous = current;
        latest = mark(measured_from.elapsed(), &snapshot, busy.idle_windows, device, wal);
        timeline.sample(latest);
    }

    let totals = first.iter().map(|(mac, &from)| previous[mac].saturating_sub(from));
    busy.slowest = totals.clone().min().unwrap_or(0);
    busy.fastest = totals.max().unwrap_or(0);
    (busy, timeline.finish(latest))
}

/// The run's cumulative counters as they stand, for the [`Timeline`].
fn mark(
    at: Duration,
    snapshot: &Snapshot,
    idle_windows: u64,
    device: Option<&io::Device>,
    wal: &Path,
) -> Mark {
    Mark {
        at,
        observations: snapshot.counters.observations,
        written: snapshot.store.written,
        dropped: snapshot.store.lost(),
        idle_windows,
        process: io::ProcessIo::read(),
        device: device.and_then(io::Device::stat),
        wal: std::fs::metadata(wal).map(|m| m.len()).ok(),
    }
}

/// Refuse to reuse a database unless told to, and clear it out when told.
fn make_room(db: &Path, fresh: bool) -> Result<()> {
    if !fresh {
        if db.exists() {
            bail!(
                "{} already exists; pass --fresh to replace it, since a capture holds one run",
                db.display()
            );
        }
        return Ok(());
    }
    for path in [db.to_path_buf(), with_suffix(db, "-wal"), with_suffix(db, "-shm")] {
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("removing {}", path.display())),
        }
    }
    Ok(())
}

/// SQLite's companion files are the database's name with a suffix, not an extension.
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// The nearest-rank percentile of an already sorted list.
fn percentile(sorted: &[Duration], p: usize) -> Option<Duration> {
    let rank = (sorted.len() * p).div_ceil(100).max(1);
    sorted.get(rank - 1).copied()
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

#[allow(clippy::cast_precision_loss)]
fn mib(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

#[allow(clippy::cast_precision_loss)]
fn ratio(count: u64, per: f64) -> Option<f64> {
    (per > 0.0).then_some(count as f64 / per)
}

/// One benchmark's figures, in order, rendered either for a person or for `jq`.
#[derive(Debug, Default)]
struct Report(Vec<(String, Value)>);

#[derive(Debug)]
enum Value {
    Count(u64),
    Real(f64),
    Text(String),
    Absent,
    /// Rows of their own, such as the timeline: an array in JSON, and left for
    /// [`table`] in the human report, which cannot fit them on one line.
    List(Vec<Report>),
}

impl Value {
    /// A scalar for a person to read. Lists render as a [`table`] instead.
    fn human(&self) -> String {
        match self {
            Self::Count(n) => n.to_string(),
            Self::Real(n) => format!("{n:.2}"),
            Self::Text(s) => s.clone(),
            Self::Absent | Self::List(_) => "—".to_owned(),
        }
    }
}

impl From<u64> for Value {
    fn from(n: u64) -> Self {
        Self::Count(n)
    }
}

impl From<usize> for Value {
    fn from(n: usize) -> Self {
        Self::Count(u64::try_from(n).unwrap_or(u64::MAX))
    }
}

impl From<f64> for Value {
    fn from(n: f64) -> Self {
        if n.is_finite() { Self::Real(n) } else { Self::Absent }
    }
}

impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Self::Text(s.to_owned())
    }
}

impl From<String> for Value {
    fn from(s: String) -> Self {
        Self::Text(s)
    }
}

impl<T: Into<Self>> From<Option<T>> for Value {
    fn from(value: Option<T>) -> Self {
        value.map_or(Self::Absent, Into::into)
    }
}

impl Report {
    fn put(&mut self, key: &str, value: impl Into<Value>) {
        self.put_owned(key.to_owned(), value);
    }

    fn put_owned(&mut self, key: String, value: impl Into<Value>) {
        self.0.push((key, value.into()));
    }

    /// The scalars, one to a line. Lists are left out; see [`table`].
    fn human(&self) -> String {
        let scalars = || self.0.iter().filter(|(_, value)| !matches!(value, Value::List(_)));
        let width = scalars().map(|(key, _)| key.len()).max().unwrap_or(0);
        let mut out = String::new();
        for (key, value) in scalars() {
            let _ = writeln!(out, "{key:width$}  {}", value.human());
        }
        out
    }

    fn json(&self) -> String {
        let fields: Vec<String> = self
            .0
            .iter()
            .map(|(key, value)| {
                let value = match value {
                    Value::Count(n) => n.to_string(),
                    Value::Real(n) => format!("{n:.3}"),
                    Value::Text(s) => json_string(s),
                    Value::Absent => "null".to_owned(),
                    Value::List(rows) => {
                        format!("[{}]", rows.iter().map(Self::json).collect::<Vec<_>>().join(","))
                    }
                };
                format!("{}:{value}", json_string(key))
            })
            .collect();
        format!("{{{}}}", fields.join(","))
    }
}

/// Rows of the same shape as a right-aligned table, headed by the first row's keys.
fn table(rows: &[Report]) -> String {
    let Some(first) = rows.first() else { return String::new() };
    let cells: Vec<Vec<String>> =
        rows.iter().map(|row| row.0.iter().map(|(_, value)| value.human()).collect()).collect();
    let widths: Vec<usize> = first
        .0
        .iter()
        .enumerate()
        .map(|(i, (key, _))| {
            cells
                .iter()
                .filter_map(|row| row.get(i))
                .map(|c| c.chars().count())
                .fold(key.len(), usize::max)
        })
        .collect();
    let line = |items: Vec<&str>| {
        let padded: Vec<String> =
            items.iter().zip(&widths).map(|(item, &width)| format!("{item:>width$}")).collect();
        padded.join("  ")
    };
    let mut out = String::new();
    let _ = writeln!(out, "{}", line(first.0.iter().map(|(key, _)| key.as_str()).collect()));
    for row in &cells {
        let _ = writeln!(out, "{}", line(row.iter().map(String::as_str).collect()));
    }
    out
}

fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if u32::from(c) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use wartui_proto::dedup::DEDUP_RING;
    use wartui_proto::plan::{ChannelPool, NUM_SCAN_CHANNELS};

    use super::{MAX_NODES, Report, Value, busy_networks, percentile, table};

    fn slice(t_s: u64, rows_per_s: f64, device_writes: Option<u64>) -> Report {
        let mut row = Report::default();
        row.put("t_s", t_s);
        row.put("rows_per_s", rows_per_s);
        row.put("dev_writes", device_writes);
        row
    }

    #[test]
    fn report_formats_timeline_as_json_array_and_human_table_when_rendered() {
        let mut report = Report::default();
        report.put("rows", 12u64);
        report
            .put("timeline", Value::List(vec![slice(60, 11402.5, None), slice(120, 9.0, Some(7))]));

        assert_eq!(
            report.json(),
            concat!(
                r#"{"rows":12,"timeline":["#,
                r#"{"t_s":60,"rows_per_s":11402.500,"dev_writes":null},"#,
                r#"{"t_s":120,"rows_per_s":9.000,"dev_writes":7}]}"#
            )
        );
        assert_eq!(report.human(), "rows  12\n", "the table is printed on its own");

        let rows = [slice(60, 11402.5, None), slice(120, 9.0, Some(7))];
        assert_eq!(
            table(&rows),
            concat!(
                "t_s  rows_per_s  dev_writes\n",
                " 60    11402.50           —\n",
                "120        9.00           7\n",
            )
        );
    }

    #[test]
    fn busy_networks_calculates_network_density_exceeding_dedup_capacity_when_sizing_fleet() {
        for pool in [ChannelPool::Us, ChannelPool::Eu, ChannelPool::All] {
            for nodes in 1..=u8::try_from(MAX_NODES).unwrap() {
                let per_channel =
                    usize::from(busy_networks(nodes, pool)) / usize::from(NUM_SCAN_CHANNELS);
                // Rounded down, as the dealer does to the node with the fewest.
                let fewest = usize::from(pool.channel_count() / u16::from(nodes));
                assert!(
                    per_channel * fewest > DEDUP_RING,
                    "{nodes} nodes on {pool:?}: {per_channel} a channel over {fewest} channels"
                );
            }
        }
    }

    #[test]
    fn percentile_computes_nearest_rank_value_when_given_durations() {
        let times: Vec<Duration> = (1..=10).map(Duration::from_millis).collect();
        assert_eq!(percentile(&times, 50), Some(Duration::from_millis(5)));
        assert_eq!(percentile(&times, 95), Some(Duration::from_millis(10)));
        assert_eq!(percentile(&times, 100), Some(Duration::from_millis(10)));
        assert_eq!(percentile(&[], 50), None);
    }

    #[test]
    fn report_formats_json_with_nulls_when_optional_metrics_are_unmeasured() {
        let mut report = Report::default();
        report.put("device", Some("mmcblk0p2"));
        report.put("kernel", None::<String>);
        report.put("rows", 12u64);
        report.put("rate", 1.5);
        report.put("note", "say \"hi\"\n");
        // Built rather than typed, so the escape under test is not itself an escape
        // the source file has to survive.
        let newline = format!("{}u000a", '\\');
        assert_eq!(
            report.json(),
            format!(
                r#"{{"device":"mmcblk0p2","kernel":null,"rows":12,"rate":1.500,"note":"say \"hi\"{newline}"}}"#
            )
        );
    }
}
