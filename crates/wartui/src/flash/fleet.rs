//! `wartui flash-fleet` — one node image onto every attached ESP32-C5.
//!
//! **No bridge has to be known.** A P4 bridge's CH343 is told apart by its USB IDs, skipped and
//! never probed, so this command reads no `wartui.toml`. Every other attached Espressif native-USB
//! ESP32-C5 gets node firmware, including any other C5 board on the host: `--skip` is what keeps
//! one, and any other chip fails the cross-check below.
//!
//! **A board that fails the identity cross-check (`super`) is skipped**, neither flashed nor
//! failed, and the rest of the fleet goes ahead. So is a board with under 4 MB of flash, or that
//! does not say how much it has: the node's partition table holds two app slots and needs 4 MB.
//!
//! **Each node's `otadata` is blanked with a write of erased bytes after its image is written**,
//! so it boots the `ota_0` the image went to whatever an earlier over-the-air update chose. There
//! is no factory slot to fall back on.
//!
//! **No espflash call here runs the flasher stub.** Some C5 boards take the stub and then hang
//! until power is cut, whatever runs next, so falling back after a failure is impossible. Without
//! the stub, the ROM writes the image more slowly. `erase-region` needs the stub, which is why
//! `otadata` is blanked with a write.
//!
//! **The chip's MD5 of the image's range decides whether the image was written**, not
//! `write-bin`'s exit status. Some C5 ROM loaders refuse espflash's closing `FlashEnd { reboot:
//! true }` after a long write, although every byte landed and was verified, and espflash then
//! exits nonzero. So `espflash checksum-md5` runs after the write whatever it exited with, and a
//! hash that matches the image's carries on to the blank. A dropped port or a bad write cannot
//! match. Only the image's write is judged this way; the probe and the blank keep their exit
//! status.
//!
//! **A node counts as flashed only once it is seen to boot.** espflash's reset over the USB
//! Serial/JTAG control lines does not always take, and the old image then runs on from RAM until a
//! power cycle. After the blank, the node's port is read for a line only a boot prints: the
//! bootloader's, or the firmware's banner with this board's address (`boot.rs`). A node not
//! seen to boot gets one `espflash reset` and is watched again.

use std::fmt;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use clap::Args as ClapArgs;
use md5::{Digest as _, Md5};
use wartui_bridge::ports::{PortCandidate, SERIAL_JTAG_PID, is_ch343};
use wartui_bridge::serial::discover_ports;
use wartui_proto::mac::Mac;

use super::boot::seen_booting;
use super::{
    NODE, RELEASE_TAG, Ran, Skip, Source, blank_otadata_args, check_image, checksum_args, espflash,
    espflash_present, judge_node_flash, judge_probe, mac_arg, name, node_flash_args,
    node_probe_args, obtain, otadata_blank, parse_md5, read, reset_args, source,
};

#[derive(ClapArgs, Debug)]
pub struct Args {
    /// Leave this board alone. Repeatable.
    #[arg(long = "skip", value_name = "MAC", value_parser = mac_arg)]
    pub skip: Vec<Mac>,

    /// Flash this merged image, which holds flash from address 0 and carries
    /// `firmware/node/partitions.csv`, rather than building or downloading one.
    #[arg(long, value_name = "BIN", conflicts_with = "firmware_dir")]
    pub image: Option<PathBuf>,

    /// Build the image from the node firmware in this directory.
    #[arg(long, value_name = "DIR")]
    pub firmware_dir: Option<PathBuf>,

    /// How many boards to probe or flash at once.
    #[arg(long, value_name = "N", default_value_t = 4,
          value_parser = clap::value_parser!(u16).range(1..))]
    pub jobs: u16,

    /// Say where the image would come from and which boards would be flashed, then stop. Builds,
    /// downloads and flashes nothing.
    #[arg(long)]
    pub dry_run: bool,
}

