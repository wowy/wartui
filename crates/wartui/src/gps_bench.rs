//! `wartui gps-cold-start`, hidden — a bench probe of the bridge's GPS receiver.
//!
//! A cold start clears everything the receiver knows of the sky, so the first fix after it is the
//! case aiding is measured against. `--dump` asks for the navigation database instead, and writes
//! it straight back packed as a replay packs it, so the frame sizes, the acks and the bridge's
//! write path are known before anything depends on them.
//!
//! **One write at a time.** The bridge holds one host write and drops a write that finds it full
//! (`firmware/common/src/gps.rs`), so the probe sends the next only once the receiver has answered
//! the last, or [`ACK_WAIT`] has passed.
//!
//! It connects as `power-cycle` does, and saves nothing: no database, and no `wartui.toml`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Result, bail};
use clap::Args as ClapArgs;
use tokio::time::Instant;
use wartui_bridge::{LinkEvent, LinkHandle};
use wartui_core::ubx::{self, AidReply, Demux, MAX_PAYLOAD, ValsetReply};
use wartui_proto::link::{
    BridgeToHost, GPS_BUS_REFUSED, GPS_WRITE_MAX, GpsWriteBytes, HostToBridge,
};
use wartui_proto::mac;

use crate::status::print_fault;

/// How long the receiver has to send again after a cold start.
const RESUME_WITHIN: Duration = Duration::from_secs(5);
/// A database is complete once this passes with no new frame.
const DUMP_QUIET: Duration = Duration::from_secs(2);
/// How long the receiver has to send the database's first frame.
const DUMP_GIVE_UP: Duration = Duration::from_secs(10);
/// How long a write waits for the receiver's answers before the next goes.
const ACK_WAIT: Duration = Duration::from_secs(1);
/// The most bytes one replayed write carries: a write must finish within the bridge's 10 ms I2C
/// transaction timeout, at about 38 µs a byte.
const PACK_MAX: usize = 160;
/// The longest frame a replay sends, which the report counts past.
const WRITE_LIMIT: usize = 248;
/// A UBX frame's bytes around its payload: sync, class, id, length and checksum.
const UBX_OVERHEAD: usize = 8;
/// The P4's error when the receiver refuses a write (`firmware/p4-bridge/src/gps.rs`).
const WRITE_REFUSED: &str = "the GPS receiver refused a write";

#[derive(ClapArgs)]
pub struct Args {
    /// Poll the receiver's navigation database, report its frames, and write them back, rather
    /// than cold-start it.
    #[arg(long)]
    dump: bool,

    /// The bridge, as a device path, the board's address, or the end of it (`00:08`). Detected
    /// if omitted.
    #[arg(long, value_name = "PATH|MAC")]
    bridge: Option<String>,

    #[command(flatten)]
    link_flag: crate::config::LinkFlag,

    /// Read the remembered bridge from this file instead of the default `wartui.toml`. Never
    /// written.
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,
}

pub async fn run(args: Args) -> Result<()> {
    let (link, info) =
        super::connect_one(args.bridge.as_deref(), args.link_flag.link, args.config.as_deref())
            .await?;
    let mut probe = Probe {
        link,
        // Larger than the engine's, so a frame past its cap is counted rather than lost.
        demux: Demux::with_max_payload(usize::from(u16::MAX)),
        refused: false,
    };
    let bridge = mac::short(&info.mac).to_string();
    if args.dump { dump(&mut probe, &bridge).await } else { cold_start(&mut probe, &bridge).await }
}

async fn cold_start(probe: &mut Probe, bridge: &str) -> Result<()> {
    probe.write(&ubx::cfg_rst_cold())?;
    let queued = probe.link.queued();
    let until = Instant::now() + RESUME_WITHIN;
    while let Some(heard) = probe.next(until).await? {
        // Bytes read before the reset left the host do not show it was taken.
        if heard.gps && probe.link.written_count() >= queued {
            println!("cold-started the GPS receiver on bridge {bridge}");
            return Ok(());
        }
    }
    bail!(
        "the GPS receiver on bridge {bridge} did not answer within {}s of its cold start",
        RESUME_WITHIN.as_secs()
    )
}

