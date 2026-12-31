//! Talking to a real bridge over Bluetooth, through its C6's GATT service (`wartui_proto::ble`).
//! The driver here is the link's protocol, and runs on a [`Radio`]: the OS's scanning,
//! connecting and subscribing are the adapter's, and `wartui-desktop`'s `BleRadio` is the one
//! built on btleplug.
//!
//! **Finding the bridge.** The C6 advertises the bridge's id: service data under
//! `wartui_proto::ble::ID_UUID` that carries its last two octets
//! (`wartui_proto::ble::advertised_octets`). A scan matches the id, for at most [`SCAN_FOR`]. The
//! advertised name is a label for a person, which the OS shows and the C6 may word as it likes,
//! so nothing matches it. The id carries two octets, so the first `Ready` is checked against the
//! whole spec, and a bridge that only shares the octets is refused. The rule is the serial
//! transport's ([`look`]):
//!
//! - **A bridge named with `--device` is the only one taken**, remembered or not.
//! - **A remembered bridge is tried first**, as the serial sweep opens its CH343 first: its
//!   Bluetooth address is connected to without a scan when it stands for a bridge the spec names
//!   and the OS lists it ([`Radio::recall`]). BlueZ lists every bonded device, and CoreBluetooth
//!   only what it has seen, so macOS scans instead.
//! - **Once a connection straight to it has failed, every later try scans**, as the sweep moves
//!   on to the other CH343s. The scan still prefers the remembered bridge while it advertises, so
//!   one that is off or out of range blocks no other bridge, and one that answers is taken back.
//!   A scan the OS refuses for want of location is the exception: it hears nothing however long
//!   the bridge advertises, and a connect to a known address needs no location. So the next try
//!   connects straight to the address again, and the tries alternate until one of the two works.
//! - **A connection that announced a bridge settles the run on that bridge's address**, and no
//!   other is looked for. Every later try reconnects to its peer, except on macOS after a connect
//!   timeout (§ "A bond only this host holds is a timeout on macOS"). The first `Ready` is
//!   checked against the settled address, which already matched the spec ([`settled_spec`]).
//!
//! **A scan listens before it chooses.** The radio reports each bridge it hears or lists
//! ([`Sighting`]), and reads the OS as sparingly as the OS needs (`wartui-desktop`'s `BleRadio`). A
//! scan ends at once only on a bridge heard advertising whose two octets the spec gives. Any other
//! listens [`LISTEN_FOR`] and lets [`choose`] decide, so a second bridge advertising nearby is seen
//! rather than passed over, and a bonded bridge that is off is not taken while one that answers
//! advertises. At the end of that listen it reads the OS's listing once ([`Radio::known`]), for a
//! bridge that raised no event: one BlueZ lists as bonded and has not heard, or one that was
//! advertising before the scan began. A bridge listed and never heard is still tried when it is the
//! only one, since one BlueZ still holds a connection to does not advertise.
//!
//! **The P4 serves a central only once it owns the host queue**, which it takes on a subscription
//! to Up from a bonded, encrypted link (`wartui_proto::host_owner`). The stream starts with a
//! `Ready`, and what decodes ahead of it is dropped, as on USB (`crate::gate`).
//!
//! **`Identify` until a `Ready`, and no keepalive.** A subscription is the attachment, and the
//! bridge announces itself when it attaches one. But a bonded central's subscription outlives its
//! connection, in BlueZ and in the C6 alike, so after a link that dropped without an unsubscribe
//! the next connection is subscribed the moment it is encrypted: the bridge attached it and sent
//! its `Ready` about a second before this transport had found the service and opened its
//! notifications, and the transport then waited for a `Ready` that had gone by (D0:1C,
//! 2026-11-13). So once the notifications are open it asks, every [`IDENTIFY_EVERY`] until a
//! `Ready` answers, as the USB transport does. The P4 answers a central that holds the queue and
//! drops the frame from one that does not. The asking resumes after a USB takeover one period
//! later, never as a burst of the ticks missed while the stream was announced ([`asker`]). The
//! Bluetooth gate never closes on silence, so there is nothing to hold open. A USB host that holds
//! the queue keeps a subscribed central waiting until 15 s after its last frame, so a subscription
//! with no `Ready` after [`READY_WARN_AFTER`] logs one warning and keeps waiting.
//!
//! **A USB takeover is a link going down, not a fault.** The P4 sends the central one
//! `BridgeToHost::Error` with [`USB_TOOK_BRIDGE`] ahead of releasing it. The transport reports
//! [`LinkEvent::Disconnected`] with [`DisconnectCause::UsbTookBridge`] and the reason
//! [`USB_TOOK_DEVICE`](crate::USB_TOOK_DEVICE), stays subscribed, and
//! reports `Connected` on the `Ready` that hands the queue back, though it is the same life, since
//! the stream starts afresh there.
//!
//! **Writes.** Each host frame is encoded as on USB (`wire::encode_for_wire`). Down is a byte
//! stream: the C6 forwards each write's bytes, and the P4 reassembles frames at each `0x00`. So
//! the frames queued together go as one run, a write group ([`DownWriter`]), cut into pieces of the
//! ATT MTU less its 3-byte header, and at most `ble::DOWN_VALUE_MAX`: 244 bytes at the C6's MTU of
//! 247 (`wartui_proto::ble` `//!`). A write is a stream fragment, so the first frame after every
//! connect goes behind a `0x00`, which ends whatever partial frame the P4's accumulator held from
//! an earlier attachment. The byte shares that frame's first write (`wire::encode_for_wire`).
//!
//! **Each group ends with a write request**, and every piece before it is a write without
//! response. TrouBLE 0.8 queues 8 ATT PDUs per connection on the C6 and silently drops the rest,
//! and a write without response gives the central nothing to wait on: a burst of full writes lost
//! some whenever the C6's forwarding to the P4 slowed. The C6 answers the request only once it has
//! forwarded that piece, behind every piece queued ahead of it, so the central never has more than
//! one group outstanding. A group holds at most one write fewer than the C6's queue, 7 pieces,
//! which carry the largest frame and the leading `0x00`. A frame that would take a group past that
//! waits for the next group. One larger than a whole group goes alone, in more writes than a group
//! holds: that takes an ATT MTU under 168, and BlueZ asks for 517, so the link runs at the C6's
//! 247. Every write as a request held the link too, at about 3.4 KB/s on a 30 ms interval. A
//! request the C6 answers with an ATT error fails as any write does, and ends the connection. The
//! transport is done with a group's commands once its request is answered or a write fails
//! (`crate` docs), which is what paces an update's sender to the link (`crate::pace`).
//!
//! **Commands wait for the connection's `Ready`.** The commands queue is read only once a `Ready`
//! of either kind has started the stream, and what it holds is dropped as the transport reports a
//! new life's `Ready` as `Connected` or `Incompatible`, as the gate drops what decodes ahead of it.
//! Toward an incompatible bridge the handle queues only the frozen messages. A command queued while
//! the link was down, a USB host held the bridge or the bridge had not yet answered is stale by
//! then: written at the next connection, an update's re-sends from a gap arrive as a backlog. Every
//! Bluetooth caller waits for `Connected` before its first command. USB writes what was queued,
//! since `wartui reset` writes before any `Ready`.
//!
//! **Not bonded, and maybe not bonded, are two causes.** BlueZ never starts a first pairing on its
//! own (`docs/c6-ble-pairing-findings.md`), so the transport says when the bridge will not serve
//! this host for want of a bond, and how sure it is:
//!
//! - **[`DisconnectCause::NotBonded`]** is the C6's own answer: an ATT authentication or encryption
//!   error on the subscription to Up or on a write request to Down ([`RadioErrorKind::NotBonded`],
//!   which the desktop adapter reads with `wartui-desktop`'s `refused_for_bonding`).
//! - **[`DisconnectCause::MaybeNotBonded`]** has two sources, and neither is certain:
//!   - Timing: a link that drops before any `Ready`, 8 to 35 s after connecting, which is when the
//!     C6 disconnects a central that has not bonded ([`dropped_as_unbonded`]). A bonded host
//!     waiting behind a USB host and then losing the link to a P4 reset or to range drops the same
//!     way.
//!   - The adapter's [`RadioErrorKind::PairingFailed`]: the OS began pairing on a link to a peer
//!     it held no bond for, and the link ended with no bond made. The C6 drops a central that
//!     pairs outside the window within a second, too soon for the timing, and a link lost to range
//!     mid-pairing ends the same way. One that ends a subscription [`LAPSED_AFTER`] in is a
//!     lapsed pairing request instead (§ "Waiting on the OS's pairing").
//!
//!   `wartui bluetooth pair` acts only on [`DisconnectCause::NotBonded`]. An adapter's
//!   `PairingFailed` is worded as the timing is, whichever call ended the try, and its words go to
//!   the log as every stack's do (§ "What reaches the operator"). It is retried, at the slower
//!   pace of a refusal (§ "Reconnecting"), so a try after the operator opens the pairing window
//!   pairs.
//!
//! **A bond only this host holds is a timeout on macOS.** CoreBluetooth's connect never
//! completes and reports no failure, so the transport's timeout at [`CONNECT_WITHIN`] is the only
//! sign, though the C6 sees links of about half a second meanwhile (D0:1C, 2026-11-20,
//! `docs/ble-host-link-findings.md` § "A bond only the Mac holds"). A try whose scan heard the
//! bridge advertising has shown it powered and near, so on macOS that timeout's text gives range
//! first and then the stale bond's fix, short enough for the view's fault box at 80 columns
//! ([`connect_timeout_text`]). The bond is an "if" there: a weak signal times out the same way.
//! A bridge another central holds advertises no wartui set, so it reads as not advertising. A Mac
//! that forgets a bridge still holding its bond cannot pair again until the window opens, which
//! is why range goes first. The cause stays [`DisconnectCause::Other`], so a caller keeps
//! retrying. On macOS 27.3.1 the connect completes and drops about 30 ms later instead
//! (E6:A0, 2026-12-28), so none of this section applies there: the operator reads
//! [`reasons::dropped_before_answer`], which names no bond.
//!
//! A settled try makes no scan. So on macOS, once a settled try times out, every later try scans
//! for the settled bridge and connects to the peer the scan heard, until the bridge answers with
//! a `Ready`. A run whose bond the bridge dropped gets the stale bond's text from its second
//! timeout on. The first keeps the power-and-range wording, since nothing has been heard yet. A
//! settled reconnect needs no scan, since the radio revives its handle for it
//! (`wartui-desktop`'s `radio.rs` § "Each connect revives its handle on macOS"), and a scan
//! ahead of each would delay every ordinary reconnect. A connect that completes and then drops
//! before any `Ready` has not shown that the bridge holds this host's bond, so the next try scans
//! again. A `Ready` ends the rescanning. While it rescans, the run waits on the OS's pairing
//! (§ "Waiting on the OS's pairing"). A try straight to the remembered address, which macOS never
//! makes, keeps the power-and-range wording. On Linux BlueZ connects in this state and the bridge
//! drops it, which `wartui`'s silence notice names, so Linux keeps the power-and-range wording and
//! the settled reconnect.
//!
//! **Waiting on the OS's pairing.** Off Linux the OS pairs on the first connection inside the
//! bridge's pairing window, behind a dialog of its own (Connect, on macOS), and the subscription
//! waits on the operator's answer ([`RadioTraits::pairs_on_connect`]). So it is given
//! [`PAIR_WITHIN`], the C6's deadline for a central that connects inside the window, and one
//! still unanswered [`PAIRING_NOTICE_AFTER`] in is announced once as [`LinkEvent::Disconnected`]
//! with [`DisconnectCause::AwaitingPairing`]. The event is what reaches the operator: transport
//! logs reach only `--log-file`. A caller keeps that cause until another event, and a USB host
//! that holds the queue keeps the `Ready` back until 15 s after its last frame. So a subscription
//! that announced the wait and then succeeds is announced once more, as `Disconnected` with
//! [`DisconnectCause::AwaitingReady`]. The host's deadline starts after the C6's, so a dialog left
//! unanswered ends with the C6's drop. CoreBluetooth then fails the subscription with an ATT
//! authentication or encryption error, which reads as [`DisconnectCause::NotBonded`] (D0:1C,
//! 2026-11-20).
//!
//! A pairing request the operator did not accept reaches the driver in two shapes, and both report
//! [`DisconnectCause::PairingNotAccepted`]:
//!
//! - **Declined.** Android leaves the link up and never answers the subscription, so the adapter
//!   fails it as [`RadioErrorKind::PairingNotAccepted`].
//! - **Lapsed.** Nobody answered, and the C6's deadline ended the link. Android's adapter reports
//!   [`RadioErrorKind::PairingFailed`], as it does for the C6's refusal outside its window, and for
//!   range or the bridge lost mid-pairing. The time tells them apart: only one that ends the
//!   subscription [`LAPSED_AFTER`] in or later is a lapse. An earlier one stays
//!   [`DisconnectCause::MaybeNotBonded`] and is retried, since the operator may have accepted the
//!   request before the link was lost.
//!
//! Only a try that may pair waits so ([`awaits_pairing`]). Any other keeps [`CONNECT_WITHIN`] and
//! sends no notice: a settled run, which heard a `Ready` from this bridge and so is bonded, and a
//! run the library started by itself (§ "Only the operator's Connect pairs"). A run rescanning
//! after a macOS timeout waits on pairing as an unsettled one does, because the timeout's text told
//! the operator to pair again.
//!
//! **Only the operator's Connect pairs.** An operator who removes the pairing in the OS's settings
//! did so on purpose, and on an OS that pairs on connect, a connect to a peer it holds no bond for
//! shows a pairing request. So a settled reconnect, and every try of a run the library started by
//! itself ([`BleTransport::may_pair`]), asks the radio not to pair ([`may_pair`]). An adapter that
//! can tell then fails the connect as [`RadioErrorKind::NoBond`], and the run ends with
//! [`DisconnectCause::NoBond`] rather than retry, since only a new transport from the operator's
//! Connect may pair. A pairing request the operator did not accept ends the run too, with
//! [`DisconnectCause::PairingNotAccepted`]: a retry would raise the request again.
//!
//! **Causes a front end acts on.** A phone asks the operator to turn Bluetooth on, to grant the
//! app's permission, to allow or turn on location, to forget a stale bond or to name a bridge, so
//! a try that ends on what an OS names ([`RadioErrorKind::PoweredOff`],
//! [`RadioErrorKind::Unauthorized`], [`RadioErrorKind::LocationRefused`],
//! [`RadioErrorKind::LocationOff`], [`RadioErrorKind::PeerForgotBond`]), or on a search that heard no bridge or several, reports
//! its own cause (`cause_of`), and its reason is the cause's own line at any call: the call's
//! line would send the operator to the device when the fix is this host's. A search the radio failed reports [`DisconnectCause::RadioFailed`] for any kind the OS
//! does not name, and no adapter as well: this host's own Bluetooth failed, and each front end
//! words that for its radio. A radio failure past the search, at the connect, the discovery, the
//! subscription or a write, is the link's and stays [`DisconnectCause::Other`].
//!
//! **A location problem stays the one reported.** While the OS refuses scans for want of
//! location, every other try is a connect straight to the remembered bridge. Reported in turn, the
//! two failures would swap on the screen every few seconds, so one of them stands ([`Course`]):
//!
//! - A direct connect that failed plainly gives the operator nothing to act on but range and power
//!   ([`yields_to_location`]), so the location problem stands: its remedy lets the search work.
//! - A direct connect that ended on a cause with a remedy of its own, such as a stale bond, a
//!   refusal or Bluetooth off, stands over the location failures of the scans between: it is why
//!   the bridge this host knows cannot be reached, and allowing location would not fix it.
//!
//! What stands is set again by each direct connect's end, and nothing does once a scan works or
//! fails another way, or a connection announces a bridge. Each try is still paced by its own end,
//! and logged by it: the scans' location failure is one warning while it lasts, whichever stands,
//! and a direct connect's is one until it ends another way.
//!
//! Each cause is retried as [`DisconnectCause::Other`] is, since the operator's remedy needs no
//! restart, and the unbonded-drop timing reclassifies only an `Other`. [`DisconnectCause::NoBond`]
//! and [`DisconnectCause::PairingNotAccepted`] are the exceptions: the remedy of each is the
//! operator's Connect, a new run, so it ends this one.
//!
//! **What reaches the operator.** A reason is a line from [`reasons`](crate::reasons), by the
//! call that failed, never the stack's words ([`RadioError::text`]): an Android GATT status,
//! btleplug's or BlueZ's text name no remedy, and some give a device's full address. A try's end
//! carries those words apart from its reason, and [`supervise`] logs them beside it on the lines
//! it writes, so one `--log-file` run or one logcat holds both, and no screen shows them. It logs
//! the try's cause there too. A reason names the terminal's remedy, so a log read off a desktop,
//! a phone's logcat or the Pager's log, goes by the cause.
//! [`find_advertiser`] has no supervisor, so it logs its own failure's words. A failure is logged
//! once, where it is reported, and a repeat is one that says the same line in the same words. A
//! driver's own line is the exception: an adapter's [`Inbox`](crate::pipe::Inbox) ends a link it
//! fell behind on with [`reasons::FELL_BEHIND`], which no stack says, and that line is passed
//! through.
//!
//! **The search's calls are timed too.** A phone's stack answers when it does, which with
//! Bluetooth off or a callback lost may be never, so the recall of the remembered address, a
//! scan's start and the OS's listing each get a few seconds ([`RECALL_WITHIN`],
//! [`SCAN_START_WITHIN`], [`LIST_WITHIN`]). One that does not answer ends the try as a failure,
//! cause [`DisconnectCause::RadioFailed`], and the next try asks again. A phone holds scan starts
//! to a budget its OS sets, and a start held is not a radio that failed to start, so the scan's
//! timeout starts only once [`Radio::scan_slot`] resolves.
//!
//! **Reconnecting.** Like `serial::supervise`: a failure that repeats is one warning, and a
//! connection that announced a bridge settles the run on that bridge. A P4 reboot resets its C6
//! and drops the link, which is an ordinary reconnect. A reconnect never pairs, so one that finds
//! this host's bond gone ends the run with [`DisconnectCause::NoBond`], and a pairing request the
//! operator did not accept ends it with [`DisconnectCause::PairingNotAccepted`] (§ "Only the
//! operator's Connect pairs").
//!
//! A failure waits the transport's reconnect delay, doubling to [`MAX_RETRY_DELAY`] while failures
//! repeat. A try the bridge may have refused for want of a bond, [`DisconnectCause::NotBonded`] or
//! [`DisconnectCause::MaybeNotBonded`], waits longer: [`REFUSED_RETRY_FIRST`], doubling to
//! [`REFUSED_RETRY_MAX`] while refusals repeat ([`Backoff`]). No such retry pairs until a
//! power-cycle opens the bridge's pairing window, and each scans, which a phone's OS holds to a
//! budget of starts. At the ordinary pace the retries spend that budget, and the operator's TRY
//! AGAIN waits behind them. At the refusal's pace they make at most two starts in any 30 s. The
//! ceiling still lands a retry inside the window a power-cycle opens, so the bridge pairs with no
//! TRY AGAIN. Any other end goes back to the ordinary wait, from its start, and a connection that
//! announced a bridge starts both over. A scan that wants location waits the ordinary delay too,
//! but ends no run of refusals: it never reached the bridge, and between two direct connects the
//! bridge refused it would start their doubling over each time.
//!
//! **Closing.** Once the handle is gone the connection unsubscribes from Up and disconnects, and a
//! scan, a connect, a service discovery, the subscription or a write under way stops, so the
//! bridge never serves a process that has exited. The transport counts as running until then,
//! which `crate::close_all` waits for. A write the C6 does not answer within [`WRITE_WITHIN`], or
//! a subscription within [`CONNECT_WITHIN`], ends the connection, so neither waits out BlueZ's
//! 30 s ATT timeout. Where the OS pairs on the connection the subscription has [`PAIR_WITHIN`]
//! (§ "Waiting on the OS's pairing").
//!
//! **Pairing is not the transport's.** [`find_advertiser`] is its scan alone, for the pairing flow
//! (`wartui_app::ops`), which pairs through a [`Pairer`](crate::pairer::Pairer).
//! [`survey`] is a listen alone, for a phone's picker: every bridge heard or listed, none chosen.
//! It fails with the radio's own error rather than a [`TransportError`], so a phone names the
//! remedy by its kind and keeps its words for the log. Where the scan wants location and the OS
//! lists bridges, which a phone can still connect to, it gives both ([`Survey`]): the bridges
//! alone would read as a search that worked.