pub fn run(args: Args) -> Result<()> {
    espflash_present()?;
    let source = source(&NODE, args.image.as_deref(), args.firmware_dir.as_deref(), RELEASE_TAG);
    println!("image  {}", source.describe(args.dry_run));

    // Everything a flash reads exists before the first probe resets a board, so a failure here
    // costs no probe report. Every board's blank write reads the one file, which lives until
    // `run` returns, and every board's checksum is compared with the image's one MD5.
    let flash = if args.dry_run {
        // A file named on the command line costs nothing to read, and a wrong one is worth
        // hearing about before the real run.
        if let Source::File(path) = &source {
            check_image(&read(path)?, NODE.chip, NODE.merged)?;
        }
        None
    } else {
        let image = NodeImage::new(obtain(&NODE, &source)?)?;
        Some((image, write_otadata_blank().context("writing the otadata blank")?))
    };

    let found = discover_ports(&wartui_desktop::SerialPorts).context("listing serial ports")?;
    let mut probe = Vec::new();
    let mut report = Vec::new();
    for verdict in select(&found, &args.skip) {
        match verdict {
            Verdict::Probe(candidate) => probe.push(candidate),
            Verdict::Skip(candidate, why) => report.push((candidate, Outcome::Skipped(why))),
        }
    }
    let jobs = usize::from(args.jobs);
    let probed = in_parallel(&probe, jobs, |candidate| {
        let expected = candidate.mac().expect("select probes only boards with an address");
        judge_probe(expected, NODE.chip, &espflash(&node_probe_args(&candidate.path)))
            .and_then(|info| judge_node_flash(&info))
    });
    let mut verified = Vec::new();
    for (candidate, judged) in probe.into_iter().zip(probed) {
        match judged {
            Ok(()) => verified.push(candidate),
            Err(why) => report.push((candidate, Outcome::Skipped(why))),
        }
    }

    let failed = match &flash {
        None => {
            report.extend(verified.into_iter().map(|c| (c, Outcome::WouldFlash)));
            0
        }
        Some((image, blank)) => {
            let flashed = in_parallel(&verified, jobs, |candidate| {
                flash_node(candidate, image, blank.path())
            });
            let failed =
                flashed.iter().filter(|outcome| !matches!(outcome, Outcome::Flashed)).count();
            report.extend(verified.into_iter().zip(flashed));
            failed
        }
    };

    if report.is_empty() {
        println!("No Espressif board or P4 bridge is attached.");
    }
    report.sort_by(|a, b| a.0.path.cmp(&b.0.path));
    for (candidate, outcome) in &report {
        println!("{:<6} {outcome}", name(candidate));
        if let Some(ran) = outcome.failed_run() {
            for line in ran.stdout.lines().chain(ran.stderr.lines()) {
                println!("         {line}");
            }
        }
    }
    ensure!(failed == 0, "{failed} board(s) failed to flash or to reboot");
    Ok(())
}

/// The merged image a run writes, with what its range on flash reads back as once written.
struct NodeImage {
    path: PathBuf,
    len: usize,
    md5: [u8; 16],
}

impl NodeImage {
    fn new(path: PathBuf) -> Result<Self> {
        let bytes = read(&path)?;
        let md5 = Md5::digest(&bytes).into();
        Ok(Self { path, len: bytes.len(), md5 })
    }
}

/// A temporary file of erased bytes the size of `otadata`, for `flash_node` to write over it.
fn write_otadata_blank() -> std::io::Result<tempfile::NamedTempFile> {
    let mut blank = tempfile::NamedTempFile::new()?;
    blank.write_all(&otadata_blank())?;
    blank.flush()?;
    Ok(blank)
}

/// How long a node has to be seen booting after each reset.
const BOOT_WAIT: Duration = Duration::from_secs(10);

/// Write the merged image and check its MD5 on the chip, overwrite `otadata` with `blank`, then
/// watch the node boot, resetting it once more if it does not.
///
/// An earlier over-the-air update leaves `otadata` pointing at whichever slot it wrote, and the
/// merged image puts the app in `ota_0`. The blank makes the bootloader boot `ota_0`, rather
/// than leaving that to how espflash writes the erased gap the image carries at 0xd000.
fn flash_node(candidate: &PortCandidate, image: &NodeImage, blank: &Path) -> Outcome {
    let address = candidate.mac().expect("select probes only boards with an address");
    let port = candidate.path.as_str();
    let written = espflash(&node_flash_args(port, &image.path));
    let checked = espflash(&checksum_args(port, image.len));
    if let Err(failed) = judge_write(written, checked, &image.md5) {
        return failed;
    }
    let blanked = espflash(&blank_otadata_args(port, NODE.chip, blank));
    if !blanked.ok {
        return Outcome::Failed(blanked);
    }
    if seen_booting(address, BOOT_WAIT) {
        return Outcome::Flashed;
    }
    let reset = espflash(&reset_args(port, NODE.chip));
    if seen_booting(address, BOOT_WAIT) { Outcome::Flashed } else { Outcome::NotRebooted(reset) }
}