async fn dump(probe: &mut Probe, bridge: &str) -> Result<()> {
    probe.write(&ubx::valset_ack_aiding())?;
    let until = Instant::now() + ACK_WAIT;
    let mut ack_aiding = None;
    while ack_aiding.is_none()
        && let Some(heard) = probe.next(until).await?
    {
        ack_aiding = heard.valset;
    }

    probe.write(&ubx::mga_dbd_poll())?;
    let polled = Instant::now();
    let mut frames = Vec::new();
    let mut last = None;
    loop {
        let until = last.map_or(polled + DUMP_GIVE_UP, |at| at + DUMP_QUIET);
        let Some(heard) = probe.next(until).await? else { break };
        for reply in heard.aid {
            if let AidReply::Dbd(frame) = reply {
                frames.push(frame);
                last = Some(Instant::now());
            }
        }
    }
    let Some(last) = last else {
        bail!(
            "the GPS receiver on bridge {bridge} sent no database within {}s of the poll",
            DUMP_GIVE_UP.as_secs()
        );
    };

    let sizes = histogram(&frames);
    let total: usize = frames.iter().map(Vec::len).sum();
    let largest = sizes.keys().next_back().copied().unwrap_or(0);
    println!("database from bridge {bridge}");
    println!("  frames      {}", frames.len());
    println!("  total       {total} B");
    println!("  largest     {largest} B");
    println!("  last frame  {:.2} s after the poll", (last - polled).as_secs_f64());
    println!("  ack aiding  {}", valset_text(ack_aiding));
    println!("  over {WRITE_LIMIT} B  {}", count_over(&sizes, WRITE_LIMIT));
    println!("  payload over {MAX_PAYLOAD} B  {}", count_over(&sizes, MAX_PAYLOAD + UBX_OVERHEAD));
    println!("  sizes");
    for (size, count) in &sizes {
        println!("    {size:>4} B  x{count}");
    }

    let packed = pack(&frames, PACK_MAX);
    let mut tally = Tally::default();
    for write in &packed.writes {
        probe.write(&write.bytes)?;
        let until = Instant::now() + ACK_WAIT;
        let mut answered = 0;
        while answered < write.messages
            && let Some(heard) = probe.next(until).await?
        {
            for reply in heard.aid {
                if let AidReply::Ack { accepted } = reply {
                    answered += 1;
                    if accepted { tally.accepted += 1 } else { tally.refused += 1 }
                }
            }
        }
        tally.unacked += write.messages.saturating_sub(answered);
    }
    println!("written back in {} writes of at most {PACK_MAX} B", packed.writes.len());
    println!("  accepted    {}", tally.accepted);
    println!("  refused     {}", tally.refused);
    println!("  unacked     {}", tally.unacked);
    if packed.unsendable > 0 {
        println!("  too long    {} (over {GPS_WRITE_MAX} B, not sent)", packed.unsendable);
    }
    let refused = if probe.refused { "yes" } else { "no" };
    println!("  bridge reported a refused write: {refused}");
    Ok(())
}

fn valset_text(reply: Option<ValsetReply>) -> &'static str {
    match reply {
        Some(ValsetReply::Accepted) => "accepted",
        Some(ValsetReply::Refused) => "refused",
        None => "no answer",
    }
}

/// Frames by whole size, smallest first.
fn histogram(frames: &[Vec<u8>]) -> BTreeMap<usize, usize> {
    let mut sizes = BTreeMap::new();
    for frame in frames {
        *sizes.entry(frame.len()).or_insert(0) += 1;
    }
    sizes
}

fn count_over(sizes: &BTreeMap<usize, usize>, limit: usize) -> usize {
    sizes.range(limit + 1..).map(|(_, count)| count).sum()
}

#[derive(Debug, Default)]
struct Tally {
    accepted: usize,
    refused: usize,
    unacked: usize,
}

/// One write of whole frames.
#[derive(Debug, PartialEq, Eq)]
struct Write {
    bytes: Vec<u8>,
    /// How many frames it carries, each answered by one ack.
    messages: usize,
}

#[derive(Debug, PartialEq, Eq)]
struct Packed {
    writes: Vec<Write>,
    /// Frames longer than a `GpsWrite` carries.
    unsendable: usize,
}

