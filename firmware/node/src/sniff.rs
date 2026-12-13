//! The promiscuous receive path.
//!
//! Everything here runs in the Wi-Fi driver's own task, on a buffer that dies when
//! the callback returns, with no way to pass state in — `set_receive_cb` takes a bare
//! `fn` pointer. So the callback parses into a fixed-size [`Sighting`] and leaves it
//! in a `static` buffer for the main loop.
//!
//! The callback's `data` is the frame without its frame check sequence, so its last
//! information element ends where the slice does, and nothing here strips the FCS again. A
//! reception that failed, or a miscellaneous packet, arrives with `data` empty. It is no frame,
//! and its RSSI and noise floor are no frame's, so it is counted in [`EMPTY`] alone, for the
//! console, and never in the dwell's tally.
//!
//! It also deduplicates against what is already pending: an access point beacons about
//! ten times in a 125 ms dwell, so without that the buffer fills with copies of the
//! loudest network and drops the ones not yet seen. That lookup runs once per beacon
//! with interrupts held off, so [`WifiPending`] finds a BSSID by hash rather than by
//! scanning; the `wartui_proto::pending` docs' "Why the lookup is hashed" has the timings.
//!
//! And it deduplicates against [`SEEN`], the dedup ring itself: an access point already
//! reported and not yet due to be reported again is worth nothing, but without this
//! check it takes a [`PENDING`] slot, and a dense channel fills that buffer with
//! addresses `report` would go on to discard anyway — starving the access points not
//! yet seen this dwell. `SEEN` is asked only for a BSSID not already pending, which
//! spares the lookup on every repeat beacon and changes nothing: a repeat only raises the
//! pending sighting's RSSI, so a BSSID due when it was taken stays due. It is asked from
//! inside [`DWELL`]'s lock,
//! which is the one place the two nest, and `ble::Scanner::sweep` nests it the same way
//! inside `ble::PENDING`; every other caller takes `SEEN` on its own, per sighting, and
//! never across a delivery.
//!
//! An access point that finds the buffer full is counted in
//! [`Refused`](wartui_proto::pending::Refused), once per dwell however often it beacons,
//! so [`refused`] counts addresses rather than packets. It is not in [`SEEN`], so the
//! next dwell reports it: a refusal is mostly delay.
//!
//! Capture is opened and closed around the dwell rather than left running, because
//! promiscuous mode is on across every channel change (`radio::park`). A frame
//! arriving inside one of those toggles was heard on a channel the buffer is not stamped
//! for — the last channel's stragglers filed under the next — so an access point would
//! end up named against a frequency it was never on, which is the one thing a fleet's
//! channel assignments are checked by. Frames in those windows are dropped.
//!
//! Each dwell also counts every frame it receives, whatever its type, with the weakest RSSI and
//! the noise floor the radio reported, for the host's per-channel receive floor
//! (`wartui_proto::bus::ListenMsg`). That count comes before [`is_report`], since data frames are
//! most of what the radio hears and a deaf channel is told apart from a quiet one by them. So it
//! takes no lock: relaxed atomics, one add and three compares a frame, where a critical section
//! per frame would cost what the filter ahead of [`DWELL`] is there to save. [`LISTENING`] gates
//! it as `armed` gates the sightings, and [`arm`] zeroes the counts before it sets the flag. A
//! callback already past the flag when [`disarm`] clears it can still add its frame, which costs
//! a count of one.

use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};

use esp_hal::time::Instant;
use esp_radio::wifi::sniffer::PromiscuousPkt;
use esp_sync::NonReentrantMutex;
use wartui_proto::beacon::{Sighting, is_report, parse_mgmt};
use wartui_proto::dedup::{DEDUP_RSSI_GAIN_WIFI_DB, DedupRing};
use wartui_proto::node::DwellTally;
use wartui_proto::pending::WifiPending;