use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use futures_util::stream::BoxStream;
use tokio::sync::mpsc;
use tokio::time::{Interval, MissedTickBehavior};
use wartui_proto::ble::{ATT_MTU, DOWN_VALUE_MAX};
use wartui_proto::link::{
    BridgeToHost, FrameAccumulator, HostToBridge, LinkError, MAX_FRAME, MAX_HOST_FRAME,
    PAIR_WINDOW_SECS, USB_TOOK_BRIDGE, decode_frame,
};
use wartui_proto::mac::{self, Mac};

use crate::gate::{Admitted, Gate};
pub use crate::pipe::WriteKind;
use crate::pipe::{
    Connected, Connection, Incoming, Radio, RadioError, RadioErrorKind, RadioTraits, Recalled,
    Sighting,
};
use crate::reasons::{self, BLUETOOTH_DROPPED, LastDown};
use crate::remember::BridgeMemory;
use crate::spec::BridgeSpec;
use crate::wire::encode_for_wire;
use crate::{
    BridgeCore, CommandRx, DisconnectCause, LinkEvent, LinkHandle, LinkPlumbing, TransportError,
    link_pair_awaited,
};

/// How long a scan looks for the bridge's id before giving up.
///
/// BlueZ restarts its discovery, and with it the controller's duplicate filter, every 10.24 s, so
/// a bridge whose advertisement the first cycle missed is reported only in the second, and a scan
/// reaches into that second cycle. The wartui set is off the air while a central holds the
/// bridge's one connection, as a phone that knocks does for 3 s at a time. On D0:1C beside such a
/// phone, 12 scans of 12 heard the id within [`LISTEN_FOR`] (`docs/wardrive-esp-findings.md`).
pub const SCAN_FOR: Duration = Duration::from_secs(12);

/// How long a scan listens before taking the bridges it has heard, unless the spec gives both of
/// one bridge's octets, so a second one advertising nearby is seen rather than passed over.
const LISTEN_FOR: Duration = Duration::from_secs(2);

/// How long a connect, a service discovery or, where the OS pairs beforehand, the subscription
/// may take. The subscription can wait on the link's encryption, which the C6's refusal of an
/// unencrypted one prompts.
const CONNECT_WITHIN: Duration = Duration::from_secs(10);

/// How long the subscription may take where the OS pairs on the connection, behind its own
/// dialog. It mirrors the C6's `PAIR_DEADLINE` (`firmware/p4-radio/src/ble.rs`), how long the C6
/// gives a central that connects inside the pairing window to bond.
pub const PAIR_WITHIN: Duration = Duration::from_secs(30);

/// How long the subscription waits before it announces the wait on the OS's pairing dialog. A
/// bonded Mac subscribes about 1 s after connecting, so a resumed bond never reaches it.
const PAIRING_NOTICE_AFTER: Duration = Duration::from_secs(3);

/// How long a subscription has waited when a [`RadioErrorKind::PairingFailed`] that ends it reads
/// as a pairing request nobody answered (§ "Waiting on the OS's pairing"). The C6 ends such a link
/// at its deadline, [`PAIR_WITHIN`] from the connection, so this is that less the time to connect
/// and discover, with room to spare. It is well past what a refusal takes, or a person who accepts.
/// A discovery slow enough to bring a lapse in sooner only has it retried as a refusal.
const LAPSED_AFTER: Duration = Duration::from_secs(25);

const _: () = assert!(
    PAIRING_NOTICE_AFTER.as_secs() < LAPSED_AFTER.as_secs()
        && LAPSED_AFTER.as_secs() < PAIR_WITHIN.as_secs(),
    "a lapsed pairing request ends between its notice and the pairing deadline"
);

/// How long the disconnect that cancels a timed-out connect may take.
const CANCEL_WITHIN: Duration = Duration::from_secs(2);

/// How long the OS may take to say whether it knows the remembered address. It looks the address
/// up in its own tables, which a desktop answers at once; a phone's stack that never answers, with
/// Bluetooth off or a callback lost, would hang the link without a `Disconnected`.
const RECALL_WITHIN: Duration = Duration::from_secs(5);

/// How long the OS may take to start a scan. Starting one is local to the OS, so seconds are
/// plenty, as for [`RECALL_WITHIN`].
const SCAN_START_WITHIN: Duration = Duration::from_secs(5);

/// How long the OS may take to list the devices it holds ([`Radio::known`]), local to the OS as
/// [`RECALL_WITHIN`] is.
const LIST_WITHIN: Duration = Duration::from_secs(5);

/// How long one write to Down may take. A write request is answered within a few connection
/// intervals. The C6 holds its answer only while its queue to the P4 is full, and refuses each
/// write that waits there past a second.
pub const WRITE_WITHIN: Duration = Duration::from_secs(5);

/// How long a subscription waits for its `Ready` before warning that a USB host may hold the
/// bridge. Past the P4's handback ([`HOST_SILENCE_SECS`]), so a USB host that just let go is not
/// reported.
///
/// [`HOST_SILENCE_SECS`]: wartui_proto::link::HOST_SILENCE_SECS
pub const READY_WARN_AFTER: Duration = Duration::from_secs(20);

/// How often a subscription without a `Ready` asks for one with `Identify`.
const IDENTIFY_EVERY: Duration = Duration::from_secs(1);

/// How often a connection asks the OS whether it is still connected, behind the disconnect
/// event that usually says so first.
const ALIVE_EVERY: Duration = Duration::from_secs(2);

/// The longest wait between reconnects after failures.
const MAX_RETRY_DELAY: Duration = Duration::from_secs(10);

/// The first wait after a try the bridge may have refused for want of a bond (§ "Reconnecting").
/// From here, doubling to [`REFUSED_RETRY_MAX`], the retries make at most two scan starts in any
/// 30 s, which leaves a phone's TRY AGAIN a start its budget allows.
const REFUSED_RETRY_FIRST: Duration = Duration::from_secs(10);

/// The longest wait between refused tries: half the pairing window a power-cycle opens
/// ([`PAIR_WINDOW_SECS`]), so a retry lands inside it and pairs with no TRY AGAIN.
const REFUSED_RETRY_MAX: Duration = Duration::from_secs(60);

