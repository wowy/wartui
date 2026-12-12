//! The pairing flow (`wartui_app::ops`) over the radio and a device that serves it.

use std::sync::Arc;
use std::time::Duration;

use wartui_app::ops::{self, PairFailure, PairStep, Paired, Refusal};
use wartui_bridge::pairer::{Pairer, PairerError, Pairing};
use wartui_bridge::pipe::Radio;
use wartui_bridge::spec::BridgeSpec;
use wartui_central::{BondStore, CentralRadio};
use wartui_proto::ble::ATT_MTU;
use wartui_proto::bus::NodeBoard;
use wartui_proto::fleet::ScanMode;
use wartui_proto::link::{
    BRIDGE_VERSION, BluetoothStatus, BridgeToHost, Central, FrameAccumulator, HostToBridge,
    LoopPhase, MAX_FRAME, QueueStats, RadioLinkStats, Ready, ReadyCore, ReadyRest, ShortStr, Trial,
    decode_host_frame, encode_frame,
};
use wartui_proto::mac::Mac;
use wartui_proto::plan::{ChannelPool, PlanSettings};
use wartui_proto::reset::ResetCause;

use crate::device::Device;
use crate::vctrl::{self, Controller, NEVER_ESTABLISHED, REMOTE_USER, Unanswered};

const ADDRESS: Mac = [0xC2, 0x00, 0x5E, 0x10, 0x57, 0x84];
const PEER: &str = "C2:00:5E:10:57:84";
/// What a link the device ended with 0x13 reads as.
const REMOTE_USER_ENDED: &str = "the device disconnected: Remote User Terminated Connection";

struct Rig {
    radio: Arc<CentralRadio>,
    controller: Arc<Controller>,
    device: Device,
    bonds: BondStore,
}

impl Rig {
    /// A device that answers as the P4 does: each `Identify` and each `GetStatus`.
    fn new() -> Self {
        let mut frames = FrameAccumulator::<MAX_FRAME>::new();
        let answers = move |written: &[u8]| {
            let asked =
                written.iter().filter_map(|&byte| match frames.push(byte).map(decode_host_frame) {
                    Some(Ok(Some(HostToBridge::Identify))) => Some(framed(&ready())),
                    Some(Ok(Some(HostToBridge::GetStatus))) => Some(framed(&status())),
                    _ => None,
                });
            // A value the link's MTU carries, as the C6 cuts the stream.
            asked.flat_map(|frame| cut(&frame)).collect()
        };
        let [controller, device] = vctrl::pair();
        let device = Device::start(ADDRESS, device, Box::new(answers));
        let bonds = BondStore::in_memory();
        let radio = CentralRadio::start(Arc::clone(&controller), bonds.clone()).unwrap();
        Self { radio: Arc::new(radio), controller, device, bonds }
    }

    /// Run the flow to its end: what it came to, and its steps.
    async fn pair(&self) -> (Result<Paired, PairFailure>, Vec<PairStep>) {
        let spec = BridgeSpec::Mac(ADDRESS);
        let mut steps = Vec::new();
        let step = &mut |step| steps.push(step);
        // One radio for every scan and proof, as a host with one adapter has.
        let radio = || Arc::clone(&self.radio) as Arc<dyn Radio>;
        let pairing = ops::pair(&*self.radio, &radio, Some(&spec), None, false, step);
        let paired = tokio::time::timeout(Duration::from_secs(20), pairing).await;
        let paired = paired.expect("it finishes");
        assert!(!self.controller.linked(), "it left its link up");
        (paired, steps)
    }
}

fn framed(message: &BridgeToHost) -> Vec<u8> {
    let mut buf = [0; MAX_FRAME];
    let len = encode_frame(message, &mut buf).unwrap();
    buf[..len].to_vec()
}

fn cut(frame: &[u8]) -> Vec<Vec<u8>> {
    frame.chunks(usize::from(ATT_MTU) - 3).map(<[u8]>::to_vec).collect()
}