/// The dedup ring: addresses already reported and not yet due again.
///
/// 512 addresses (`wartui_proto::dedup`, "Why the ring is hashed").
///
/// A `static` rather than a field of `Node`, because the receive callback needs to
/// reach it and cannot borrow anything (see the module doc). Nests inside
/// [`DWELL`]'s lock in [`on_frame`] and inside `ble::PENDING`'s in
/// `ble::Scanner::sweep`; every other caller in `main.rs` takes it on its own, per
/// sighting, and that lock order must hold everywhere `SEEN` is used.
pub static SEEN: NonReentrantMutex<DedupRing> = NonReentrantMutex::new(DedupRing::new());

/// Milliseconds since boot, as [`SEEN`] counts them. Truncation is the ring's own wrap.
#[allow(clippy::cast_possible_truncation)]
pub fn now_ms() -> u32 {
    Instant::now().duration_since_epoch().as_millis() as u32
}

/// How many distinct access points one dwell can hold.
///
/// Sized for a dense channel rather than a quiet one: overflow turns the newest access
/// point away until a later dwell, and the hashed lookup costs the same at any size, so
/// the price of headroom is 61 bytes of static RAM a slot. At 64 the index is still 128
/// slots.
const PENDING: usize = 64;

/// Hash slots behind [`PENDING`]: the smallest power of two at least twice it, as
/// [`WifiPending`] requires.
const PENDING_INDEX: usize = (2 * PENDING).next_power_of_two();

/// What the dwell in progress has heard, and where it is listening.
struct Dwell {
    /// This dwell's sightings, one per BSSID.
    sightings: WifiPending<PENDING, PENDING_INDEX>,
    /// Whether the radio is settled on [`Dwell::channel`]. False through
    /// every channel change, and false from boot until the first dwell.
    armed: bool,
    /// The channel the radio is parked on, for frames that name none or name one
    /// `parse_mgmt` judges implausible.
    channel: u8,
}

static DWELL: NonReentrantMutex<Dwell> =
    NonReentrantMutex::new(Dwell { sightings: WifiPending::new(), armed: false, channel: 0 });

/// Whether the dwell in progress counts frames. Set by [`arm`], cleared by [`disarm`].
static LISTENING: AtomicBool = AtomicBool::new(false);

/// Frames of any type the dwell in progress received.
static FRAMES: AtomicU32 = AtomicU32::new(0);

/// Callbacks that carried no frame, since boot: failed receptions and miscellaneous packets.
/// Wraps.
static EMPTY: AtomicU32 = AtomicU32::new(0);

/// Beacons and probe responses among them, counted inside [`DWELL`]'s lock.
static BEACONS: AtomicU32 = AtomicU32::new(0);

/// The weakest frame's RSSI, in dBm, or `i32::MAX` before the first frame.
static WEAKEST: AtomicI32 = AtomicI32::new(i32::MAX);

/// The lowest noise floor reported, in dBm, or `i32::MAX` before the first frame.
static NF_MIN: AtomicI32 = AtomicI32::new(i32::MAX);

/// The highest noise floor reported, in dBm, or `i32::MIN` before the first frame.
static NF_MAX: AtomicI32 = AtomicI32::new(i32::MIN);

/// The counts so far, starting them afresh with every reading at its sentinel.
fn reset_counts() -> DwellTally {
    let frames = FRAMES.swap(0, Ordering::Relaxed);
    let beacons = BEACONS.swap(0, Ordering::Relaxed);
    let weakest = WEAKEST.swap(i32::MAX, Ordering::Relaxed);
    let nf_min = NF_MIN.swap(i32::MAX, Ordering::Relaxed);
    let nf_max = NF_MAX.swap(i32::MIN, Ordering::Relaxed);
    // A sentinel is no reading. [`on_frame`] clamps every other value into `i8`.
    let reading = |value: i32, sentinel: i32| {
        if value == sentinel { None } else { i8::try_from(value).ok() }
    };
    DwellTally {
        frames,
        beacons,
        weakest: reading(weakest, i32::MAX),
        nf_min: reading(nf_min, i32::MAX),
        nf_max: reading(nf_max, i32::MIN),
    }
}