const _: () = assert!(
    REFUSED_RETRY_MAX.as_secs() < PAIR_WINDOW_SECS as u64,
    "a refused try's retry misses the pairing window"
);

/// When a disconnect before any `Ready` reads as the C6 dropping an unbonded central: 10 s after
/// connecting outside its pairing window, 30 s inside it.
const UNBONDED_DROP: std::ops::RangeInclusive<Duration> =
    Duration::from_secs(8)..=Duration::from_secs(35);

/// The ATT header a write carries ahead of its value.
const ATT_HEADER: u16 = 3;

/// The smallest write value, at the default ATT MTU of 23.
const MIN_WRITE: usize = 20;

/// The ATT PDUs TrouBLE 0.8 queues per connection on the C6 (`L2CAP_RX_QUEUE_SIZE`). It drops the
/// rest silently.
const C6_WRITE_QUEUE: usize = 8;

/// The most writes one group takes: one fewer than the C6 queues.
const GROUP_WRITES: usize = C6_WRITE_QUEUE - 1;

/// Whether a try may let the OS pair: only when the operator `asked` for the run, and only while
/// this host is not known to be `bonded`. A bridge that answered a `Ready` holds this host's bond,
/// so a settled reconnect that finds none was not asked to pair by anyone (§ "Only the operator's
/// Connect pairs"). A settled run rescanning after a macOS timeout is not known to be bonded, and
/// the operator was told to pair again.
const fn may_pair(asked: bool, bonded: bool) -> bool {
    asked && !bonded
}

/// Whether a subscription waits on the OS's pairing dialog: where the OS pairs on the connection,
/// and only when the try [`may_pair`].
const fn awaits_pairing(os_pairs: bool, may_pair: bool) -> bool {
    os_pairs && may_pair
}

/// How much longer than [`SCAN_FOR`] and the connect a first `Ready` may take where the OS
/// `pairs` on the connection: the subscription's wait before its notice.
const fn notice_allowance(pairs: bool) -> Duration {
    if pairs { PAIRING_NOTICE_AFTER } else { Duration::ZERO }
}

/// How much a command's first wait over Bluetooth needs beyond the scan and the connect to hear
/// the pairing notice on the OS `traits` describe: [`PAIRING_NOTICE_AFTER`] where the OS pairs on
/// the connection, else nothing.
#[must_use]
pub const fn pairing_notice_allowance(traits: RadioTraits) -> Duration {
    notice_allowance(traits.pairs_on_connect)
}

/// How long the subscription may take: [`PAIR_WITHIN`] when the OS `pairs` on the connection,
/// else [`CONNECT_WITHIN`].
const fn subscribe_within(pairs: bool) -> Duration {
    if pairs { PAIR_WITHIN } else { CONNECT_WITHIN }
}

/// Why a connect to `label` timed out, for the operator: [`reasons::connect_timed_out`] at
/// [`CONNECT_WITHIN`] (§ "A bond only this host holds is a timeout on macOS").
fn connect_timeout_text(label: &str, heard: bool, macos: bool) -> String {
    reasons::connect_timed_out(label, CONNECT_WITHIN.as_secs(), heard, macos)
}

/// The most bytes one write carries at ATT MTU `mtu`: the MTU less its header, capped at
/// [`DOWN_VALUE_MAX`] (`wartui_proto::ble`), and at least [`MIN_WRITE`].
const fn piece_for(mtu: u16) -> usize {
    let room = mtu.saturating_sub(ATT_HEADER) as usize;
    let capped = if room < DOWN_VALUE_MAX { room } else { DOWN_VALUE_MAX };
    if capped > MIN_WRITE { capped } else { MIN_WRITE }
}

// The largest frame and the first group's leading `0x00` fit one group of capped pieces at the
// MTU the C6 serves. Under an MTU of 168 a frame can take more writes than a group, up to 58 at
// the default MTU of 23, and goes alone; a central stuck there is slow anyway.
const _: () = assert!(
    (MAX_HOST_FRAME + 1).div_ceil(piece_for(ATT_MTU)) <= GROUP_WRITES,
    "the largest frame overflows a write group"
);

/// A link to a real bridge over Bluetooth, reconnecting on its own.
#[derive(Debug, Clone)]
pub struct BleTransport {
    radio: Arc<dyn Radio>,
    spec: Option<BridgeSpec>,
    memory: BridgeMemory,
    reconnect_delay: Duration,
    may_pair: bool,
}

impl BleTransport {
    /// Find a bridge through `radio` by scanning, or by the remembered Bluetooth address.
    #[must_use]
    pub fn new(radio: Arc<dyn Radio>) -> Self {
        Self {
            radio,
            spec: None,
            memory: BridgeMemory::none(),
            reconnect_delay: Duration::from_secs(1),
            may_pair: true,
        }
    }

    /// Use the bridge the operator named, by its address or the end of it.
    #[must_use]
    pub fn with_spec(radio: Arc<dyn Radio>, spec: BridgeSpec) -> Self {
        Self { spec: Some(spec), ..Self::new(radio) }
    }

    /// Start from the bridge `memory` holds, and hold there the bridge this transport
    /// connects to.
    #[must_use]
    pub fn remember_in(mut self, memory: BridgeMemory) -> Self {
        self.memory = memory;
        self
    }

    /// How long to wait between reconnection attempts.
    #[must_use]
    pub const fn reconnect_delay(mut self, delay: Duration) -> Self {
        self.reconnect_delay = delay;
        self
    }

    /// Whether this run's tries may let the OS pair, `true` unless set. A run the operator asked
    /// for may. One the library starts by itself, such as a phone's connect at launch, may not, and
    /// a peer the OS holds no bond for ends it with [`DisconnectCause::NoBond`].
    #[must_use]
    pub const fn may_pair(mut self, may_pair: bool) -> Self {
        self.may_pair = may_pair;
        self
    }

    /// Start the supervisor. The first [`LinkEvent::Connected`] arrives once a bridge has
    /// announced itself; failures to find or reach one arrive as [`LinkEvent::Disconnected`].
    ///
    /// # Errors
    /// [`TransportError::Bluetooth`] if the bridge was named by a device path, which names a
    /// USB port: the transport's own refusal, no stack's failure.
    pub fn start(self) -> Result<LinkHandle, TransportError> {
        if let Some(BridgeSpec::Path(path)) = &self.spec {
            return Err(TransportError::Bluetooth(format!(
                "{path} is a USB port; over Bluetooth, name the device by its address: \
                 --device XX:YY"
            )));
        }
        let (handle, plumbing) = link_pair_awaited();
        tokio::spawn(supervise(self, plumbing));
        Ok(handle)
    }
}

/// The two octets the bridge `spec` names advertises, when the spec gives both.
#[must_use]
pub fn named_octets(spec: &BridgeSpec) -> Option<[u8; 2]> {
    let tail = match spec {
        BridgeSpec::Mac(mac) => &mac[4..],
        BridgeSpec::Tail(tail) if tail.len() >= 2 => &tail[tail.len() - 2..],
        BridgeSpec::Tail(_) | BridgeSpec::Path(_) => return None,
    };
    Some([tail[0], tail[1]])
}

/// Whether a bridge advertising `octets` is one `spec` could name: any bridge without a spec.
#[must_use]
pub fn matches_octets(spec: Option<&BridgeSpec>, octets: [u8; 2]) -> bool {
    match spec {
        None => true,
        Some(BridgeSpec::Path(_)) => false,
        Some(BridgeSpec::Mac(mac)) => mac[4..] == octets,
        Some(BridgeSpec::Tail(wanted)) => {
            let n = wanted.len().min(2);
            wanted[wanted.len() - n..] == octets[2 - n..]
        }
    }
}

/// A bridge a scan heard: the octets it advertises, its name, and the address the OS knows it
/// by, or on macOS the identifier CoreBluetooth gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Advertiser {
    /// The last two octets its id carries.
    pub octets: [u8; 2],
    /// The name it advertises, when the OS heard one: a label, never matched.
    pub name: Option<String>,
    /// Its address, as [`crate::remember::BridgeMemory::on_bluetooth`] takes it.
    pub address: String,
}

impl Advertiser {
    /// The bridge, for messages: its advertised name, else `bridge XX:YY`.
    #[must_use]
    pub fn label(&self) -> String {
        self.name.clone().unwrap_or_else(|| format!("device {}", mac::octets(&self.octets)))
    }
}

/// Scan through `radio` for up to [`SCAN_FOR`] for the bridge `spec` names, preferring one
/// `preferred` names, as a connection's scan does, and connect to nothing.
///
/// # Errors
/// [`TransportError::NoAdapter`], [`TransportError::NotFound`],
/// [`TransportError::SeveralAdvertising`], or [`TransportError::Radio`] for a radio call that
/// failed or went unanswered, worded by its kind, with the stack's words apart
/// ([`TransportError::said`]).
pub async fn find_advertiser(
    radio: &dyn Radio,
    spec: Option<&BridgeSpec>,
    preferred: Option<&BridgeSpec>,
) -> Result<Advertiser, TransportError> {
    let scanned = scan(radio, spec, preferred).await;
    let Sighting { peer, octets, name, .. } =
        scanned.map_err(|Missed { error, said, .. }| {
            // No supervisor logs this search's failure, so the stack's words are logged here.
            if let Some(said) = &said {
                tracing::warn!(reason = %error, said = %said, "the Bluetooth search failed");
            }
            error
        })?;
    Ok(Advertiser { octets, name, address: peer })
}

/// Whether `msg` is the P4's notice that a USB host took the queue from this central.
#[must_use]
pub fn is_takeover(msg: &BridgeToHost) -> bool {
    matches!(msg, BridgeToHost::Error { message } if message.as_str() == USB_TOOK_BRIDGE)
}

/// Whether a link that dropped `after` connecting, with no `Ready` heard, reads as the C6
/// dropping a central that holds no bond. `None` when the link was up before this connection
/// tried, so nothing says when the C6's deadline started, and the timing proves nothing.
#[must_use]
pub fn dropped_as_unbonded(after: Option<Duration>, announced: bool) -> bool {
    !announced && after.is_some_and(|after| UNBONDED_DROP.contains(&after))
}

/// Where a connection looks for its bridge ([`look`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Look {
    /// The remembered Bluetooth address to connect to without a scan, when the OS lists it.
    pub direct: Option<String>,
    /// The bridge a scan prefers among those it hears.
    pub preferred: Option<BridgeSpec>,
}

/// Where a connection looks for the bridge `spec` names, any without one, given the bridge
/// `remembered` with its Bluetooth `address`, and whether a connection straight to that address
/// has `failed`.
///
/// The address is tried first while it stands for a bridge `spec` names and no connection
/// straight to it has failed. After that a scan looks, preferring the bridge `spec` names, or
/// unnamed the remembered one, and taking another only in its absence.
#[must_use]
pub fn look(
    spec: Option<&BridgeSpec>,
    remembered: Option<Mac>,
    address: Option<String>,
    failed: bool,
) -> Look {
    // The remembered address stands for the remembered bridge, so only when that is the one
    // wanted.
    let wanted = spec.is_none_or(|spec| remembered.is_some_and(|mac| spec.matches_address(&mac)));
    let direct = address.filter(|_| wanted && !failed);
    let preferred = match spec {
        Some(spec) => Some(spec.clone()),
        None => remembered.map(BridgeSpec::Mac),
    };
    Look { direct, preferred }
}

/// The bridge a connection's first `Ready` must name: the one the run `settled` on, once it has,
/// since that already matched `spec`, else the bridge `spec` names.
#[must_use]
pub fn settled_spec(spec: Option<&BridgeSpec>, settled: Option<Mac>) -> Option<BridgeSpec> {
    match settled {
        Some(mac) => Some(BridgeSpec::Mac(mac)),
        None => spec.cloned(),
    }
}

/// The one bridge among those `heard`, which holds at least one, each with its advertised octets
/// and whether it is advertising now: those advertising when any is, since BlueZ also lists the
/// bridges it has bonded, heard or not; then those `preferred` names when any is.
///
/// # Errors
/// [`TransportError::SeveralAdvertising`] when that leaves more than one.
pub fn choose<P>(
    mut heard: Vec<([u8; 2], bool, P)>,
    preferred: Option<&BridgeSpec>,
) -> Result<P, TransportError> {
    if heard.iter().any(|(_, live, _)| *live) {
        heard.retain(|(_, live, _)| *live);
    }
    if heard.iter().any(|(octets, _, _)| matches_octets(preferred, *octets)) {
        heard.retain(|(octets, _, _)| matches_octets(preferred, *octets));
    }
    if let [_] = heard.as_slice() {
        return Ok(heard.remove(0).2);
    }
    let mut octets: Vec<[u8; 2]> = heard.into_iter().map(|(octets, _, _)| octets).collect();
    octets.sort_unstable();
    let bridges: Vec<String> = octets.iter().map(|o| mac::octets(o).to_string()).collect();
    Err(TransportError::SeveralAdvertising { bridges: bridges.join(", ") })
}

/// One write to Down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownWrite {
    /// The write's value.
    pub bytes: Vec<u8>,
    /// How it goes.
    pub kind: WriteKind,
}