/// Whether the image is on the node's flash, by `checked`, the chip's MD5 of the image's range,
/// whatever `written`, the image's `write-bin`, exited with. A write that failed is reported by
/// its own output, which says why.
fn judge_write(written: Ran, checked: Ran, image_md5: &[u8; 16]) -> Result<(), Outcome> {
    let found = checked.ok.then(|| parse_md5(&checked.stdout)).flatten();
    if found.as_ref() == Some(image_md5) {
        return Ok(());
    }
    if !written.ok {
        return Err(Outcome::Failed(written));
    }
    Err(Outcome::Unverified { checked, found })
}

/// What to do with one attached board.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Verdict {
    Probe(PortCandidate),
    Skip(PortCandidate, Skip),
}

/// Which attached boards are worth probing. Reads nothing and opens nothing.
fn select(candidates: &[PortCandidate], skips: &[Mac]) -> Vec<Verdict> {
    candidates
        .iter()
        .map(|candidate| {
            let skip = if is_ch343(candidate) {
                Some(Skip::P4Bridge)
            } else if candidate.pid != Some(SERIAL_JTAG_PID) {
                Some(Skip::NotSerialJtag(candidate.pid))
            } else if let Some(address) = candidate.mac() {
                skips.contains(&address).then_some(Skip::Operator)
            } else {
                Some(Skip::NoAddress)
            };
            match skip {
                Some(why) => Verdict::Skip(candidate.clone(), why),
                None => Verdict::Probe(candidate.clone()),
            }
        })
        .collect()
}

/// What became of one board.
enum Outcome {
    Skipped(Skip),
    WouldFlash,
    Flashed,
    /// Not seen to boot, with the backup `espflash reset`'s run.
    NotRebooted(Ran),
    Failed(Ran),
    /// Written without an error, but the chip's MD5 of the image's range, as `checksum-md5` read
    /// it, is not the image's or could not be had.
    Unverified {
        checked: Ran,
        found: Option<[u8; 16]>,
    },
}

impl Outcome {
    /// The espflash run whose full output belongs beneath this outcome's line.
    fn failed_run(&self) -> Option<&Ran> {
        match self {
            Self::Failed(ran) => Some(ran),
            Self::NotRebooted(ran) if !ran.ok => Some(ran),
            Self::Unverified { checked, .. } => Some(checked),
            _ => None,
        }
    }
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Skipped(why) => write!(f, "skipped: {why}"),
            Self::WouldFlash => f.write_str("would flash"),
            Self::Flashed => f.write_str("flashed"),
            Self::NotRebooted(ran) if ran.ok => {
                f.write_str("flashed, but not seen to reboot: power-cycle it to run the new image")
            }
            Self::NotRebooted(ran) => write!(
                f,
                "flashed, but not seen to reboot, and espflash reset failed: {}; power-cycle it \
                 to run the new image",
                ran.last_line()
            ),
            Self::Failed(ran) => write!(f, "failed: {}", ran.last_line()),
            Self::Unverified { checked, .. } if !checked.ok => {
                write!(f, "failed: espflash checksum-md5 failed: {}", checked.last_line())
            }
            Self::Unverified { found: None, .. } => {
                f.write_str("failed: espflash checksum-md5 said nothing readable")
            }
            Self::Unverified { found: Some(found), .. } => {
                let hex: String = found.iter().map(|byte| format!("{byte:02x}")).collect();
                write!(f, "failed: the flash reads back as MD5 {hex}, which is not the image's")
            }
        }
    }
}