fn ready() -> BridgeToHost {
    BridgeToHost::Ready(Ready {
        core: ReadyCore {
            mac: ADDRESS,
            image: [0; 32],
            version: BRIDGE_VERSION,
            trial: Trial::Settled,
            uptime_ms: 1_000,
        },
        rest: Some(ReadyRest {
            fw_version: ShortStr::new(),
            reset_cause: ResetCause::PowerOn,
            last_phase: LoopPhase::Unknown,
            node_board: NodeBoard::NoCarrier,
            radio: None,
        }),
    })
}

/// A status naming this host bonded, which it is: the device reads no write on any other link.
fn status() -> BridgeToHost {
    let central =
        Central { encrypted: true, bonded: true, mtu: ATT_MTU, phy: 1, interval_us: 30_000 };
    BridgeToHost::Status {
        rx_count: 0,
        dropped_tx: 0,
        uptime_ms: 2_000,
        rx_oversize: 0,
        queues: QueueStats::new(),
        radio_link: RadioLinkStats::default(),
        host_uart_errors: 0,
        fan: None,
        supply: None,
        pool: ChannelPool::All,
        planner: PlanSettings::DEFAULT,
        scan: ScanMode::Stopped,
        ble: None,
        present: 0,
        sd: None,
        bluetooth: BluetoothStatus {
            bonds: 1,
            central: Some(central),
            ..BluetoothStatus::default()
        },
        health: Default::default(),
    }
}

#[tokio::test]
async fn pair_finds_itself_paired_when_it_is_run_again() {
    let rig = Rig::new();
    let (paired, _) = rig.pair().await;
    let paired = paired.expect("paired");
    assert!(!paired.already);
    assert_eq!((paired.found.address.as_str(), paired.status.bonds), (PEER, 1));
    assert_eq!(rig.bonds.peers(), [PEER]);

    let held = rig.bonds.get(PEER);
    // It needs no window: the bond is there.
    rig.device.open_window(false).await;
    let (paired, steps) = rig.pair().await;
    assert!(paired.expect("paired").already);
    assert!(!steps.contains(&PairStep::Forgotten));
    assert!(rig.bonds.get(PEER) == held, "the bond was replaced");
    assert_eq!(rig.device.seen().pairings, 1);
}

#[tokio::test]
async fn pair_keeps_no_bond_when_the_device_is_outside_its_window() {
    let rig = Rig::new();
    rig.device.open_window(false).await;
    let (paired, _) = rig.pair().await;
    let failure = paired.expect_err("the device keeps none");
    let PairFailure::NotKept { refusal: Refusal::Rejected(_), .. } = failure else {
        panic!("{failure:?}")
    };
    assert!(rig.bonds.peers().is_empty());
    assert_eq!(rig.device.seen().pairings, 0);

    // The radio is fit to pair once the window opens.
    rig.device.open_window(true).await;
    rig.pair().await.0.expect("paired");
    assert_eq!(rig.bonds.peers(), [PEER]);
}

/// The device still holds a bond for this host, which holds none, so it ends the link at the Pairing
/// Request.
#[tokio::test]
async fn pair_keeps_no_bond_when_the_device_ends_the_link_before_the_pairing_completes() {
    let rig = Rig::new();
    rig.pair().await.0.expect("paired");
    rig.bonds.remove(PEER).unwrap();
    let before = rig.device.seen().encryptions;
    rig.device.open_window(false).await;
    assert_eq!(rejected(&rig).await, REMOTE_USER_ENDED);
    assert_eq!(rig.device.seen().encryptions, before, "the pairing went on");
}

/// This host has made its bond by then, and has not been answered since.
#[tokio::test]
async fn pair_keeps_no_bond_when_the_device_ends_the_link_after_the_pairing_completes() {
    let rig = Rig::new();
    rig.controller.kick_at_mtu();
    assert_eq!(rejected(&rig).await, REMOTE_USER_ENDED);
}

/// The words the flow ends with, on a pairing the device rejected and nobody kept.
async fn rejected(rig: &Rig) -> String {
    let failure = rig.pair().await.0.expect_err("the device keeps none");
    let PairFailure::NotKept { refusal: Refusal::Rejected(why), .. } = failure else {
        panic!("{failure:?}")
    };
    assert!(rig.bonds.peers().is_empty());
    why
}