/// The writes to Down that carry the host's frames, a group at a time: [`Self::offer`] frames, then
/// [`Self::take`] their writes.
#[derive(Debug)]
pub struct DownWriter {
    /// The most bytes one write carries.
    piece: usize,
    /// Whether the next frame offered is this connection's first, which goes behind a `0x00`.
    lead: bool,
    /// The frames offered since the last take, encoded end to end.
    run: Vec<u8>,
}

impl DownWriter {
    /// A writer for a connection just made, at ATT MTU `mtu`: its pieces are the MTU less its
    /// header, at most [`DOWN_VALUE_MAX`], and its first frame is encoded behind a `0x00`.
    #[must_use]
    pub fn new(mtu: u16) -> Self {
        Self { piece: piece_for(mtu), lead: true, run: Vec::new() }
    }

    /// Add `cmd`'s frame to the group, encoded as on USB and, as the connection's first, behind a
    /// `0x00`: `false` when the group is full, and the frame is not taken. A frame too large for
    /// any group is taken into an empty one.
    ///
    /// # Errors
    /// [`LinkError`] if `cmd` does not fit a frame.
    pub fn offer(&mut self, cmd: &HostToBridge) -> Result<bool, LinkError> {
        let mut buf = [0u8; MAX_HOST_FRAME + 1];
        let len = encode_for_wire(cmd, self.lead, &mut buf)?;
        let writes = (self.run.len() + len).div_ceil(self.piece);
        if !self.run.is_empty() && writes > GROUP_WRITES {
            return Ok(false);
        }
        self.run.extend_from_slice(&buf[..len]);
        self.lead = false;
        Ok(true)
    }

    /// The group's writes, and an empty group after it: the offered frames cut into writes
    /// without response, the last a request. None when nothing was offered.
    pub fn take(&mut self) -> Vec<DownWrite> {
        let run = std::mem::take(&mut self.run);
        let mut writes: Vec<DownWrite> = run
            .chunks(self.piece)
            .map(|bytes| DownWrite { bytes: bytes.to_vec(), kind: WriteKind::Command })
            .collect();
        if let Some(last) = writes.last_mut() {
            last.kind = WriteKind::Request;
        }
        writes
    }
}

/// What one notification's bytes came to, in order.
// Large because a message carries an inline node record, as `LinkEvent::Message` does. Each is
// handed on at once, and boxing it would allocate for every frame.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Heard {
    /// For the engine.
    Event(LinkEvent),
    /// This connection's first `Ready`, naming the bridge it proves: remember it.
    Proved(Mac),
    /// A `Ready` from a bridge the spec does not name, which shares only its advertised octets.
    WrongBridge(Mac),
}

/// One subscription's reading of Up: notifications split frames anywhere, so bytes go through a
/// [`FrameAccumulator`] exactly as a serial port's do, then this connection's [`Gate`].
#[derive(Debug)]
pub struct Inbound {
    acc: FrameAccumulator<MAX_FRAME>,
    gate: Gate,
    spec: Option<BridgeSpec>,
    /// Whether a `Ready` has proved the board on this connection.
    proved: bool,
}

impl Inbound {
    /// A subscription that has heard nothing, for the bridge `spec` names.
    #[must_use]
    pub fn new(spec: Option<BridgeSpec>) -> Self {
        Self { acc: FrameAccumulator::new(), gate: Gate::new(), spec, proved: false }
    }

    /// Whether the stream has started: a `Ready` of either kind since the subscription or the
    /// last takeover. The bridge has answered, whether or not this host reads its rest.
    #[must_use]
    pub fn announced(&self) -> bool {
        self.gate.started()
    }

    /// Take one notification's bytes, arriving at `now`.
    pub fn feed(&mut self, bytes: &[u8], now: Instant) -> Vec<Heard> {
        let mut heard = Vec::new();
        for &byte in bytes {
            let Some(frame) = self.acc.push(byte) else { continue };
            match decode_frame(frame, self.gate.reads()) {
                Ok(Some(msg)) if is_takeover(&msg) && self.gate.announced() => {
                    // The stream starts afresh at the handback, with a `Ready` of the same life.
                    self.gate.restart();
                    heard.push(Heard::Event(LinkEvent::Disconnected {
                        reason: crate::USB_TOOK_DEVICE.to_owned(),
                        cause: DisconnectCause::UsbTookBridge,
                    }));
                }
                Ok(Some(msg)) => match self.gate.admit(msg, now) {
                    Admitted::Ready { info, fresh, .. } => {
                        if let Some(spec) = &self.spec
                            && !spec.matches_address(&info.mac)
                        {
                            heard.push(Heard::WrongBridge(info.mac));
                            return heard;
                        }
                        if !self.proved {
                            self.proved = true;
                            heard.push(Heard::Proved(info.mac));
                        }
                        let event = if fresh {
                            LinkEvent::Connected(info)
                        } else {
                            LinkEvent::Again(info.core())
                        };
                        heard.push(Heard::Event(event));
                    }
                    // A bridge whose rest this host cannot read. The address is in the frozen
                    // core, so it is checked and proves the bridge as any `Ready` does.
                    Admitted::Unread { core, fresh } => {
                        if let Some(spec) = &self.spec
                            && !spec.matches_address(&core.mac)
                        {
                            heard.push(Heard::WrongBridge(core.mac));
                            return heard;
                        }
                        if !self.proved {
                            self.proved = true;
                            heard.push(Heard::Proved(core.mac));
                        }
                        let core = BridgeCore::unread(&core);
                        heard.push(Heard::Event(LinkEvent::Incompatible { core, fresh }));
                    }
                    Admitted::Message(msg) => heard.push(Heard::Event(LinkEvent::Message(msg))),
                    Admitted::Stale => {}
                },
                // A sound frame of a code this host does not read: a later build's message, or
                // any but the core's from a bridge not yet known to be readable.
                Ok(None) => tracing::debug!("skipped a frame this host does not read"),
                Err(e) => {
                    tracing::debug!(error = %e, "undecodable frame over Bluetooth");
                    heard.push(Heard::Event(LinkEvent::Garbled(e)));
                }
            }
        }
        heard
    }
}

/// How one connection ended.
enum End {
    /// The engine dropped its handle.
    HandleDropped,
    /// It ended, for this reason and cause, after announcing a bridge or before. `said` is the
    /// stack's words, for the log alone (§ "What reaches the operator").
    Over { reason: String, cause: DisconnectCause, announced: bool, said: Option<String> },
}

impl End {
    fn failed(reason: impl Into<String>) -> Self {
        let reason = reason.into();
        Self::Over { reason, cause: DisconnectCause::Other, announced: false, said: None }
    }
}

/// What a try ended on, for the cause it reports ([`cause_of`]).
#[derive(Debug, Clone, Copy)]
enum EndedOn<'a> {
    /// A radio call's failure past the search, of this kind.
    Radio(RadioErrorKind),
    /// The search's failure, a radio call's among them ([`TransportError::Radio`]).
    Search(&'a TransportError),
}

/// The cause a try that ended on `ended` reports: the one place a cause is named for a failure
/// (§ "Causes a front end acts on"). [`RadioErrorKind::NotBonded`] is [`refusal`]'s only where the
/// C6 answers. [`DisconnectCause::MaybeNotBonded`] is [`RadioErrorKind::PairingFailed`]'s here, and
/// the drop's timing in `connect`, which words both ([`reworded`]). A `PairingFailed` that is a
/// lapsed pairing request reaches here as [`RadioErrorKind::PairingNotAccepted`] ([`subscribe`]).
const fn cause_of(ended: EndedOn<'_>) -> DisconnectCause {
    match ended {
        EndedOn::Radio(RadioErrorKind::PoweredOff) => DisconnectCause::RadioOff,
        EndedOn::Radio(RadioErrorKind::Unauthorized) => DisconnectCause::NotAuthorized,
        EndedOn::Radio(RadioErrorKind::LocationRefused) => DisconnectCause::LocationRefused,
        EndedOn::Radio(RadioErrorKind::LocationOff) => DisconnectCause::LocationOff,
        EndedOn::Radio(RadioErrorKind::PeerForgotBond) => DisconnectCause::StaleBond,
        EndedOn::Radio(RadioErrorKind::NoBond) => DisconnectCause::NoBond,
        EndedOn::Radio(RadioErrorKind::PairingFailed) => DisconnectCause::MaybeNotBonded,
        EndedOn::Radio(RadioErrorKind::PairingNotAccepted) => DisconnectCause::PairingNotAccepted,
        EndedOn::Radio(
            RadioErrorKind::NoAdapter
            | RadioErrorKind::NotBonded
            | RadioErrorKind::Disconnected
            | RadioErrorKind::NoService
            | RadioErrorKind::Other,
        ) => DisconnectCause::Other,
        EndedOn::Search(TransportError::NotFound { .. }) => DisconnectCause::NotAdvertising,
        EndedOn::Search(TransportError::SeveralAdvertising { .. }) => {
            DisconnectCause::SeveralAdvertising
        }
        // This host's own Bluetooth failed the search, unless the OS named the remedy.
        EndedOn::Search(TransportError::Radio { kind, .. }) => match kind {
            RadioErrorKind::PoweredOff => DisconnectCause::RadioOff,
            RadioErrorKind::Unauthorized => DisconnectCause::NotAuthorized,
            RadioErrorKind::LocationRefused => DisconnectCause::LocationRefused,
            RadioErrorKind::LocationOff => DisconnectCause::LocationOff,
            RadioErrorKind::PeerForgotBond => DisconnectCause::StaleBond,
            RadioErrorKind::NoBond => DisconnectCause::NoBond,
            RadioErrorKind::PairingNotAccepted => DisconnectCause::PairingNotAccepted,
            RadioErrorKind::NoAdapter
            | RadioErrorKind::NotBonded
            | RadioErrorKind::Disconnected
            | RadioErrorKind::NoService
            | RadioErrorKind::PairingFailed
            | RadioErrorKind::Other => DisconnectCause::RadioFailed,
        },
        EndedOn::Search(TransportError::NoAdapter) => DisconnectCause::RadioFailed,
        EndedOn::Search(_) => DisconnectCause::Other,
    }
}

/// Why a search gave no bridge: what a caller of [`find_advertiser`] is told, and the cause a try
/// reports.
#[derive(Debug)]
struct Missed {
    error: TransportError,
    cause: DisconnectCause,
    /// The stack's words, for the log: [`TransportError::NoAdapter`] carries none of its own.
    said: Option<String>,
}

impl Missed {
    /// A radio call's failure during the search.
    fn radio(error: RadioError) -> Self {
        let said = Some(error.text.clone());
        Self { said, ..Self::from(transport_error(error)) }
    }
}

impl From<TransportError> for Missed {
    fn from(error: TransportError) -> Self {
        let said = error.said().map(str::to_owned);
        Self { cause: cause_of(EndedOn::Search(&error)), error, said }
    }
}

/// Why a connection's call failed: the operator's line and cause, and the stack's words for the
/// log.
struct Failure {
    reason: String,
    cause: DisconnectCause,
    said: Option<String>,
}

impl Failure {
    fn other(reason: impl Into<String>) -> Self {
        Self { reason: reason.into(), cause: DisconnectCause::Other, said: None }
    }

    /// A radio call's failure `error`, for `reason`, the stage's line: its kind names the cause,
    /// and its words go to the log. A kind the OS names says its own line, whatever the stage, so
    /// the fix it gives is the cause's.
    fn radio(reason: impl Into<String>, error: RadioError) -> Self {
        let cause = cause_of(EndedOn::Radio(error.kind));
        let reason = match error.kind {
            RadioErrorKind::PoweredOff
            | RadioErrorKind::Unauthorized
            | RadioErrorKind::LocationRefused
            | RadioErrorKind::LocationOff
            | RadioErrorKind::PeerForgotBond
            | RadioErrorKind::NoBond
            | RadioErrorKind::PairingNotAccepted => reasons::radio_failed(error.kind).to_owned(),
            RadioErrorKind::NoAdapter
            | RadioErrorKind::NotBonded
            | RadioErrorKind::Disconnected
            | RadioErrorKind::NoService
            | RadioErrorKind::PairingFailed
            | RadioErrorKind::Other => reason.into(),
        };
        Self { reason, cause, said: Some(error.text) }
    }

    /// The connection's end it makes, after announcing a bridge or before.
    fn end(self, announced: bool) -> End {
        let Self { reason, cause, said } = self;
        End::Over { reason, cause, announced, said }
    }
}

/// The bridge a run settled on, once a connection announced it, and its peer.
struct Settled {
    mac: Mac,
    peer: String,
}

/// Where a run's tries look, from what its earlier tries found.
#[derive(Default)]
struct Course {
    /// The bridge this run settled on, once a connection announced it; never another after.
    settled: Option<Settled>,
    /// A connection straight to the remembered address failed, so every later try scans, until a
    /// scan fails for want of location.
    direct_failed: bool,
    /// The location problem the last scan failed with.
    location: Option<Told>,
    /// How the last connect straight to the remembered address ended, when that has a remedy of
    /// its own. It stands over `location` (§ "A location problem stays the one reported").
    unreached: Option<Told>,
    /// A settled try timed out on macOS, so every later try scans for the settled bridge, and
    /// waits on the OS's pairing, until the bridge answers with a `Ready` (§ "A bond only this
    /// host holds is a timeout on macOS").
    scan_settled: bool,
}

/// What the operator is told of a link down: its line and cause.
type Told = (String, DisconnectCause);

