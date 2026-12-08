//! `wartui sd` — show the bridge's microSD card, format it, set whether the bridge logs to it
//! and the card's bus clock, or reach the log's files.
//!
//! `format` erases the card and writes one FAT32 partition labeled `WARTUI`
//! (`wartui_proto::sd::format`). It asks no confirmation, as `power-cycle` and `reset` do not:
//! naming the action is the confirmation. The bridge answers once the format ends, a few seconds
//! for a 64 GB card, so the command waits up to [`FORMAT_TIMEOUT`]; the transport keeps the link
//! alive meanwhile. An answer other than done is the command's error. A done format is followed
//! by a fresh `Status`, so the card line shows the new volume.
//!
//! `log` reads or sets the setting alone: whether the bridge logs to the card. The bridge keeps
//! it on its own flash, as it keeps `wardrive esp`, and this sets it as `wartui bluetooth
//! wardrive-esp` sets that: send, listen for a fault, then read the setting back from a fresh
//! `Status`.
//!
//! `speed` reads or sets the card's bus clock the same way. The bridge closes the log's file and
//! identifies the card again at the new clock, so the read-back shows the setting, not that the
//! card answered at it; `wartui sd` shows whether it did.
//!
//! `files` lists, pulls and deletes the log's files over the link (`crate::sd_files`).
//!
//! The bridge is resolved to one board as `wartui scan` resolves it. A `wartui run` holds the
//! port, so this runs only while none is attached; in `run`, settings' `format` row does the same.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Args as ClapArgs, Subcommand, ValueEnum};
use wartui_app::ops::{self, FORMAT_TIMEOUT};
use wartui_bridge::LinkHandle;
use wartui_core::engine::sd_formatted_text;
use wartui_proto::link::{SdFormatOutcome, SdStatus};
use wartui_proto::mac;
use wartui_proto::sd::SdSpeed;

use crate::OnOff;
use crate::status::{NO_STATUS, link_error, print_fault};
use crate::text::{SdForm, sd_log_text, sd_speed_text, sd_text};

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
    /// Format the card as FAT32, erasing everything on it. Asks no confirmation.
    Format {
        #[command(flatten)]
        target: Target,
    },
    /// Read or set the SD log setting: whether the device logs to its card. The device keeps it
    /// across its reboots. This is the setting; it reads no log.
    Log {
        /// `on` logs, `off` does not. Without it, prints the setting.
        #[arg(value_name = "on|off")]
        state: Option<OnOff>,

        #[command(flatten)]
        target: Target,
    },
    /// Read or set the card's bus clock, in MHz. The device keeps it across its reboots, and
    /// identifies the card again at once at a new one.
    Speed {
        /// `8`, the default, for any card, or `20` for a card that runs clean at it. Without it,
        /// prints the setting.
        #[arg(value_name = "8|20")]
        speed: Option<Speed>,

        #[command(flatten)]
        target: Target,
    },
    /// List the SD log's files, save copies of them, or delete them.
    Files(crate::sd_files::Args),
}

/// A bus clock, as the command line spells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Speed {
    /// 8 MHz.
    #[value(name = "8")]
    Mhz8,
    /// 20 MHz.
    #[value(name = "20")]
    Mhz20,
}

impl From<Speed> for SdSpeed {
    fn from(speed: Speed) -> Self {
        match speed {
            Speed::Mhz8 => Self::Mhz8,
            Speed::Mhz20 => Self::Mhz20,
        }
    }
}

/// Which device, shared by the bare command and its action.
#[derive(ClapArgs)]
pub(crate) struct Target {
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

    /// Ask the simulator instead of hardware. Its card holds no FAT32 volume until formatted.
    #[arg(
        long,
        value_name = "NODES",
        num_args = 0..=1,
        default_missing_value = "3",
        value_parser = crate::sim_nodes(),
        conflicts_with = "link"
    )]
    sim: Option<u8>,
}

/// What to ask the bridge for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wanted {
    /// Nothing: show the card.
    Show,
    /// Format it.
    Format,
}

