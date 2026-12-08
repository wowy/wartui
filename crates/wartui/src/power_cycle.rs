//! `wartui power-cycle` — switch one node off and on through the carrier board.
//!
//! The carrier's I/O expander switches each node's power, so a hung node comes back without
//! anyone reaching for it. The bridge is resolved to one board as `wartui reset` resolves it
//! (`reset::board_to_reset`), since a sweep asks whichever bridge answers first. Its `Ready`
//! names the board, which decides what `--slot` takes: the silk names, `N1` to `Nn`. A bridge
//! with no carrier, which switches no power, and a name the board does not take are refused
//! before anything is sent.
//!
//! A node with its own USB plugged in stays powered through a cycle, since USB feeds it past
//! the carrier's switch.

use std::path::PathBuf;

use anyhow::{Result, bail};
use clap::Args as ClapArgs;
use wartui_app::ops::{self, POWER_CYCLE_TIMEOUT};
use wartui_core::engine::{NO_CARRIER, power_cycled_text};
use wartui_proto::bus::{NodeBoard, Slot};
use wartui_proto::link::PowerOutcome;
use wartui_proto::mac;

use crate::status::{link_error, print_fault};

#[derive(ClapArgs)]
pub struct Args {
    /// The node, by the name the fleet table shows: `N3` on a carrier.
    #[arg(long, value_name = "NAME")]
    slot: String,

    /// The device, as a serial port's path, its address, or the end of it (`00:08`). Detected
    /// if omitted.
    #[arg(long = "device", value_name = "PATH|MAC")]
    bridge: Option<String>,

    #[command(flatten)]
    link_flag: crate::config::LinkFlag,

    /// Read the remembered device from this file instead of the default `wartui.toml`. A file
    /// that does not load is no device remembered. Never written; see
    /// `crates/wartui/README.md` § "Config file".
    #[arg(long, value_name = "PATH")]
    config: Option<PathBuf>,
}

pub async fn run(args: Args) -> Result<()> {
    let (mut link, info) =
        super::connect_one(args.bridge.as_deref(), args.link_flag.link, args.config.as_deref())
            .await?;
    let board = info.node_board;
    let slot = slot_for(board, &args.slot).map_err(anyhow::Error::msg)?;

    println!("power-cycling {} on device {}", board.label(slot), mac::full(&info.mac));
    let no_answer = format!("the device did not answer within {}s", POWER_CYCLE_TIMEOUT.as_secs());
    let outcome = ops::power_cycle(&mut link, slot, &mut print_fault)
        .await
        .map_err(|error| link_error(error, &no_answer))?;
    let text = power_cycled_text(board, slot, outcome);
    if outcome != PowerOutcome::Done {
        bail!("{text}");
    }
    println!("{text}");
    Ok(())
}

/// The slot `name` means on `board`, or why it is refused: a bridge with no carrier switches no
/// power, and a carrier takes only the names it drives.
fn slot_for(board: NodeBoard, name: &str) -> Result<Slot, String> {
    crate::text::carrier_slot_named(board, name, NO_CARRIER)
}

#[cfg(test)]
mod tests {
    use wartui_proto::bus::{NodeBoard, Slot};

    use super::slot_for;

    #[test]
    fn power_cycle_cmd_takes_silk_name_when_board_drives_it() {
        assert_eq!(slot_for(NodeBoard::Carrier10, "N6"), Ok(Slot::new(1, 0).unwrap()));
        assert_eq!(slot_for(NodeBoard::Carrier14, "n14"), Ok(Slot::new(1, 6).unwrap()));
    }

    #[test]
    fn power_cycle_cmd_refuses_name_with_valid_range_when_board_does_not_take_it() {
        for name in ["N11", "N0", "B1", "A1", "3"] {
            let refused = slot_for(NodeBoard::Carrier10, name).expect_err(name);
            assert!(refused.contains("N1 to N10"), "{name}: {refused}");
            assert!(refused.contains("carrier-10"), "{name}: {refused}");
        }
    }

    #[test]
    fn power_cycle_cmd_refuses_before_sending_when_bridge_has_no_carrier() {
        let refused = slot_for(NodeBoard::NoCarrier, "A1").expect_err("no carrier");
        assert!(refused.contains("no carrier board"), "{refused}");
    }
}