/// `work` over every item, at most `jobs` at once, with the results in the items' order.
fn in_parallel<T: Sync, R: Send>(
    items: &[T],
    jobs: usize,
    work: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<R>>> = Mutex::new(items.iter().map(|_| None).collect());
    std::thread::scope(|scope| {
        for _ in 0..jobs.clamp(1, items.len().max(1)) {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(index) else { break };
                    let result = work(item);
                    results.lock().expect("no worker panics holding it")[index] = Some(result);
                }
            });
        }
    });
    results
        .into_inner()
        .expect("no worker panics holding it")
        .into_iter()
        .map(|result| result.expect("every item ran"))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use wartui_bridge::ports::{CH343_PID, CH343_VID, ESPRESSIF_VID, candidate};

    use super::super::normalize;
    use super::super::testing::{NODE_MAC, board, ran};
    use super::*;

    #[test]
    fn flash_fleet_skips_board_when_no_mac_is_reported() {
        let found = [board("/dev/ttyACM0", None)];
        let verdicts = select(&found, &[]);
        assert_eq!(verdicts, [Verdict::Skip(found[0].clone(), Skip::NoAddress)]);
    }

    #[test]
    fn flash_fleet_skips_board_when_named_with_skip() {
        let found = [board("/dev/ttyACM1", Some(&NODE_MAC))];
        let verdicts = select(&found, &[NODE_MAC]);
        assert_eq!(verdicts, [Verdict::Skip(found[0].clone(), Skip::Operator)]);
    }

    #[test]
    fn flash_fleet_skips_board_when_product_is_not_serial_jtag() {
        let found = [candidate("/dev/ttyACM1", Some(ESPRESSIF_VID), Some(0x0002), Some("x"))];
        let verdicts = select(&found, &[]);
        assert_eq!(verdicts, [Verdict::Skip(found[0].clone(), Skip::NotSerialJtag(Some(2)))]);
    }

    #[test]
    fn flash_fleet_skips_board_when_it_is_a_p4_bridge() {
        let p4 = candidate("/dev/ttyACM3", Some(CH343_VID), Some(CH343_PID), None);
        let verdicts = select(std::slice::from_ref(&p4), &[]);
        assert_eq!(verdicts, [Verdict::Skip(p4, Skip::P4Bridge)]);
        assert!(Skip::P4Bridge.to_string().contains("wartui flash-bridge"));
    }

    #[test]
    fn flash_fleet_skips_p4_bridge_and_probes_node_when_no_bridge_is_known() {
        let p4 = candidate("/dev/ttyACM0", Some(CH343_VID), Some(CH343_PID), Some("AAAAAAAAAA"));
        let node = board("/dev/ttyACM1", Some(&NODE_MAC));
        let verdicts = select(&[p4.clone(), node.clone()], &[]);
        assert_eq!(verdicts, [Verdict::Skip(p4, Skip::P4Bridge), Verdict::Probe(node)]);
    }

    #[test]
    fn flash_fleet_chooses_source_when_given_each_combination() {
        let image = Path::new("fw.bin");
        let dir = Path::new("fw");
        assert_eq!(source(&NODE, Some(image), None, Some("v1")), Source::File(image.to_owned()));
        assert_eq!(source(&NODE, None, Some(dir), Some("v1")), Source::Build(dir.to_owned()));
        let checkout = Source::Build(normalize(Path::new(NODE.dir)));
        assert_eq!(source(&NODE, None, None, None), checkout);
        assert_eq!(source(&NODE, None, None, Some("")), checkout);
    }

    #[test]
    fn flash_fleet_fetches_release_asset_when_built_for_a_release() {
        // The name `release.yml` publishes the node's merged image under.
        let asset = "wartui-node-fw-esp32c5.bin";
        assert_eq!(
            source(&NODE, None, None, Some("v1")),
            Source::Release { tag: "v1".to_owned(), asset }
        );
    }

    #[test]
    fn flash_fleet_shows_default_firmware_dir_without_parent_segments_when_building() {
        let Source::Build(dir) = source(&NODE, None, None, None) else { panic!("not a build") };
        assert!(dir.ends_with("firmware/node"), "{}", dir.display());
        assert!(
            !dir.components().any(|c| c == std::path::Component::ParentDir),
            "{}",
            dir.display()
        );
    }

    #[test]
    fn flash_fleet_keeps_order_and_bounds_workers_when_running_in_parallel() {
        let running = AtomicUsize::new(0);
        let most = AtomicUsize::new(0);
        let items: Vec<usize> = (0..12).collect();
        let doubled = in_parallel(&items, 3, |item| {
            let now = running.fetch_add(1, Ordering::SeqCst) + 1;
            most.fetch_max(now, Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(5));
            running.fetch_sub(1, Ordering::SeqCst);
            item * 2
        });
        assert_eq!(doubled, items.iter().map(|i| i * 2).collect::<Vec<_>>());
        assert!(most.load(Ordering::SeqCst) <= 3);
    }

    const IMAGE_MD5: [u8; 16] = [0xb7; 16];

    fn checksum(md5: &[u8; 16]) -> Ran {
        let hex: String = md5.iter().map(|byte| format!("{byte:02x}")).collect();
        ran(true, &format!("Chip type:         esp32c5 (revision v1.0)\n0x{hex}\n"))
    }

    #[test]
    fn flash_counts_image_written_when_write_fails_and_md5_matches() {
        let refused = ran(false, "Error while running FlashEnd command\n");
        assert!(judge_write(refused, checksum(&IMAGE_MD5), &IMAGE_MD5).is_ok());
        assert!(judge_write(ran(true, ""), checksum(&IMAGE_MD5), &IMAGE_MD5).is_ok());
    }

    #[test]
    fn flash_fails_node_with_write_output_when_write_fails_and_md5_differs() {
        let refused = ran(false, "Timeout while running FlashData command\n");
        let judged = judge_write(refused.clone(), checksum(&[0; 16]), &IMAGE_MD5).unwrap_err();
        assert_eq!(judged.to_string(), "failed: Timeout while running FlashData command");
        assert_eq!(judged.failed_run(), Some(&refused));
        let judged = judge_write(refused.clone(), ran(false, "x timed out\n"), &IMAGE_MD5);
        assert_eq!(judged.unwrap_err().failed_run(), Some(&refused));
    }

    #[test]
    fn flash_fails_node_on_checksum_when_write_succeeds_and_md5_differs() {
        let read_back = checksum(&[0; 16]);
        let judged = judge_write(ran(true, ""), read_back.clone(), &IMAGE_MD5).unwrap_err();
        assert_eq!(
            judged.to_string(),
            "failed: the flash reads back as MD5 00000000000000000000000000000000, which is not \
             the image's"
        );
        // The README promises the full output beneath every `failed:` line.
        assert_eq!(judged.failed_run(), Some(&read_back));
    }

    #[test]
    fn flash_fails_node_on_checksum_when_write_succeeds_and_checksum_fails_or_is_unreadable() {
        let failed = ran(false, "x timed out\n");
        let judged = judge_write(ran(true, ""), failed.clone(), &IMAGE_MD5).unwrap_err();
        assert_eq!(judged.to_string(), "failed: espflash checksum-md5 failed: x timed out");
        assert_eq!(judged.failed_run(), Some(&failed));
        let unreadable = ran(true, "Chip type:         esp32c5\n");
        let judged = judge_write(ran(true, ""), unreadable.clone(), &IMAGE_MD5).unwrap_err();
        assert_eq!(judged.to_string(), "failed: espflash checksum-md5 said nothing readable");
        assert_eq!(judged.failed_run(), Some(&unreadable));
    }

    #[test]
    fn flash_hashes_whole_image_when_reading_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("node.bin");
        std::fs::write(&path, b"abc").unwrap();
        let image = NodeImage::new(path).unwrap();
        // RFC 1321's test vector for "abc".
        let md5 = [
            0x90, 0x01, 0x50, 0x98, 0x3c, 0xd2, 0x4f, 0xb0, 0xd6, 0x96, 0x3f, 0x7d, 0x28, 0xe1,
            0x7f, 0x72,
        ];
        assert_eq!((image.len, image.md5), (3, md5));
    }

    #[test]
    fn flash_fleet_advises_power_cycle_when_node_is_not_seen_to_reboot() {
        let shown = Outcome::NotRebooted(ran(true, "")).to_string();
        assert_eq!(shown, "flashed, but not seen to reboot: power-cycle it to run the new image");
    }

    #[test]
    fn flash_fleet_names_reset_error_when_backup_reset_fails() {
        let outcome = Outcome::NotRebooted(ran(false, "Error: port busy\n"));
        assert_eq!(
            outcome.to_string(),
            "flashed, but not seen to reboot, and espflash reset failed: Error: port busy; \
             power-cycle it to run the new image"
        );
        assert!(outcome.failed_run().is_some());
    }
}