impl Course {
    /// Take an unsettled search that ended the try as `end`. One that wants location sends the
    /// next try straight to the remembered address again, since no scan can find it.
    fn missed(&mut self, end: &End) {
        match end {
            End::Over {
                reason,
                cause: cause @ (DisconnectCause::LocationRefused | DisconnectCause::LocationOff),
                ..
            } => {
                self.direct_failed = false;
                self.location = Some((reason.clone(), *cause));
            }
            End::Over { .. } | End::HandleDropped => self.nothing_stands(),
        }
    }

    /// Take the peer an unsettled search gave. One a scan found shows that scans work.
    fn found(&mut self, found: &Found) {
        if found.direct {
            self.direct_failed = true;
        } else {
            self.nothing_stands();
        }
    }

    /// Take the `end` of a connect straight to the remembered address.
    fn direct_ended(&mut self, end: &End) {
        self.unreached = match end {
            End::Over { reason, cause, .. } if !yields_to_location(*cause) => {
                Some((reason.clone(), *cause))
            }
            End::Over { .. } | End::HandleDropped => None,
        };
    }

    /// No earlier try's end is reported in place of a later one's.
    fn nothing_stands(&mut self) {
        self.location = None;
        self.unreached = None;
    }

    /// What the operator is told after a try that ended as `ended`: the problem that stands, or
    /// that end.
    fn told(&self, ended: Told) -> Told {
        self.unreached.clone().or_else(|| self.location.clone()).unwrap_or(ended)
    }
}

/// Whether a direct connect that ended with `cause` leaves the location problem the one reported:
/// it names nothing the operator can fix but the bridge's power and range, or is that problem
/// itself. Every other cause names what keeps the bridge from this host, in its own line on each
/// front end.
const fn yields_to_location(cause: DisconnectCause) -> bool {
    match cause {
        DisconnectCause::Other
        | DisconnectCause::LocationRefused
        | DisconnectCause::LocationOff => true,
        DisconnectCause::RadioFailed
        | DisconnectCause::UsbTookBridge
        | DisconnectCause::AwaitingPairing
        | DisconnectCause::AwaitingReady
        | DisconnectCause::NotBonded
        | DisconnectCause::MaybeNotBonded
        | DisconnectCause::RadioOff
        | DisconnectCause::NotAuthorized
        | DisconnectCause::StaleBond
        | DisconnectCause::NoBond
        | DisconnectCause::PairingNotAccepted
        | DisconnectCause::NotAdvertising
        | DisconnectCause::SeveralAdvertising => false,
    }
}

/// A [`RadioError`] of the search as the transport reports it: worded by its kind, its words kept
/// for the log.
fn transport_error(error: RadioError) -> TransportError {
    match error.kind {
        RadioErrorKind::NoAdapter => TransportError::NoAdapter,
        kind => TransportError::Radio { kind, said: error.text },
    }
}

/// The wait before a run's next try, from how its tries ended (§ "Reconnecting").
#[derive(Debug, Clone, Copy)]
struct Backoff {
    /// The first ordinary wait: the transport's `reconnect_delay`.
    first: Duration,
    /// The next ordinary wait, from `first` again after a refusal.
    ordinary: Duration,
    /// The last wait after a refused try, while refusals repeat with nothing between them but
    /// scans that wanted location.
    refused: Option<Duration>,
}

impl Backoff {
    const fn new(first: Duration) -> Self {
        Self { first, ordinary: first, refused: None }
    }

    /// Start over, after a try that announced a bridge: its wait is `first`.
    const fn reset(&mut self) -> Duration {
        *self = Self::new(self.first);
        self.first
    }

    /// The wait after a try that ended unannounced with `cause`. Refusals wait from
    /// [`REFUSED_RETRY_FIRST`], doubling to [`REFUSED_RETRY_MAX`]. Any other end waits the
    /// ordinary delay, doubling to [`MAX_RETRY_DELAY`], from `first` again after a refusal, and
    /// ends the refusals' doubling unless it wanted location (§ "Reconnecting").
    fn after(&mut self, cause: DisconnectCause) -> Duration {
        match cause {
            DisconnectCause::NotBonded | DisconnectCause::MaybeNotBonded => {
                let wait = self
                    .refused
                    .map_or(REFUSED_RETRY_FIRST, |last| (last * 2).min(REFUSED_RETRY_MAX));
                self.refused = Some(wait);
                self.ordinary = self.first;
                wait
            }
            DisconnectCause::LocationRefused | DisconnectCause::LocationOff => self.ordinary(),
            DisconnectCause::Other
            | DisconnectCause::RadioFailed
            | DisconnectCause::UsbTookBridge
            | DisconnectCause::AwaitingPairing
            | DisconnectCause::AwaitingReady
            | DisconnectCause::RadioOff
            | DisconnectCause::NotAuthorized
            | DisconnectCause::StaleBond
            | DisconnectCause::NoBond
            | DisconnectCause::PairingNotAccepted
            | DisconnectCause::NotAdvertising
            | DisconnectCause::SeveralAdvertising => {
                self.refused = None;
                self.ordinary()
            }
        }
    }

    /// The ordinary wait due, doubling the next.
    fn ordinary(&mut self) -> Duration {
        let wait = self.ordinary;
        self.ordinary = (wait * 2).min(MAX_RETRY_DELAY);
        wait
    }
}

/// Keep a link up: find the bridge, serve the connection, report the failure, try again.
async fn supervise(transport: BleTransport, mut plumbing: LinkPlumbing) {
    let mut previous = LastDown::default();
    let mut backoff = Backoff::new(transport.reconnect_delay);
    let mut course = Course::default();
    loop {
        // The location problem before this try, to log one that lasts once.
        let stood = course.location.clone();
        let unreported = previous.is_none() && stood.is_none();
        let end = attempt(&transport, &mut plumbing, &mut course, unreported);
        let (reason, cause, said) = match end.await {
            End::HandleDropped => return,
            End::Over {
                reason,
                cause: cause @ (DisconnectCause::NoBond | DisconnectCause::PairingNotAccepted),
                said,
                ..
            } => {
                // Only a new transport from the operator's Connect may pair, or raise again a
                // request they did not accept, so the run ends here (§ "Only the operator's
                // Connect pairs").
                tracing::warn!(
                    reason = %reason,
                    cause = ?cause,
                    said = said.as_deref(),
                    "Bluetooth link down"
                );
                let down = LinkEvent::Disconnected { reason, cause };
                let _ = plumbing.events.send(down).await;
                return;
            }
            End::Over { reason, cause, announced: true, said } => {
                tracing::warn!(
                    reason = %reason,
                    cause = ?cause,
                    said = said.as_deref(),
                    "Bluetooth link down"
                );
                previous = LastDown::default();
                course.nothing_stands();
                let wait = backoff.reset();
                let down = LinkEvent::Disconnected { reason, cause };
                if plumbing.events.send(down).await.is_err() {
                    return;
                }
                if !wait_unless_closed(&plumbing, wait).await {
                    return;
                }
                continue;
            }
            End::Over { reason, cause, announced: false, said } => (reason, cause, said),
        };
        let said = said.as_deref();
        let wait = backoff.after(cause);
        // The location failures are told apart from the direct connects' between them, each of
        // which would otherwise read as new after the other.
        let repeated = match &course.location {
            Some((_, wanted)) if *wanted == cause => stood == course.location,
            _ => previous.repeats(&reason, said),
        };
        if repeated {
            tracing::debug!(reason = %reason, cause = ?cause, said, "Bluetooth link still down");
        } else {
            tracing::warn!(
                reason = %reason,
                cause = ?cause,
                said,
                retry_in = ?wait,
                "Bluetooth link down"
            );
        }
        let (reason, cause) = course.told((reason, cause));
        let down = LinkEvent::Disconnected { reason, cause };
        if plumbing.events.send(down).await.is_err() {
            return;
        }
        if !wait_unless_closed(&plumbing, wait).await {
            return;
        }
    }
}

/// Sleep `delay`, unless the handle goes first: `false` then.
async fn wait_unless_closed(plumbing: &LinkPlumbing, delay: Duration) -> bool {
    tokio::select! {
        () = tokio::time::sleep(delay) => true,
        () = plumbing.events.closed() => false,
    }
}

/// One try: the peer, then the connection. A try that connects straight to the remembered
/// address sets `direct_failed`, and its end may stand over the scans' ([`Course::direct_ended`]).
/// A scan that fails for want of location clears `direct_failed` ([`Course::missed`]), and a
/// connection that announces a bridge makes it moot, since it settles the run. A settled try
/// reconnects to the settled peer without a scan, unless `scan_settled` sends it through a scan
/// for the settled bridge.
async fn attempt(
    transport: &BleTransport,
    plumbing: &mut LinkPlumbing,
    course: &mut Course,
    unreported: bool,
) -> End {
    let found = match &course.settled {
        Some(Settled { mac, peer }) if !course.scan_settled => Found {
            peer: peer.clone(),
            octets: Some([mac[4], mac[5]]),
            direct: false,
            heard: false,
        },
        Some(Settled { mac, .. }) => {
            match unless_dropped(rescan(&*transport.radio, *mac), transport, plumbing).await {
                Ok(found) => found,
                Err(end) => return end,
            }
        }
        None => {
            match unless_dropped(find(transport, course.direct_failed), transport, plumbing).await {
                Ok(found) => {
                    course.found(&found);
                    found
                }
                Err(end) => {
                    course.missed(&end);
                    return end;
                }
            }
        }
    };
    let direct = found.direct;
    let end = connect(transport, plumbing, course, unreported, found).await;
    if direct {
        course.direct_ended(&end);
    }
    end
}

/// Wait for `search` unless the handle goes first, which stops the scan it may have started. A
/// search that gave no bridge ends the try.
async fn unless_dropped(
    search: impl Future<Output = Result<Found, Missed>>,
    transport: &BleTransport,
    plumbing: &LinkPlumbing,
) -> Result<Found, End> {
    let found = tokio::select! {
        found = search => found,
        () = plumbing.events.closed() => {
            transport.radio.stop_scan().await;
            return Err(End::HandleDropped);
        }
    };
    found.map_err(|Missed { error, cause, said }| End::Over {
        reason: error.to_string(),
        cause,
        announced: false,
        said,
    })
}

/// The peer a try connects to ([`find`]).
struct Found {
    peer: String,
    /// The octets its id carries, when known.
    octets: Option<[u8; 2]>,
    /// Whether it is the remembered one, reached without a scan.
    direct: bool,
    /// Whether the scan that found it heard it advertising.
    heard: bool,
}

/// The peer to connect to, by [`look`]: the remembered one when the OS lists it and unless
/// `direct_failed`, else the one a scan hears advertising the id.
async fn find(transport: &BleTransport, direct_failed: bool) -> Result<Found, Missed> {
    let radio = &*transport.radio;
    let spec = transport.spec.as_ref();
    let Look { direct, preferred } =
        look(spec, transport.memory.recall(), transport.memory.recall_bluetooth(), direct_failed);
    if let Some(remembered) = direct
        && let Some(Recalled { peer, octets }) = within(
            RECALL_WITHIN,
            radio.recall(&remembered),
            "did not look up the remembered device",
        )
        .await?
    {
        return Ok(Found { peer, octets, direct: true, heard: false });
    }
    let Sighting { peer, octets, live, .. } = scan(radio, spec, preferred.as_ref()).await?;
    Ok(Found { peer, octets: Some(octets), direct: false, heard: live })
}

/// The peer of the bridge at `mac`, the one the run settled on, by a scan for it alone. The
/// address gives both octets, so the scan ends as soon as it hears the bridge advertising.
async fn rescan(radio: &dyn Radio, mac: Mac) -> Result<Found, Missed> {
    let spec = BridgeSpec::Mac(mac);
    let Sighting { peer, octets, live, .. } = scan(radio, Some(&spec), Some(&spec)).await?;
    Ok(Found { peer, octets: Some(octets), direct: false, heard: live })
}

/// A bridge a scan heard, as [`choose`] takes it: its octets and whether it is advertising,
/// beside its sighting.
type Bridge = ([u8; 2], bool, Sighting);

/// The bridges one scan has heard that `spec` names, by peer, each merged across its sightings.
struct Hearing<'a> {
    spec: Option<&'a BridgeSpec>,
    bridges: Vec<Sighting>,
}

impl<'a> Hearing<'a> {
    fn new(spec: Option<&'a BridgeSpec>) -> Self {
        Self { spec, bridges: Vec::new() }
    }

    /// Whether the scan can end before [`LISTEN_FOR`]: the spec gives both octets, so it names
    /// one bridge, and that bridge has been heard advertising.
    fn settled(&self) -> bool {
        self.spec.and_then(named_octets).is_some() && self.bridges.iter().any(|kept| kept.live)
    }

    /// Take a sighting. A bridge `spec` names is kept, and one already kept is marked advertising
    /// once a sighting says so, and takes the first name one gives.
    fn note(&mut self, sighting: Sighting) {
        if !matches_octets(self.spec, sighting.octets) {
            return;
        }
        match self.bridges.iter_mut().find(|kept| kept.peer == sighting.peer) {
            Some(kept) => {
                kept.live |= sighting.live;
                kept.name = kept.name.take().or(sighting.name);
            }
            None => self.bridges.push(sighting),
        }
    }