/// Start collecting on `channel`, discarding anything left from the last one.
///
/// Call this once the radio is settled, not before the hop: a sighting the main loop
/// did not get to belongs to a channel already left, and one arriving mid-hop to
/// neither.
pub fn arm(channel: u8) {
    reset_counts();
    LISTENING.store(true, Ordering::Relaxed);
    DWELL.with(|dwell| {
        dwell.sightings.clear();
        dwell.channel = channel;
        dwell.armed = true;
    });
}

/// Stop collecting, keeping what the dwell found.
///
/// The counterpart to [`arm`], called before leaving the channel. It does not clear:
/// everything pending was heard while the radio was genuinely parked.
pub fn disarm() {
    LISTENING.store(false, Ordering::Relaxed);
    DWELL.with(|dwell| dwell.armed = false);
}

/// What the dwell just ended received, leaving the counts at zero. Call it after [`disarm`].
pub fn take_dwell() -> DwellTally {
    reset_counts()
}

/// The callback itself. Registered once, at boot.
pub fn on_frame(pkt: PromiscuousPkt<'_>) {
    let frame = pkt.data;
    // Before the tally: the module doc has why an empty one is no frame.
    if frame.is_empty() {
        EMPTY.fetch_add(1, Ordering::Relaxed);
        return;
    }

    // Every frame, before the filter below: the module doc has why it takes no lock.
    if LISTENING.load(Ordering::Relaxed) {
        // Clamped rather than reinterpreted: esp-radio sign-extends both fields to dBm, so the
        // clamp only keeps a value the tally's `i8` cannot hold at its edge.
        let clamp = |value: i32| value.clamp(i32::from(i8::MIN), i32::from(i8::MAX));
        FRAMES.fetch_add(1, Ordering::Relaxed);
        WEAKEST.fetch_min(clamp(pkt.rx_cntl.rssi), Ordering::Relaxed);
        NF_MIN.fetch_min(clamp(pkt.rx_cntl.noise_floor), Ordering::Relaxed);
        NF_MAX.fetch_max(clamp(pkt.rx_cntl.noise_floor), Ordering::Relaxed);
    }

    // Before the lock, not after: promiscuous mode delivers every frame on the
    // channel and almost all are data, so a critical section thousands of times a
    // second to decide that would be the most expensive thing here.
    if !is_report(frame) {
        return;
    }

    DWELL.with(|dwell| {
        // Mid-hop, or before the first dwell. There is no channel to file this
        // under that would be true.
        if !dwell.armed {
            return;
        }
        // A frame `is_report` accepts: a beacon or a probe response.
        BEACONS.fetch_add(1, Ordering::Relaxed);

        // The signed-bitfield trap the bridge documents on its own receive path:
        // the accessor widens unsigned, so the low byte has to be reinterpreted.
        #[allow(clippy::cast_possible_truncation)]
        let rssi = (pkt.rx_cntl.rssi as u8) as i8;

        let Some(sighting) = parse_mgmt(frame, rssi, dwell.channel) else { return };

        // Already reported and not due again: a pending slot spent on it is one taken
        // from an access point not yet seen this dwell. Asked only for a BSSID not
        // already pending; see the module doc for why that order is safe.
        dwell.sightings.record(sighting, |s| {
            let now = now_ms();
            SEEN.with(|seen| seen.is_due(&s.bssid, Some(rssi), DEDUP_RSSI_GAIN_WIFI_DB, now))
        });
    });
}

/// Take the oldest sighting not yet reported, if there is one.
///
/// One at a time rather than a bulk drain, so nothing holds a several-kilobyte buffer
/// on the stack and the lock is never held across a delivery.
pub fn take() -> Option<Sighting> {
    DWELL.with(|dwell| dwell.sightings.take())
}

/// Callbacks that carried no frame since boot, for the console. Wraps.
pub fn empty() -> u32 {
    EMPTY.load(Ordering::Relaxed)
}

/// Access points turned away by a full buffer since boot, each counted once per dwell.
/// Wraps. The heartbeat carries it to the host. A number that climbs means [`PENDING`]
/// is too small for the neighborhood, not that the dwell is wrong.
pub fn refused() -> u16 {
    DWELL.with(|dwell| dwell.sightings.refused())
}