pub async fn run(args: Args) -> Result<()> {
    let (wanted, target) = match args.action {
        None => (Wanted::Show, args.target),
        Some(Action::Format { target }) => (Wanted::Format, target),
        Some(Action::Log { state, target }) => return log(state.map(OnOff::is_on), &target).await,
        Some(Action::Speed { speed, target }) => {
            return speed_cmd(speed.map(SdSpeed::from), &target).await;
        }
        Some(Action::Files(args)) => return crate::sd_files::run(args).await,
    };
    let (mut link, info) = connect(&target).await?;
    if wanted == Wanted::Format {
        println!("formatting the SD card on device {}", mac::full(&info.mac));
    }
    for line in act(&mut link, wanted).await? {
        println!("{line}");
    }
    Ok(())
}

/// `wartui sd log`: set the log to `wanted` when given, then print the setting in force.
async fn log(wanted: Option<bool>, target: &Target) -> Result<()> {
    let (mut link, info) = connect(target).await?;
    if let Some(on) = wanted {
        let state = if on { "on" } else { "off" };
        println!("turning sd log {state} on device {}", mac::full(&info.mac));
    }
    let (line, taken) = set_log(&mut link, wanted).await?;
    println!("{line}");
    if !taken {
        bail!("the device did not take the setting");
    }
    Ok(())
}

/// Send the log setting `wanted` when given, then return the `sd log` line from a fresh status
/// and whether the bridge holds what was wanted.
async fn set_log(link: &mut LinkHandle, wanted: Option<bool>) -> Result<(String, bool)> {
    let (sd, taken) = match wanted {
        Some(on) => {
            let set = ops::set_sd_log(link, on, &mut print_fault).await;
            let set = set.map_err(|error| link_error(error, NO_STATUS))?;
            (set.status.sd, set.taken)
        }
        None => (sd_status(link).await?, true),
    };
    Ok((format!("sd log     {}", sd_log_text(sd)), taken))
}

/// `wartui sd speed`: set the bus clock to `wanted` when given, then print the setting in force.
async fn speed_cmd(wanted: Option<SdSpeed>, target: &Target) -> Result<()> {
    let (mut link, info) = connect(target).await?;
    if let Some(speed) = wanted {
        println!("setting the sd speed to {speed} on device {}", mac::full(&info.mac));
    }
    let (line, taken) = set_speed(&mut link, wanted).await?;
    println!("{line}");
    if !taken {
        bail!("the device did not take the setting");
    }
    Ok(())
}

/// Send the bus clock `wanted` when given, then return the `sd speed` line from a fresh status
/// and whether the bridge holds what was wanted.
async fn set_speed(link: &mut LinkHandle, wanted: Option<SdSpeed>) -> Result<(String, bool)> {
    let (sd, taken) = match wanted {
        Some(speed) => {
            let set = ops::set_sd_speed(link, speed, &mut print_fault).await;
            let set = set.map_err(|error| link_error(error, NO_STATUS))?;
            (set.status.sd, set.taken)
        }
        None => (sd_status(link).await?, true),
    };
    Ok((format!("sd speed   {}", sd_speed_text(sd)), taken))
}

/// The bridge `target` names, connected and announced.
pub(crate) async fn connect(target: &Target) -> Result<(LinkHandle, wartui_bridge::BridgeInfo)> {
    if target.sim.is_none() {
        return super::connect_one(
            target.bridge.as_deref(),
            target.link_flag.link,
            target.config.as_deref(),
        )
        .await;
    }
    let mut link = super::open(None, target.sim, crate::config::Link::Usb, super::memory(None))?;
    let info =
        crate::status::wait_for_ready(&mut link, crate::config::Link::Usb, ops::REPLY_TIMEOUT)
            .await?
            .context("the simulator did not announce itself")?;
    Ok((link, info))
}

/// Carry out `wanted` on the bridge behind `link`, and return the lines that report it. Fails
/// with the bridge's words when a format does not end done.
async fn act(link: &mut LinkHandle, wanted: Wanted) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    if wanted == Wanted::Format {
        let no_answer =
            format!("the device did not finish the format within {}s", FORMAT_TIMEOUT.as_secs());
        let outcome = ops::format_sd(link, &mut print_fault)
            .await
            .map_err(|error| link_error(error, &no_answer))?;
        let text = sd_formatted_text(outcome);
        if outcome != SdFormatOutcome::Done {
            bail!("{text}");
        }
        lines.push(text);
    }
    lines.push(card_line(link).await?);
    Ok(lines)
}