    /// The bridges heard, as [`choose`] takes them.
    fn into_bridges(self) -> Vec<Bridge> {
        self.bridges.into_iter().map(|kept| (kept.octets, kept.live, kept)).collect()
    }
}

/// Scan through `radio` for up to [`SCAN_FOR`] for a bridge `spec` names, preferring one
/// `preferred` names, and return what was heard of it.
async fn scan(
    radio: &dyn Radio,
    spec: Option<&BridgeSpec>,
    preferred: Option<&BridgeSpec>,
) -> Result<Sighting, Missed> {
    radio.scan_slot().await;
    let started = within(SCAN_START_WITHIN, radio.scan(), "did not start a scan").await;
    let mut sightings = match started {
        Ok(sightings) => sightings,
        Err(missed) => {
            // A scan the OS starts late runs on, unread.
            radio.stop_scan().await;
            return Err(missed);
        }
    };
    let heard = listen(radio, &mut sightings, spec).await;
    radio.stop_scan().await;
    choose(heard?, preferred).map_err(Missed::from)
}

/// The bridge `spec` names, for the operator's lines: its last two octets when the spec gives
/// both, else the spec as written.
fn sought(spec: &BridgeSpec) -> String {
    named_octets(spec).map_or_else(|| spec.to_string(), |octets| mac::octets(&octets).to_string())
}

/// Read `sightings` until a bridge `spec` names is heard: at once when the spec gives both its
/// octets and it is heard advertising ([`Hearing::settled`]), else once [`LISTEN_FOR`] has
/// passed. At that point the OS's listing is read once ([`Radio::known`]), for a bridge that
/// raised no event.
async fn listen(
    radio: &dyn Radio,
    sightings: &mut BoxStream<'static, Sighting>,
    spec: Option<&BridgeSpec>,
) -> Result<Vec<Bridge>, Missed> {
    let started = tokio::time::Instant::now();
    let (listened, give_up) = (started + LISTEN_FOR, started + SCAN_FOR);
    let mut hearing = Hearing::new(spec);
    let mut listed = false;
    loop {
        if hearing.settled() {
            break;
        }
        if !listed && tokio::time::Instant::now() >= listened {
            listed = true;
            for sighting in within(LIST_WITHIN, radio.known(), "did not list its devices").await? {
                hearing.note(sighting);
            }
        }
        if listed && !hearing.bridges.is_empty() {
            break;
        }
        if tokio::time::Instant::now() >= give_up {
            let not_found =
                TransportError::NotFound { bridge: spec.map(sought), secs: SCAN_FOR.as_secs() };
            return Err(not_found.into());
        }
        let wake = if listed { give_up } else { listened };
        tokio::select! {
            sighting = sightings.next() => match sighting {
                Some(sighting) => hearing.note(sighting),
                None => {
                    let said = "the Bluetooth adapter stopped reporting".to_owned();
                    return Err(TransportError::Radio { kind: RadioErrorKind::Other, said }.into());
                }
            },
            () = tokio::time::sleep_until(wake) => {}
        }
    }
    Ok(hearing.into_bridges())
}

/// `call`, a radio call of the search, for up to `limit`. One that does not answer in time ends
/// the try as the adapter that `did_not` answer, retried as any failed try is.
async fn within<T>(
    limit: Duration,
    call: impl Future<Output = Result<T, RadioError>>,
    did_not: &str,
) -> Result<T, Missed> {
    timed(limit, call, did_not).await.map_err(Missed::radio)
}

/// `call` for up to `limit`, failing as [`RadioErrorKind::Other`], the adapter that `did_not`
/// answer, when it does not answer in time.
async fn timed<T>(
    limit: Duration,
    call: impl Future<Output = Result<T, RadioError>>,
    did_not: &str,
) -> Result<T, RadioError> {
    tokio::time::timeout(limit, call).await.unwrap_or_else(|_| {
        Err(RadioError::new(RadioErrorKind::Other, format!("the Bluetooth adapter {did_not}")))
    })
}

/// What a [`survey`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Survey {
    /// Every bridge heard or listed, sorted by octets.
    pub found: Vec<Sighting>,
    /// Why nothing was heard: the scan wanted location ([`RadioErrorKind::wants_location`]), so
    /// `found` is what the OS lists alone, and none of it is known to be near.
    pub unheard: Option<RadioError>,
}

/// Listen through `radio` for `listen_for` and list every bridge heard or listed, for a picker:
/// the latest sighting of each peer the scan heard, then each the OS lists that it did not,
/// sorted by octets. It takes no spec and chooses nothing. Where the scan wants location, it gives
/// what the OS lists beside that failure ([`Survey::unheard`]).
///
/// # Errors
/// The radio's own failure, its kind kept, so a phone names the remedy: the scan's start or the
/// OS's listing, or either not answering within [`SCAN_START_WITHIN`] or [`LIST_WITHIN`], or an
/// adapter that stops reporting. A scan that wants location fails so only when the OS lists no
/// bridge or its listing fails too. The scan is stopped on every way out.
pub async fn survey(radio: &dyn Radio, listen_for: Duration) -> Result<Survey, RadioError> {
    radio.scan_slot().await;
    let surveyed = match timed(SCAN_START_WITHIN, radio.scan(), "did not start a scan").await {
        Ok(sightings) => {
            gather(radio, sightings, listen_for).await.map(|found| Survey { found, unheard: None })
        }
        Err(error) if error.kind.wants_location() => listed_alone(radio, error).await,
        Err(error) => Err(error),
    };
    // On every way out, a timed-out start included: a scan the OS starts late runs on, unread.
    radio.stop_scan().await;
    surveyed
}

/// [`survey`]'s listen over `sightings`, and the OS's listing after it.
async fn gather(
    radio: &dyn Radio,
    mut sightings: BoxStream<'static, Sighting>,
    listen_for: Duration,
) -> Result<Vec<Sighting>, RadioError> {
    let until = tokio::time::Instant::now() + listen_for;
    let mut heard: Vec<Sighting> = Vec::new();
    loop {
        tokio::select! {
            sighting = sightings.next() => match sighting {
                Some(sighting) => match heard.iter_mut().find(|kept| kept.peer == sighting.peer) {
                    Some(kept) => *kept = sighting,
                    None => heard.push(sighting),
                },
                None => {
                    let stopped = "the Bluetooth adapter stopped reporting";
                    return Err(RadioError::new(RadioErrorKind::Other, stopped));
                }
            },
            () = tokio::time::sleep_until(until) => break,
        }
    }
    with_listed(radio, heard).await
}

/// [`survey`]'s answer where the scan failed as `refused`, for want of location: what the OS lists
/// beside `refused`, or `refused` alone when that is nothing.
async fn listed_alone(radio: &dyn Radio, refused: RadioError) -> Result<Survey, RadioError> {
    match with_listed(radio, Vec::new()).await {
        Ok(found) if !found.is_empty() => Ok(Survey { found, unheard: Some(refused) }),
        Ok(_) => Err(refused),
        Err(error) => {
            listing_failed(&error);
            Err(refused)
        }
    }
}

/// `heard`, then each bridge the OS lists that is not among them, sorted by octets, for a picker
/// the OS filled in place of a [`survey`]. A listing that fails, or does not answer within
/// [`LIST_WITHIN`], is logged and leaves `heard` alone.
pub async fn beside_listed(radio: &dyn Radio, heard: Vec<Sighting>) -> Vec<Sighting> {
    with_listed(radio, heard.clone()).await.unwrap_or_else(|error| {
        listing_failed(&error);
        heard
    })
}

fn listing_failed(error: &RadioError) {
    tracing::warn!(kind = ?error.kind, said = %error.text, "the OS's listing failed");
}

/// `heard`, then each bridge the OS lists that is not among them, sorted by octets.
async fn with_listed(
    radio: &dyn Radio,
    mut heard: Vec<Sighting>,
) -> Result<Vec<Sighting>, RadioError> {
    for listed in timed(LIST_WITHIN, radio.known(), "did not list its devices").await? {
        if !heard.iter().any(|kept| kept.peer == listed.peer) {
            heard.push(listed);
        }
    }
    heard.sort_by(|a, b| a.octets.cmp(&b.octets).then_with(|| a.peer.cmp(&b.peer)));
    Ok(heard)
}

/// The bridge, for the operator's lines: its advertised `octets` when known, else what the
/// transport's spec names ([`sought`]), else the remembered bridge's last two octets. Never its
/// whole address.
fn label_of(octets: Option<[u8; 2]>, transport: &BleTransport) -> String {
    if let Some(octets) = octets {
        return mac::octets(&octets).to_string();
    }
    match (&transport.spec, transport.memory.recall()) {
        (Some(spec), _) => sought(spec),
        (None, Some(mac)) => mac::short(&mac).to_string(),
        (None, None) => "XX:YY".to_owned(),
    }
}

/// Connect, subscribe to Up and serve the connection until it ends. A settled connect that times
/// out on macOS sets the course's `scan_settled`, and a `Ready` that proves the bridge clears it
/// in [`pump`].
async fn connect(
    transport: &BleTransport,
    plumbing: &mut LinkPlumbing,
    course: &mut Course,
    unreported: bool,
    found: Found,
) -> End {
    // Retrying a failure already reported is not news; `RUST_LOG=debug` keeps them.
    macro_rules! progress {
        ($($arg:tt)*) => {
            if unreported { tracing::info!($($arg)*) } else { tracing::debug!($($arg)*) }
        };
    }
    let radio = &*transport.radio;
    let traits = radio.traits();
    let Found { peer, octets, heard, .. } = found;
    let label = label_of(octets, transport);
    progress!(bridge = %label, "connecting to the device over Bluetooth");
    let bonded = course.settled.is_some() && !course.scan_settled;
    let may_pair = may_pair(transport.may_pair, bonded);

    let connecting = tokio::select! {
        connecting = tokio::time::timeout(CONNECT_WITHIN, radio.connect(&peer, may_pair)) => {
            connecting
        }
        () = plumbing.events.closed() => {
            radio.abandon(&peer).await;
            return End::HandleDropped;
        }
    };
    let Connected { mut connection, made } = match connecting {
        Ok(Ok(connected)) => connected,
        Ok(Err(e)) => {
            return reworded(Failure::radio(reasons::connect_failed(&label), e).end(false), &label);
        }
        Err(_) => {
            // The connect is still pending in the OS, and could complete after this process has
            // gone.
            let _ = tokio::time::timeout(CANCEL_WITHIN, radio.abandon(&peer)).await;
            course.scan_settled |= course.settled.is_some() && traits.macos;
            return End::failed(connect_timeout_text(&label, heard, traits.macos));
        }
    };
    // When this try made the link, since the C6's unbonded deadline runs from the link coming up.
    let connected_at = made.then(tokio::time::Instant::now);
    let context = (peer.as_str(), label.as_str(), unreported);
    let (end, subscribed) =
        serve(&mut *connection, transport, plumbing, course, context, (traits, may_pair)).await;
    let end = match end {
        // The C6 drops an unbonded central about 10 s after it connects, and the timing is all
        // that says so.
        End::Over { announced: false, cause: DisconnectCause::Other, said, .. }
            if dropped_as_unbonded(connected_at.map(|at| at.elapsed()), false)
                && !connection.is_connected().await =>
        {
            maybe_refusal(&label, said).end(false)
        }
        end => reworded(end, &label),
    };
    // A quit lets the bridge go at once; any other end leaves the subscription to the next
    // connection, which the bridge serves from its first `Ready`.
    let unsubscribe = subscribed && matches!(end, End::HandleDropped);
    connection.close(unsubscribe).await;
    end
}

/// The subscription: discover, subscribe, then pump both ways until something ends it. Also
/// whether the subscription completed.
async fn serve(
    connection: &mut dyn Connection,
    transport: &BleTransport,
    plumbing: &mut LinkPlumbing,
    course: &mut Course,
    (peer, label, unreported): (&str, &str, bool),
    (traits, may_pair): (RadioTraits, bool),
) -> (End, bool) {
    let discovered = discover(connection.discover(), label);
    if let Some(end) = unless_closed(discovered, plumbing, false).await {
        return (end, false);
    }
    let pairs = awaits_pairing(traits.pairs_on_connect, may_pair);
    let subscribing = connection.subscribe();
    let subscribed =
        subscribe(subscribing, (label, unreported), pairs, traits.macos, &plumbing.events);
    let mut incoming = match until_closed(subscribed, plumbing, false).await {
        Ok(incoming) => incoming,
        Err(end) => return (end, false),
    };
    let mtu = connection.mtu();
    tracing::info!(bridge = %label, mtu, "subscribed to the device over Bluetooth");

    let end = pump(connection, &mut incoming, (transport, peer, label), plumbing, course).await;
    (end, true)
}

/// Wait for `discovering`, the service discovery, for up to [`CONNECT_WITHIN`].
async fn discover(
    discovering: impl Future<Output = Result<(), RadioError>>,
    label: &str,
) -> Result<(), Failure> {
    match tokio::time::timeout(CONNECT_WITHIN, discovering).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) if e.kind == RadioErrorKind::NoService => {
            Err(Failure { said: Some(e.text), ..Failure::other(reasons::not_a_device(label)) })
        }
        Ok(Err(e)) => Err(Failure::radio(reasons::dropped_before_answer(label), e)),
        Err(_) => Err(Failure::other(reasons::did_not_answer(label))),
    }
}