/// `frames` in order, packed whole into writes of at most `max` bytes. A frame longer than `max`
/// goes alone, and one longer than [`GPS_WRITE_MAX`] is not sent.
fn pack(frames: &[Vec<u8>], max: usize) -> Packed {
    let mut writes: Vec<Write> = Vec::new();
    let mut unsendable = 0;
    for frame in frames {
        if frame.len() > GPS_WRITE_MAX {
            unsendable += 1;
            continue;
        }
        match writes.last_mut() {
            Some(write) if write.bytes.len() + frame.len() <= max => {
                write.bytes.extend_from_slice(frame);
                write.messages += 1;
            }
            _ => writes.push(Write { bytes: frame.clone(), messages: 1 }),
        }
    }
    Packed { writes, unsendable }
}

/// What one link event said about the receiver.
#[derive(Debug, Default)]
struct Heard {
    /// Whether it carried receiver bytes.
    gps: bool,
    aid: Vec<AidReply>,
    valset: Option<ValsetReply>,
}

struct Probe {
    link: LinkHandle,
    demux: Demux,
    /// Whether the bridge said the receiver or its bus refused a write.
    refused: bool,
}

impl Probe {
    fn write(&self, bytes: &[u8]) -> Result<()> {
        let Ok(bytes) = GpsWriteBytes::from_slice(bytes) else {
            bail!("{} bytes do not fit one GPS write", bytes.len());
        };
        if let Err(error) = self.link.send_bulk(HostToBridge::GpsWrite { bytes }) {
            bail!("could not queue a GPS write: {error}");
        }
        Ok(())
    }

    /// The next link event, read for the receiver, or `None` once `until` passes. A fault is
    /// printed as it arrives.
    async fn next(&mut self, until: Instant) -> Result<Option<Heard>> {
        let Ok(event) = tokio::time::timeout_at(until, self.link.recv()).await else {
            return Ok(None);
        };
        let mut heard = Heard::default();
        match event {
            Some(LinkEvent::Message(BridgeToHost::Gps { bytes })) => {
                heard.gps = true;
                self.demux.push(
                    &bytes,
                    |_| {},
                    |packet| {
                        if let Some(reply) = packet.valset_reply() {
                            heard.valset = Some(reply);
                        } else if let Some(reply) = packet.aiding() {
                            heard.aid.push(reply);
                        }
                    },
                );
            }
            Some(LinkEvent::Message(BridgeToHost::Error { message })) => {
                if matches!(message.as_str(), WRITE_REFUSED | GPS_BUS_REFUSED) {
                    self.refused = true;
                }
                print_fault(&message);
            }
            Some(LinkEvent::Disconnected { reason, .. }) => bail!("{reason}"),
            Some(LinkEvent::Incompatible { .. }) => bail!("the bridge answered as incompatible"),
            None => bail!("the link closed"),
            Some(_) => {}
        }
        Ok(Some(heard))
    }
}

#[cfg(test)]
mod tests {
    use wartui_proto::link::GPS_WRITE_MAX;

    use super::{Packed, Write, pack};

    #[test]
    fn gps_bench_packs_frames_whole_when_several_fit_a_write() {
        let frames = [vec![1; 60], vec![2; 60], vec![3; 60], vec![4; 40]];
        let Packed { writes, unsendable } = pack(&frames, 160);
        assert_eq!(unsendable, 0);
        assert_eq!(
            writes,
            [
                Write { bytes: [vec![1; 60], vec![2; 60]].concat(), messages: 2 },
                Write { bytes: [vec![3; 60], vec![4; 40]].concat(), messages: 2 },
            ]
        );
    }

    #[test]
    fn gps_bench_sends_frame_alone_when_longer_than_pack_max() {
        let frames = [vec![1; 20], vec![2; 200], vec![3; 20]];
        let Packed { writes, .. } = pack(&frames, 160);
        let sizes: Vec<_> =
            writes.iter().map(|write| (write.bytes.len(), write.messages)).collect();
        assert_eq!(sizes, [(20, 1), (200, 1), (20, 1)]);
    }

    #[test]
    fn gps_bench_skips_frame_when_longer_than_gps_write() {
        let frames = [vec![1; 20], vec![2; GPS_WRITE_MAX + 1], vec![3; 20]];
        let Packed { writes, unsendable } = pack(&frames, 160);
        assert_eq!(unsendable, 1);
        assert_eq!(writes, [Write { bytes: [vec![1; 20], vec![3; 20]].concat(), messages: 2 }]);
    }
}