#[tokio::test]
async fn pair_pairs_again_when_the_device_lost_its_bond() {
    let rig = Rig::new();
    rig.pair().await.0.expect("paired");
    let held = rig.bonds.get(PEER);
    rig.device.forget_bonds().await;

    let (paired, steps) = rig.pair().await;
    assert!(!paired.expect("paired").already);
    assert!(steps.contains(&PairStep::Forgotten), "the bond it held was checked first");
    assert!(rig.bonds.get(PEER) != held, "the bond was kept");
    assert_eq!(rig.device.seen().pairings, 2);
}

#[tokio::test]
async fn pair_keeps_the_bond_when_the_link_dies_while_encrypting() {
    let rig = Rig::new();
    rig.pair().await.0.expect("paired");
    let held = rig.bonds.get(PEER);
    for reason in [NEVER_ESTABLISHED, REMOTE_USER] {
        rig.controller.die_encrypting(reason);
        let (paired, steps) = rig.pair().await;
        assert!(paired.expect("the next link is served").already, "{reason:#04x}");
        assert!(!steps.contains(&PairStep::Forgotten), "{reason:#04x}");
        assert!(rig.bonds.get(PEER) == held, "{reason:#04x}: the bond was replaced");
    }
    assert_eq!(rig.device.seen().pairings, 1);
}

#[tokio::test]
async fn pair_pairs_on_second_try_when_the_device_never_answered_on_the_first_link() {
    let rig = Rig::new();
    rig.controller.leave_unanswered(Unanswered::EndedAfterUp);
    let (paired, steps) = rig.pair().await;
    assert!(!paired.expect("paired").already);
    let tries = steps.iter().filter(|step| matches!(step, PairStep::NotReached(_))).count();
    assert_eq!(tries, 1, "{steps:?}");
    assert_eq!(rig.bonds.peers(), [PEER]);
}

#[tokio::test]
async fn pairer_did_not_reach_the_device_when_it_never_answered() {
    for how in [Unanswered::EndedAfterUp, Unanswered::Failed] {
        let rig = Rig::new();
        rig.controller.leave_unanswered(how);
        let failed = Pairer::pair(&*rig.radio, PEER).await.unwrap_err();
        assert!(matches!(failed, PairerError::NotReached(_)), "{how:?}: {failed:?}");
        assert_eq!(rig.device.seen().connections, 0);
        Pairer::pair(&*rig.radio, PEER).await.expect("the next link is answered");
    }
}

#[tokio::test]
async fn pairer_makes_no_pairing_when_one_is_held() {
    let rig = Rig::new();
    let pairer: &dyn Pairer = &*rig.radio;
    pairer.pair(PEER).await.unwrap();
    let held = rig.bonds.get(PEER);
    pairer.pair(PEER).await.unwrap();
    assert!(rig.bonds.get(PEER) == held, "the bond was replaced");
    assert_eq!(rig.device.seen().connections, 1);

    // The radio's own pairs afresh.
    rig.radio.pair(PEER).await.unwrap();
    assert!(rig.bonds.get(PEER) != held);
    assert_eq!(rig.device.seen().pairings, 2);
}

#[tokio::test]
async fn pairer_holds_a_pairing_until_it_is_removed() {
    let rig = Rig::new();
    let pairer: &dyn Pairer = &*rig.radio;
    assert_eq!(pairer.pairing(PEER).await, Ok(Pairing::NotHeld));
    pairer.pair(PEER).await.unwrap();
    assert_eq!(pairer.pairing(PEER).await, Ok(Pairing::Held));
    // Twice: one not held is as good as removed.
    for _ in 0..2 {
        pairer.remove(PEER).await.unwrap();
        assert_eq!(pairer.pairing(PEER).await, Ok(Pairing::NotHeld));
    }
    assert!(rig.bonds.peers().is_empty());
}

#[tokio::test]
async fn pairer_is_unavailable_when_the_radio_has_stopped() {
    let rig = Rig::new();
    let pairer: &dyn Pairer = &*rig.radio;
    rig.radio.stop().await;
    let stopped = PairerError::Unavailable("the Bluetooth radio stopped".to_owned());
    assert_eq!(pairer.pairing(PEER).await, Err(stopped.clone()));
    assert_eq!(pairer.pair(PEER).await, Err(stopped));
}