/// Wait for `subscribing`, the subscription to Up, for [`subscribe_within`]. When the OS `pairs`
/// on the connection and the subscription is unanswered [`PAIRING_NOTICE_AFTER`] in, one
/// [`DisconnectCause::AwaitingPairing`] goes to `events`, worded for macOS when `macos`, and the
/// wait goes on. It is logged at info only while the failure is `unreported`. A subscription that
/// sent that notice and then succeeds sends one [`DisconnectCause::AwaitingReady`]. One that
/// fails as [`RadioErrorKind::PairingFailed`] [`LAPSED_AFTER`] in or later, where the OS `pairs`, is
/// a request nobody answered, and fails as [`RadioErrorKind::PairingNotAccepted`] (§ "Waiting on
/// the OS's pairing"). The C6's refusal for want of a bond is [`refusal`]'s.
async fn subscribe<T>(
    subscribing: impl Future<Output = Result<T, RadioError>>,
    (label, unreported): (&str, bool),
    pairs: bool,
    macos: bool,
    events: &mpsc::Sender<LinkEvent>,
) -> Result<T, Failure> {
    let began = tokio::time::Instant::now();
    let subscribing = tokio::time::timeout(subscribe_within(pairs), subscribing);
    tokio::pin!(subscribing);
    let notice = tokio::time::sleep(PAIRING_NOTICE_AFTER);
    tokio::pin!(notice);
    let mut noticed = !pairs;
    // `noticed` starts set where the OS pairs beforehand, so it cannot say a notice went out.
    let mut sent = false;
    let answered = loop {
        tokio::select! {
            // An answer on the poll the notice falls due is no wait to announce.
            biased;
            answered = &mut subscribing => break answered,
            () = &mut notice, if !noticed => {
                noticed = true;
                // Retrying a failure already reported is not news, as in `connect`.
                if unreported {
                    tracing::info!(bridge = %label, "the subscription waits on the OS's pairing");
                } else {
                    tracing::debug!(bridge = %label, "the subscription waits on the OS's pairing");
                }
                let waiting = LinkEvent::Disconnected {
                    reason: reasons::pairing_notice(label, macos),
                    cause: DisconnectCause::AwaitingPairing,
                };
                // A dropped handle ends the wait in `unless_closed`.
                let _ = events.send(waiting).await;
                sent = true;
            }
        }
    };
    match answered {
        Ok(Ok(subscribed)) => {
            if sent {
                let through = LinkEvent::Disconnected {
                    reason: reasons::ready_notice(label),
                    cause: DisconnectCause::AwaitingReady,
                };
                // A dropped handle ends the connection in `unless_closed`.
                let _ = events.send(through).await;
            }
            Ok(subscribed)
        }
        Ok(Err(e)) if e.kind == RadioErrorKind::NotBonded => Err(refusal(label, e.text)),
        Ok(Err(mut e)) => {
            let lapsed = pairs && began.elapsed() >= LAPSED_AFTER;
            if lapsed && e.kind == RadioErrorKind::PairingFailed {
                e.kind = RadioErrorKind::PairingNotAccepted;
            }
            Err(Failure::radio(reasons::dropped_before_answer(label), e))
        }
        Err(_) => Err(Failure::other(reasons::did_not_answer(label))),
    }
}

/// The timer that asks for a `Ready` with `Identify`. Its first tick is at once.
///
/// Its arm is off while the stream is announced, which can be hours, and a takeover turns it back
/// on. Tokio's default `Burst` would then fire every tick missed meanwhile back to back, each a
/// write request ahead of the engine's commands, so a late tick fires once and the next is a
/// period after it. `pump` also resets it when the gate restarts, so the first `Identify` after
/// a takeover goes out a period later.
fn asker() -> Interval {
    let mut ask = tokio::time::interval(IDENTIFY_EVERY);
    ask.set_missed_tick_behavior(MissedTickBehavior::Delay);
    ask
}

/// Pump a subscribed connection: `incoming` up, commands down, until either side ends. A `Ready`
/// that proves the bridge settles the `course` on it and ends any rescan.
async fn pump(
    connection: &mut dyn Connection,
    incoming: &mut BoxStream<'static, Incoming>,
    (transport, peer, label): (&BleTransport, &str, &str),
    plumbing: &mut LinkPlumbing,
    course: &mut Course,
) -> End {
    // Once settled, only the settled bridge is taken (§ "Finding the bridge").
    let wanted = settled_spec(transport.spec.as_ref(), course.settled.as_ref().map(|s| s.mac));
    let mut inbound = Inbound::new(wanted.clone());
    let mut writer = DownWriter::new(connection.mtu());
    let mut alive = tokio::time::interval(ALIVE_EVERY);
    alive.reset();
    // Its first tick is immediate: the notifications are open, so the `Ready` it brings is heard.
    let mut ask = asker();
    let ready_warn = tokio::time::sleep(READY_WARN_AFTER);
    tokio::pin!(ready_warn);
    let mut warned = false;
    let mut ever_announced = false;
    // Every end of a connection that was up reads alike, whatever the stack said, but the
    // driver's own.
    let dropped = |error: RadioError| {
        if error.text == reasons::FELL_BEHIND {
            Failure::other(reasons::FELL_BEHIND)
        } else {
            Failure::radio(BLUETOOTH_DROPPED, error)
        }
    };

    loop {
        tokio::select! {
            biased;
            heard = incoming.next() => {
                let value = match heard {
                    Some(Incoming::Notified(value)) => value,
                    Some(Incoming::Dropped(e)) => return dropped(e).end(ever_announced),
                    None => {
                        let ended = RadioError::new(RadioErrorKind::Other, "notifications ended");
                        return dropped(ended).end(ever_announced);
                    }
                };
                for heard in inbound.feed(&value, Instant::now()) {
                    match heard {
                        Heard::Proved(mac) => {
                            ever_announced = true;
                            course.settled = Some(Settled { mac, peer: peer.to_owned() });
                            // The bridge answered, so a settled reconnect needs no scan.
                            course.scan_settled = false;
                            transport.memory.remember_bluetooth(mac, peer.to_owned());
                        }
                        Heard::WrongBridge(mac) => {
                            let octets = mac::short(&mac).to_string();
                            let named = wanted.as_ref().map(ToString::to_string);
                            let failure = Failure {
                                said: named.map(|named| format!("{} is not {named}", mac::full(&mac))),
                                ..Failure::other(reasons::wrong_device(&octets))
                            };
                            return failure.end(false);
                        }
                        Heard::Event(event) => {
                            let ready = event.ready();
                            if let Some((core, _)) = &ready {
                                plumbing.compatibility.heard(core);
                            }
                            if ready.is_some_and(|(_, fresh)| fresh) {
                                // Queued before this `Ready`, so stale (§ "Commands wait").
                                let dropped = plumbing.commands.discard();
                                if dropped > 0 {
                                    tracing::debug!(dropped, "dropped commands queued before Ready");
                                }
                            }
                            if let LinkEvent::Disconnected { reason, .. } = &event {
                                tracing::warn!(reason = %reason, "the device let this host go");
                                // The handback is expected, and is no reason to warn again.
                                warned = true;
                                // The gate restarted: ask again a period from now.
                                ask.reset();
                            }
                            if plumbing.events.send(event).await.is_err() {
                                return End::HandleDropped;
                            }
                        }
                    }
                }
            }
            _ = alive.tick() => {
                if !connection.is_connected().await {
                    let gone = RadioError::new(RadioErrorKind::Disconnected, "the OS lost the link");
                    return dropped(gone).end(ever_announced);
                }
            }
            () = &mut ready_warn, if !warned && !inbound.announced() => {
                warned = true;
                tracing::warn!(
                    "no Ready {}s after subscribing; the device may be held by a USB host, \
                     and is waited for",
                    READY_WARN_AFTER.as_secs()
                );
            }
            _ = ask.tick(), if !inbound.announced() => {
                if writer.offer(&HostToBridge::Identify).is_err() {
                    tracing::error!("Identify did not fit in a frame");
                }
                let sent = send(&mut *connection, writer.take(), label);
                if let Some(end) = unless_closed(sent, plumbing, ever_announced).await {
                    return end;
                }
            }
            cmd = plumbing.commands.recv(), if inbound.announced() => {
                let Some(cmd) = cmd else { return End::HandleDropped };
                let taken = group(&mut writer, cmd, &mut plumbing.commands);
                let sent = send(&mut *connection, writer.take(), label);
                let end = unless_closed(sent, plumbing, ever_announced).await;
                // Written, or lost with the connection: done either way.
                plumbing.commands.done(taken);
                if let Some(end) = end {
                    return end;
                }
            }
            // The commands arm is off until the `Ready`, so it cannot say the handle is gone.
            () = plumbing.events.closed() => return End::HandleDropped,
        }
    }
}

/// Wait for `sent` unless the handle goes first: the connection's end when either ends it, after
/// announcing a bridge or before.
async fn unless_closed(
    sent: impl Future<Output = Result<(), Failure>>,
    plumbing: &LinkPlumbing,
    announced: bool,
) -> Option<End> {
    until_closed(sent, plumbing, announced).await.err()
}

/// Wait for `done` unless the handle goes first: what it gave, else the connection's end when
/// either ends it, after announcing a bridge or before.
async fn until_closed<T>(
    done: impl Future<Output = Result<T, Failure>>,
    plumbing: &LinkPlumbing,
    announced: bool,
) -> Result<T, End> {
    let done = tokio::select! {
        done = done => done,
        () = plumbing.events.closed() => return Err(End::HandleDropped),
    };
    done.map_err(|failure| failure.end(announced))
}

/// Offer `first`, then every command already queued, to `writer`'s group until it refuses one,
/// which is held for the next group. Returns how many commands the group took, counting one
/// dropped for not fitting a frame.
fn group(writer: &mut DownWriter, first: HostToBridge, commands: &mut CommandRx) -> u64 {
    let mut taken = 0;
    let mut next = Some(first);
    while let Some(cmd) = next {
        match writer.offer(&cmd) {
            Ok(true) => {}
            Ok(false) => {
                commands.hold(cmd);
                break;
            }
            // Only reachable if a command outgrew MAX_HOST_FRAME.
            Err(_) => tracing::error!("command did not fit in a frame; dropping it"),
        }
        taken += 1;
        next = commands.try_recv();
    }
    taken
}

/// Write one group to Down, a piece at a time, each within [`WRITE_WITHIN`].
async fn send(
    connection: &mut dyn Connection,
    writes: Vec<DownWrite>,
    label: &str,
) -> Result<(), Failure> {
    for write in writes {
        let written =
            tokio::time::timeout(WRITE_WITHIN, connection.write(&write.bytes, write.kind));
        match written.await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                // Only a request carries the C6's answer; a write without response fails locally.
                let refused =
                    write.kind == WriteKind::Request && e.kind == RadioErrorKind::NotBonded;
                return Err(if refused {
                    refusal(label, e.text)
                } else {
                    Failure::radio(BLUETOOTH_DROPPED, e)
                });
            }
            Err(_) => {
                let unanswered = format!("unanswered in {}s", WRITE_WITHIN.as_secs());
                return Err(Failure {
                    said: Some(unanswered),
                    ..Failure::other(reasons::STOPPED_ANSWERING)
                });
            }
        }
    }
    Ok(())
}

/// The C6's refusal of this host for want of a bond ([`RadioErrorKind::NotBonded`]), in the
/// stack's words `said`.
fn refusal(label: &str, said: String) -> Failure {
    Failure {
        reason: TransportError::NotBonded { bridge: label.to_owned() }.to_string(),
        cause: DisconnectCause::NotBonded,
        said: Some(said),
    }
}

/// A drop that may be the C6's refusal of this host for want of a bond: the drop's timing in
/// [`connect`], or the adapter's [`RadioErrorKind::PairingFailed`]. `said` is the stack's words
/// for the drop.
fn maybe_refusal(label: &str, said: Option<String>) -> Failure {
    Failure {
        reason: TransportError::MaybeNotBonded { bridge: label.to_owned() }.to_string(),
        cause: DisconnectCause::MaybeNotBonded,
        said,
    }
}

/// `end`, with [`maybe_refusal`]'s reason when its cause is [`DisconnectCause::MaybeNotBonded`],
/// whichever call it ended at. Its stack's words stay with it for the log.
fn reworded(end: End, label: &str) -> End {
    match end {
        End::Over { cause: DisconnectCause::MaybeNotBonded, announced, said, .. } => {
            maybe_refusal(label, said).end(announced)
        }
        end => end,
    }
}