/// The card, from a fresh status request.
pub(crate) async fn card_line(link: &mut LinkHandle) -> Result<String> {
    Ok(format!("sd card    {}", sd_text(sd_status(link).await?, SdForm::Line)))
}

/// The card as a fresh status request reports it.
pub(crate) async fn sd_status(link: &mut LinkHandle) -> Result<Option<SdStatus>> {
    let status = ops::status(link, ops::REPLY_TIMEOUT, &mut print_fault).await;
    Ok(status.map_err(|error| link_error(error, NO_STATUS))?.sd)
}

#[cfg(test)]
mod tests {
    use wartui_bridge::sim::{SimConfig, SimTransport};
    use wartui_proto::link::HostToBridge;

    use wartui_proto::sd::SdSpeed;

    use super::{LinkHandle, Wanted, act, set_log, set_speed};

    /// A simulated bridge, connected.
    async fn sim() -> LinkHandle {
        let mut link = SimTransport::new(SimConfig::default()).start().expect("the simulator");
        let ready = crate::status::wait_for_ready(
            &mut link,
            crate::config::Link::Usb,
            wartui_app::ops::REPLY_TIMEOUT,
        );
        ready.await.expect("the simulator connects").expect("in time");
        link
    }

    #[tokio::test(start_paused = true)]
    async fn sd_cmd_shows_card_without_formatting_when_given_no_action() {
        let mut link = sim().await;
        let lines = act(&mut link, Wanted::Show).await.expect("the status");
        assert_eq!(lines, ["sd card    29.7 GB, not FAT32"]);
    }

    #[tokio::test(start_paused = true)]
    async fn sd_cmd_reports_free_space_when_format_is_done() {
        let mut link = sim().await;
        let lines = act(&mut link, Wanted::Format).await.expect("the format");
        assert_eq!(lines[0], "SD card formatted", "{lines:?}");
        assert!(lines[1].starts_with("sd card    "), "{lines:?}");
        assert!(lines[1].ends_with(" of 29.7 GB free"), "{lines:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn sd_cmd_shows_log_setting_when_given_no_state() {
        let mut link = sim().await;
        let shown = set_log(&mut link, None).await.expect("the status");
        assert_eq!(shown, ("sd log     on · waiting for a card".to_owned(), true));
    }

    #[tokio::test(start_paused = true)]
    async fn sd_cmd_sets_log_and_reads_it_back_when_given_a_state() {
        let mut link = sim().await;
        let off = set_log(&mut link, Some(false)).await.expect("the setting");
        assert_eq!(off, ("sd log     off".to_owned(), true));
        let on = set_log(&mut link, Some(true)).await.expect("the setting");
        assert_eq!(on, ("sd log     on · waiting for a card".to_owned(), true));
    }

    #[tokio::test(start_paused = true)]
    async fn sd_cmd_shows_log_writing_file_when_card_is_formatted() {
        let mut link = sim().await;
        act(&mut link, Wanted::Format).await.expect("the format");
        let (line, _) = set_log(&mut link, None).await.expect("the status");
        assert!(line.starts_with("sd log     on · writing LOG/00000001.BIN · "), "{line}");
    }

    #[tokio::test(start_paused = true)]
    async fn sd_cmd_shows_speed_setting_when_given_no_speed() {
        let mut link = sim().await;
        let shown = set_speed(&mut link, None).await.expect("the status");
        assert_eq!(shown, ("sd speed   8 MHz".to_owned(), true));
    }

    #[tokio::test(start_paused = true)]
    async fn sd_cmd_sets_speed_and_reads_it_back_when_given_a_speed() {
        let mut link = sim().await;
        let fast = set_speed(&mut link, Some(SdSpeed::Mhz20)).await.expect("the setting");
        assert_eq!(fast, ("sd speed   20 MHz".to_owned(), true));
        let slow = set_speed(&mut link, Some(SdSpeed::Mhz8)).await.expect("the setting");
        assert_eq!(slow, ("sd speed   8 MHz".to_owned(), true));
    }

    #[tokio::test(start_paused = true)]
    async fn sd_cmd_fails_with_bridges_words_when_a_format_is_already_running() {
        let mut link = sim().await;
        link.send_bulk(HostToBridge::FormatSd).expect("queued");
        let refused = act(&mut link, Wanted::Format).await.expect_err("busy");
        assert_eq!(refused.to_string(), "the SD card is already being formatted");
    }
}