#[cfg(test)]
mod fake;
#[cfg(test)]
mod link_tests;

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::sync::mpsc;
    use tokio::time::Instant;

    use super::{
        BridgeSpec, CONNECT_WITHIN, End, Hearing, IDENTIFY_EVERY, PAIR_WITHIN,
        PAIRING_NOTICE_AFTER, asker, awaits_pairing, choose, connect_timeout_text, may_pair,
        notice_allowance, subscribe, subscribe_within, unless_closed,
    };
    use crate::pipe::{RadioError, Sighting};
    use crate::reasons::{pairing_notice, ready_notice};
    use crate::{DisconnectCause, LinkEvent, link_pair};

    fn spec(text: &str) -> BridgeSpec {
        text.parse().unwrap_or_else(|never| match never {})
    }

    const BRIDGE: [u8; 6] = [0x02, 0x00, 0x5E, 0x10, 0x44, 0xC0];

    /// A sighting of the bridge `octets` as `peer`, advertising now or not.
    fn sighting(peer: &str, octets: [u8; 2], live: bool) -> Sighting {
        Sighting { peer: peer.to_owned(), octets, name: None, live }
    }

    /// A subscription the bridge never answers.
    fn unanswered() -> std::future::Pending<Result<(), RadioError>> {
        std::future::pending()
    }

    #[test]
    fn ble_hearing_marks_bridge_live_when_heard_again_after_a_listed_sighting() {
        // BlueZ replays a bonded bridge as discovered before the scan has heard it.
        let mut hearing = Hearing::new(None);
        hearing.note(sighting("remembered", [0x44, 0xC0], false));
        hearing.note(sighting("other", [0xA1, 0xB0], true));
        hearing.note(sighting("remembered", [0x44, 0xC0], true));
        let chosen = choose(hearing.into_bridges(), Some(&BridgeSpec::Mac(BRIDGE)));
        let chosen = chosen.expect("one device");
        assert_eq!((chosen.peer.as_str(), chosen.live), ("remembered", true));
    }

    #[test]
    fn ble_hearing_drops_bridge_when_spec_names_another_bridges_octets() {
        let named = spec("44:C0");
        let mut hearing = Hearing::new(Some(&named));
        hearing.note(sighting("other", [0xA1, 0xB0], true));
        assert!(hearing.into_bridges().is_empty());
    }

    #[test]
    fn ble_hearing_keeps_name_when_a_later_sighting_gives_one() {
        let mut hearing = Hearing::new(None);
        hearing.note(sighting("peer", [0x44, 0xC0], false));
        let named = Sighting {
            name: Some("wartui 44:C0".to_owned()),
            ..sighting("peer", [0x44, 0xC0], true)
        };
        hearing.note(named.clone());
        hearing.note(Sighting { name: Some("renamed".to_owned()), ..named.clone() });
        assert_eq!(hearing.into_bridges(), [([0x44, 0xC0], true, named)]);
    }

    #[test]
    fn ble_hearing_settles_when_bridge_named_in_full_is_heard_advertising() {
        let named = spec("44:C0");
        let mut hearing = Hearing::new(Some(&named));
        hearing.note(sighting("peer", [0x44, 0xC0], true));
        assert!(hearing.settled());
    }

    #[test]
    fn ble_hearing_waits_for_listing_when_bridge_named_in_full_is_only_listed() {
        // BlueZ replays a bonded bridge that is off as discovered, with no RSSI.
        let named = spec("02:00:5E:10:44:C0");
        let mut hearing = Hearing::new(Some(&named));
        hearing.note(sighting("peer", [0x44, 0xC0], false));
        assert!(!hearing.settled());
    }

    #[test]
    fn ble_hearing_waits_for_listing_when_one_octet_matches_one_live_bridge() {
        // `C0` names every bridge ending in it, so `choose` has to see them all.
        let named = spec("C0");
        let mut hearing = Hearing::new(Some(&named));
        hearing.note(sighting("peer", [0x44, 0xC0], true));
        assert!(!hearing.settled());
    }

    #[tokio::test(start_paused = true)]
    async fn ble_subscribe_fails_when_bridge_does_not_answer_in_time() {
        let (events, mut heard) = mpsc::channel(4);
        let start = Instant::now();
        let failed = subscribe(unanswered(), ("44:C0", true), false, false, &events).await.err();
        let failure = failed.expect("an unanswered subscription fails");
        assert_eq!(failure.reason, "44:C0 connected over Bluetooth but did not answer");
        assert_eq!(start.elapsed(), CONNECT_WITHIN);
        assert!(heard.try_recv().is_err(), "no notice where the OS pairs beforehand");
    }

    #[tokio::test(start_paused = true)]
    async fn ble_subscribe_waits_the_pairing_window_when_os_pairs_on_connection() {
        let (events, mut heard) = mpsc::channel(4);
        let start = Instant::now();
        let subscribing = subscribe(unanswered(), ("44:C0", true), true, false, &events);
        tokio::pin!(subscribing);
        let notice = tokio::select! {
            notice = heard.recv() => notice,
            _ = &mut subscribing => panic!("the subscription ended before its notice"),
        };
        assert_eq!(start.elapsed(), PAIRING_NOTICE_AFTER);
        let Some(LinkEvent::Disconnected { cause, .. }) = notice else {
            panic!("not a link event: {notice:?}");
        };
        assert_eq!(cause, DisconnectCause::AwaitingPairing);
        let failed = subscribing.await.err();
        let failure = failed.expect("an unanswered subscription fails");
        assert_eq!(failure.reason, "44:C0 connected over Bluetooth but did not answer");
        assert_eq!(start.elapsed(), PAIR_WITHIN);
        assert!(heard.try_recv().is_err(), "the notice is sent once");
    }

    #[tokio::test(start_paused = true)]
    async fn ble_subscribe_sends_no_notice_when_bond_resumes_before_it_is_due() {
        // A bonded Mac subscribes about a second after connecting.
        let (events, mut heard) = mpsc::channel(4);
        let resumed = async {
            tokio::time::sleep(Duration::from_secs(1)).await;
            Ok(())
        };
        assert!(subscribe(resumed, ("44:C0", true), true, false, &events).await.is_ok());
        assert!(heard.try_recv().is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn ble_subscribe_sends_no_notice_when_answer_comes_as_notice_falls_due() {
        let (events, mut heard) = mpsc::channel(4);
        let answered = async {
            tokio::time::sleep(PAIRING_NOTICE_AFTER).await;
            Ok(())
        };
        assert!(subscribe(answered, ("44:C0", true), true, false, &events).await.is_ok());
        assert!(heard.try_recv().is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn ble_subscribe_reports_awaiting_ready_when_answer_comes_after_notice() {
        // The operator clicked Connect; the bridge's `Ready` is still to come.
        let (events, mut heard) = mpsc::channel(4);
        let answered = async {
            tokio::time::sleep(Duration::from_secs(10)).await;
            Ok(())
        };
        assert!(subscribe(answered, ("44:C0", true), true, false, &events).await.is_ok());
        let Ok(LinkEvent::Disconnected { cause, .. }) = heard.try_recv() else {
            panic!("no pairing notice");
        };
        assert_eq!(cause, DisconnectCause::AwaitingPairing);
        let Ok(LinkEvent::Disconnected { reason, cause }) = heard.try_recv() else {
            panic!("no ready notice");
        };
        assert_eq!(reason, ready_notice("44:C0"));
        assert_eq!(cause, DisconnectCause::AwaitingReady);
        assert!(heard.try_recv().is_err());
    }

    #[test]
    fn ble_ready_notice_names_bridge_when_subscription_is_through() {
        assert_eq!(ready_notice("44:C0"), "waiting for 44:C0 to answer");
    }

    #[test]
    fn ble_awaits_pairing_when_os_pairs_on_connection_and_try_may_pair() {
        assert!(awaits_pairing(true, true));
    }

    #[test]
    fn ble_awaits_no_pairing_when_try_may_not_pair() {
        // A settled reconnect, or a run the library started by itself.
        assert!(!awaits_pairing(true, false));
    }

    #[test]
    fn ble_awaits_no_pairing_when_os_pairs_beforehand() {
        assert!(!awaits_pairing(false, true));
    }

    #[test]
    fn ble_may_pair_only_when_operator_asked_and_run_has_not_settled() {
        // (asked, bonded) → may pair. A bridge that answered a `Ready` holds this host's bond.
        let table = [
            ((true, false), true),
            ((true, true), false),
            ((false, false), false),
            ((false, true), false),
        ];
        for ((asked, bonded), want) in table {
            assert_eq!(may_pair(asked, bonded), want, "asked {asked}, bonded {bonded}");
        }
    }

    #[test]
    fn ble_notice_allowance_gives_notice_delay_when_os_pairs_on_connection() {
        assert_eq!(notice_allowance(true), PAIRING_NOTICE_AFTER);
    }

    #[test]
    fn ble_notice_allowance_gives_nothing_when_os_pairs_beforehand() {
        assert_eq!(notice_allowance(false), Duration::ZERO);
    }

    #[test]
    fn ble_subscribe_within_gives_pairing_window_when_os_pairs_on_connection() {
        assert_eq!(subscribe_within(true), PAIR_WITHIN);
    }

    #[test]
    fn ble_subscribe_within_gives_connect_deadline_when_os_pairs_beforehand() {
        assert_eq!(subscribe_within(false), CONNECT_WITHIN);
    }

    #[test]
    fn ble_connect_timeout_names_stale_bond_when_bridge_was_heard_on_macos() {
        assert_eq!(
            connect_timeout_text("44:C0", true, true),
            "could not connect to 44:C0 in 10s, though it advertises. Come closer, or forget it \
             in System Settings → Bluetooth if the device dropped this Mac's bond, then pair \
             again."
        );
    }

    #[test]
    fn ble_connect_timeout_fits_fault_box_when_terminal_is_80_columns() {
        // At 80 columns the view's fault box takes 3 lines of the width less 2, wrapped on words
        // (`footer::fault_lines` in `wartui`). A greedy wrap wastes at most the longest word less
        // one character at each line end but the last, so this bound proves the fit.
        let line = format!("link down: {}", connect_timeout_text("44:C0", true, true));
        let longest_word =
            line.split_whitespace().map(|word| word.chars().count()).max().unwrap_or(0);
        let chars = line.chars().count();
        assert!(chars + 2 * longest_word.saturating_sub(1) <= 3 * 78, "{line}");
    }

    #[test]
    fn ble_connect_timeout_says_power_and_range_when_bridge_was_not_heard() {
        assert_eq!(
            connect_timeout_text("44:C0", false, true),
            "could not connect to 44:C0 in 10s; check the device is powered and in range"
        );
    }

    #[test]
    fn ble_connect_timeout_says_power_and_range_when_not_on_macos() {
        for heard in [true, false] {
            assert_eq!(
                connect_timeout_text("44:C0", heard, false),
                "could not connect to 44:C0 in 10s; check the device is powered and in range"
            );
        }
    }

    #[test]
    fn ble_pairing_notice_names_connect_when_on_macos() {
        assert_eq!(
            pairing_notice("44:C0", true),
            "pairing: click Connect if macOS shows a dialog for 44:C0"
        );
    }

    #[test]
    fn ble_pairing_notice_names_the_os_when_not_on_macos() {
        assert_eq!(
            pairing_notice("44:C0", false),
            "pairing: accept the dialog if the OS shows one for 44:C0"
        );
    }

    #[test]
    fn ble_pairing_notice_fits_footer_line_when_terminal_is_80_columns() {
        // The view draws it as a line of its own, unwrapped.
        for macos in [true, false] {
            let line = format!("  {}", pairing_notice("44:C0", macos));
            assert!(line.chars().count() <= 80, "{line}");
        }
    }

    #[test]
    fn ble_pairing_notice_keeps_instruction_when_terminal_is_58_columns() {
        // A cut at the edge of a small screen costs the label, never what to do.
        for (macos, instruction) in [(true, "click Connect"), (false, "accept the dialog")] {
            let line = format!("  {}", pairing_notice("44:C0", macos));
            let shown: String = line.chars().take(58).collect();
            assert!(shown.contains(instruction), "{shown}");
        }
    }

    #[test]
    fn ble_ready_notice_fits_footer_line_when_terminal_is_58_columns() {
        // The view draws it unwrapped, so the whole line fits the smallest screen.
        let line = format!("  {}", ready_notice("44:C0"));
        assert!(line.chars().count() <= 58, "{line}");
    }

    #[tokio::test(start_paused = true)]
    async fn ble_unless_closed_ends_connection_when_handle_goes_during_subscription() {
        // A quit while the C6 has yet to answer: the connection lets the bridge go at once.
        let (handle, plumbing) = link_pair();
        let start = Instant::now();
        let subscribing = subscribe(unanswered(), ("44:C0", true), true, false, &plumbing.events);
        drop(handle);
        let end = unless_closed(subscribing, &plumbing, false).await;
        assert!(matches!(end, Some(End::HandleDropped)));
        assert_eq!(start.elapsed(), std::time::Duration::ZERO);
    }

    /// An hour with the arm off, as a stream announced that long leaves it.
    const ANNOUNCED_FOR: std::time::Duration = std::time::Duration::from_secs(3600);

    #[tokio::test(start_paused = true)]
    async fn ble_asker_fires_once_then_a_period_later_when_ticks_were_missed() {
        let mut ask = asker();
        ask.tick().await;
        tokio::time::advance(ANNOUNCED_FOR).await;
        let start = Instant::now();
        ask.tick().await;
        assert_eq!(start.elapsed(), std::time::Duration::ZERO, "the one late tick");
        ask.tick().await;
        assert_eq!(start.elapsed(), IDENTIFY_EVERY, "not a burst of the missed ones");
    }

    #[tokio::test(start_paused = true)]
    async fn ble_asker_waits_a_period_when_reset_after_ticks_were_missed() {
        // What `pump` does when a takeover restarts the gate.
        let mut ask = asker();
        ask.tick().await;
        tokio::time::advance(ANNOUNCED_FOR).await;
        ask.reset();
        let start = Instant::now();
        ask.tick().await;
        assert_eq!(start.elapsed(), IDENTIFY_EVERY);
    }
}
