//! The lines the transports give the operator when a link fails or waits, in one place.
//!
//! **A transport's reason is the operator's text. A stack's own words go to the log, never into a
//! line a screen shows.** Every front end shows a [`LinkEvent::Disconnected`]'s `reason` and a
//! [`TransportError`]'s `Display` as they are, for a cause it does not word itself. A stack's own
//! words are an Android GATT status, btleplug's, BlueZ's or TrouBLE's text ([`RadioError::text`]),
//! an [`std::io::Error`]'s, nusb's, or anything else wartui did not write. They name no remedy,
//! they carry the stack's terms, and on a phone some give a device's full address. So each
//! transport words a failure by where it happened, here, and logs the stack's words beside that
//! line ([`TransportError::said`]; `ble.rs` and `serial.rs` carry them to the log apart from the
//! reason, and name the cause there too, for a front end whose remedy is not the reason's).
//! [`stack_words_in`] is what the rule refuses, for every crate's wording tests.
//! [`desktop_words_in`] finds a remedy only a desktop has, for a front end that has none.
//!
//! [`samples`] gives one instance of every line, the [`TransportError`]s' included, so a front
//! end's tests can be fed each one. Its test fails on a public line it leaves out.
//!
//! [`LinkEvent::Disconnected`]: crate::LinkEvent::Disconnected
//! [`RadioError::text`]: crate::pipe::RadioError::text

use crate::TransportError;
use crate::pipe::RadioErrorKind;

/// A Bluetooth link that was up and went down, however the stack said so.
pub const BLUETOOTH_DROPPED: &str = "the Bluetooth connection dropped";

/// A write the device did not answer within the transport's limit.
pub const STOPPED_ANSWERING: &str = "the device stopped answering over Bluetooth";

/// This host's Bluetooth failed a call of the search, or did not answer one in time.
pub const RADIO_NOT_RESPONDING: &str =
    "Bluetooth on this PC is not responding; check its Bluetooth service is running";

/// The OS has no Bluetooth adapter to use.
pub const NO_ADAPTER: &str = "no Bluetooth adapter is available: check this PC has one, that it \
                              is on, and that its Bluetooth service is running";

/// The OS's Bluetooth is turned off.
pub const RADIO_OFF: &str = "Bluetooth is off; turn it on";

/// The OS does not let this app use Bluetooth.
pub const NOT_ALLOWED: &str =
    "this app is not allowed to use Bluetooth; allow it in the system's settings";

/// The OS does not let this app have the precise location its Bluetooth search needs.
pub const LOCATION_REFUSED: &str =
    "the Bluetooth search needs precise location; allow it in the system's settings";

/// The location services the Bluetooth search needs are off.
pub const LOCATION_OFF: &str = "the Bluetooth search needs location, which is off; turn it on";

/// The device answered that it holds no bond for this host, which holds one for it.
pub const DEVICE_FORGOT: &str = "the device has no pairing with this PC; remove the device \
                                 in the system's Bluetooth settings, then pair again";

/// This host holds no bond for the device, and the try was not allowed to pair.
pub const HOST_FORGOT: &str = "this PC has no pairing with the device; connect again to pair";

/// The operator declined the OS's pairing request, or left it unanswered.
pub const PAIRING_NOT_ACCEPTED: &str =
    "the pairing request was not accepted; connect again to pair";

/// A Bluetooth link the adapter ended because the host fell behind its notifications. Its
/// [`Inbox`](crate::pipe::Inbox) gives it as the drop's text, and the transport passes this line,
/// and only this one, through.
pub const FELL_BEHIND: &str = "wartui fell too far behind the device over Bluetooth";

/// A USB link that was open and failed a read or a write, or whose threads stopped: what a pulled
/// cable gives.
pub const USB_DROPPED: &str = "the USB connection dropped; check the cable";

/// What every reason for a silent serial port says, so a front end with words of its own for a
/// silent device finds it in the reason ([`silent`], [`silent_briefly`], [`swept`]).
pub const ANSWERED: &str = "answered as a wartui device";

/// How the reason for a device off the port list ends ([`unattached`]).
pub const NOT_ATTACHED: &str = "is no longer attached";

/// How [`TransportError::Forbidden`] and [`TransportError::Open`] start, the port after it, so a
/// front end that words a port that did not open finds it.
pub const NOT_OPENED: &str = "could not open";

/// How the reason for a port that opened and could not be used starts, the port after it
/// ([`unusable`]), so a front end that does not show a port's name finds it.
pub const NOT_USED: &str = "could not use";

/// How the reason for a port that sends no frame that decodes ends, after the port ([`talking`]),
/// so a front end that does not show a port's name finds it.
pub const TALKING: &str = "is talking, but not as a wartui device";

/// How [`TransportError::Forbidden`] ends, after the port: the fix, so it is kept whole.
pub const PORT_FORBIDDEN: &str = "permission denied. A serial port belongs to the `dialout` \
                                  group: `sudo usermod -aG dialout $USER`, then log in again";

/// How the reason for a connect that did not reach the device ends, after the device
/// ([`connect_failed`], [`connect_timed_out`] but for its macOS form), so a front end with words of
/// its own for it finds it. [`TransportError::NotFound`] ends alike, and its cause names it.
pub const CHECK_IN_REACH: &str = "; check the device is powered and in range";

/// The OS could not list its serial ports.
pub const LIST_FAILED: &str = "could not list this PC's serial ports";

/// The OS failed the connect to `label`.
#[must_use]
pub fn connect_failed(label: &str) -> String {
    format!("could not connect to {label} over Bluetooth{CHECK_IN_REACH}")
}

/// A connect to `label` that did not complete in `secs`. A connect that never completes is how
/// macOS meets a bond only this host holds, and a scan that `heard` the bridge advertising has
/// shown it powered and near, so on `macos` that pair gives range first and then the stale bond's
/// fix, briefly enough for the view's fault box (`ble.rs` § "A bond only this host holds is a
/// timeout on macOS").
#[must_use]
pub fn connect_timed_out(label: &str, secs: u64, heard: bool, macos: bool) -> String {
    if heard && macos {
        format!(
            "could not connect to {label} in {secs}s, though it advertises. Come closer, or \
             forget it in System Settings → Bluetooth if the device dropped this Mac's bond, then \
             pair again."
        )
    } else {
        format!("could not connect to {label} in {secs}s{CHECK_IN_REACH}")
    }
}

/// The link to `label` ended, or a call on it failed, before the device answered: its service
/// discovery or the subscription.
#[must_use]
pub fn dropped_before_answer(label: &str) -> String {
    format!("the Bluetooth connection to {label} dropped before the device answered")
}

/// `label` connected, and its service discovery or the subscription was not answered in time.
#[must_use]
pub fn did_not_answer(label: &str) -> String {
    format!("{label} connected over Bluetooth but did not answer")
}

/// `label` offers no wartui link service.
#[must_use]
pub fn not_a_device(label: &str) -> String {
    format!("{label} did not answer as a wartui device over Bluetooth")
}

/// A device that advertises the `octets` named, the last two of its address, answered with an
/// address other than the one named. Its last two octets are the named device's, so they alone
/// would read as the same device, and the rest of an address is no screen's.
#[must_use]
pub fn wrong_device(octets: &str) -> String {
    format!("another device ending in {octets} answered, not the one named")
}

/// The subscription waits on the OS's pairing dialog for `label`, worded for macOS when `macos`.
#[must_use]
pub fn pairing_notice(label: &str, macos: bool) -> String {
    if macos {
        format!("pairing: click Connect if macOS shows a dialog for {label}")
    } else {
        format!("pairing: accept the dialog if the OS shows one for {label}")
    }
}

/// The subscription that waited on the OS's pairing for `label` is through, and the bridge's
/// `Ready` has not come.
#[must_use]
pub fn ready_notice(label: &str) -> String {
    format!("waiting for {label} to answer")
}

/// This host's Bluetooth failed a call of the search, as `kind`. A kind the OS names gets its
/// remedy, and any other is [`RADIO_NOT_RESPONDING`].
#[must_use]
pub const fn radio_failed(kind: RadioErrorKind) -> &'static str {
    match kind {
        RadioErrorKind::NoAdapter => NO_ADAPTER,
        RadioErrorKind::PoweredOff => RADIO_OFF,
        RadioErrorKind::Unauthorized => NOT_ALLOWED,
        RadioErrorKind::LocationRefused => LOCATION_REFUSED,
        RadioErrorKind::LocationOff => LOCATION_OFF,
        RadioErrorKind::PeerForgotBond => DEVICE_FORGOT,
        RadioErrorKind::NoBond => HOST_FORGOT,
        RadioErrorKind::PairingNotAccepted => PAIRING_NOT_ACCEPTED,
        RadioErrorKind::NotBonded
        | RadioErrorKind::Disconnected
        | RadioErrorKind::NoService
        | RadioErrorKind::PairingFailed
        | RadioErrorKind::Other => RADIO_NOT_RESPONDING,
    }
}

/// The OS would not open `port`, `busy` when it said another holds it.
#[must_use]
pub fn open_failed(port: &str, busy: bool) -> String {
    if busy {
        format!("{NOT_OPENED} {port}; another program may hold it")
    } else {
        format!("{NOT_OPENED} {port}; unplug the device and plug it back in")
    }
}

/// `port` opened, and the OS would not give the transport its handles or threads.
#[must_use]
pub fn unusable(port: &str) -> String {
    format!("{NOT_USED} {port}; unplug the device and plug it back in")
}

/// `port` sends a stream in which no frame decodes.
#[must_use]
pub fn talking(port: &str) -> String {
    format!("{port} {TALKING}")
}

/// Nothing on `port`, a board named or remembered, answered in `secs`. It says what was observed,
/// and stops short of "it is not a device", which may be false: a device that has stopped
/// answering may still read every frame, which is why the remedy is a command.
#[must_use]
pub fn silent(port: &str, secs: u128) -> String {
    format!(
        "nothing on {port} {ANSWERED} in {secs}s; if it is the device, `wartui reset` reboots \
         one that has stopped answering"
    )
}

/// Nothing on `port`, a board passed over in a sweep, answered in `millis`. It names no remedy:
/// the board may be another fleet's bridge, and a reset would reboot the wrong board.
#[must_use]
pub fn silent_briefly(port: &str, millis: u128) -> String {
    format!("nothing on {port} {ANSWERED} in {millis}ms")
}

/// A sweep tried `ports` USB serial ports and none answered.
#[must_use]
pub fn swept(ports: usize) -> String {
    format!("tried {ports} USB serial ports and none {ANSWERED}")
}

/// The device this run settled on, `short` its last two octets, is off the port list.
#[must_use]
pub fn unattached(short: &str) -> String {
    format!("the device {short} {NOT_ATTACHED}")
}

/// One instance of every line this module gives, and of every [`TransportError`]'s, built with
/// sample values: the device `96:C4`, the port `/dev/ttyACM0`.
#[must_use]
pub fn samples() -> Vec<String> {
    let label = "96:C4";
    let port = "/dev/ttyACM0";
    let mut lines: Vec<String> = [
        BLUETOOTH_DROPPED,
        FELL_BEHIND,
        STOPPED_ANSWERING,
        RADIO_NOT_RESPONDING,
        NO_ADAPTER,
        RADIO_OFF,
        NOT_ALLOWED,
        LOCATION_REFUSED,
        LOCATION_OFF,
        DEVICE_FORGOT,
        HOST_FORGOT,
        PAIRING_NOT_ACCEPTED,
        USB_DROPPED,
        LIST_FAILED,
        crate::USB_TOOK_DEVICE,
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    lines.extend([
        connect_failed(label),
        connect_timed_out(label, 10, true, true),
        connect_timed_out(label, 10, false, false),
        dropped_before_answer(label),
        did_not_answer(label),
        not_a_device(label),
        wrong_device(label),
        pairing_notice(label, true),
        pairing_notice(label, false),
        ready_notice(label),
        open_failed(port, true),
        open_failed(port, false),
        unusable(port),
        talking(port),
        silent(port, 6),
        silent_briefly(port, 1500),
        swept(2),
        unattached(label),
    ]);
    lines.extend(radio_kinds().map(|kind| radio_failed(kind).to_owned()));
    // `ANSWERED`, `NOT_ATTACHED`, `NOT_OPENED`, `NOT_USED`, `TALKING`, `PORT_FORBIDDEN` and
    // `CHECK_IN_REACH` are parts of the lines above.
    lines.extend(transport_errors().iter().map(ToString::to_string));
    lines
}

/// Every [`RadioErrorKind`].
fn radio_kinds() -> impl Iterator<Item = RadioErrorKind> {
    [
        RadioErrorKind::NoAdapter,
        RadioErrorKind::NotBonded,
        RadioErrorKind::Disconnected,
        RadioErrorKind::NoService,
        RadioErrorKind::PoweredOff,
        RadioErrorKind::Unauthorized,
        RadioErrorKind::LocationRefused,
        RadioErrorKind::LocationOff,
        RadioErrorKind::PeerForgotBond,
        RadioErrorKind::NoBond,
        RadioErrorKind::PairingFailed,
        RadioErrorKind::PairingNotAccepted,
        RadioErrorKind::Other,
    ]
    .into_iter()
}

/// One of every [`TransportError`], each shape of each, with sample values. The stack's words they
/// carry are poison, which their text must not show.
fn transport_errors() -> Vec<TransportError> {
    let said = || "GATT status 257 CCCD D-Bus btleplug (os error 16)".to_owned();
    let mut errors = vec![
        TransportError::NoBridgeFound,
        TransportError::NoSuchBridge { spec: "96:C4".to_owned() },
        TransportError::AmbiguousBridge { boards: "/dev/ttyACM0, /dev/ttyACM1".to_owned() },
        TransportError::AmbiguousName {
            spec: "C4".to_owned(),
            boards: "02:00:5E:10:96:C4, 02:00:5E:10:44:C4".to_owned(),
        },
        TransportError::Forbidden { port: "/dev/ttyACM0".to_owned() },
        TransportError::Open { port: "/dev/ttyACM0".to_owned(), busy: true, said: said() },
        TransportError::Open { port: "/dev/ttyACM0".to_owned(), busy: false, said: said() },
        TransportError::Enumerate { said: said() },
        TransportError::NoAdapter,
        TransportError::NotFound { bridge: Some("96:C4".to_owned()), secs: 12 },
        TransportError::NotFound { bridge: None, secs: 12 },
        TransportError::SeveralAdvertising { bridges: "44:C0, 96:C4".to_owned() },
        TransportError::NotBonded { bridge: "96:C4".to_owned() },
        TransportError::MaybeNotBonded { bridge: "96:C4".to_owned() },
        TransportError::Bluetooth(
            "/dev/ttyACM0 is a USB port; over Bluetooth, name the device by its address: \
             --device XX:YY"
                .to_owned(),
        ),
    ];
    errors.extend(radio_kinds().map(|kind| TransportError::Radio { kind, said: said() }));
    errors
}

/// The first of the stack's words found in `text`: what the rule this module keeps refuses in a
/// line a screen shows (the `//!`). For every crate's wording tests.
///
/// The acronyms `GATT`, `ATT` and `CCCD` match case-sensitively, `ATT` as a whole word so that
/// `ATTACHED` passes. The rest match in any case: `subscri` (subscribe, subscription), `D-Bus`,
/// `BlueZ`, `btleplug`, `CDC-ACM`, `os error`, `link protocol`, and `status ` followed by a digit.
#[must_use]
pub fn stack_words_in(text: &str) -> Option<&'static str> {
    const ACRONYMS: [&str; 3] = ["GATT", "ATT", "CCCD"];
    const WORDS: [&str; 7] =
        ["subscri", "d-bus", "bluez", "btleplug", "cdc-acm", "os error", "link protocol"];
    for acronym in ACRONYMS {
        if acronym == "ATT" {
            if whole_word(text, acronym) {
                return Some(acronym);
            }
        } else if text.contains(acronym) {
            return Some(acronym);
        }
    }
    let lower = text.to_lowercase();
    if let Some(word) = WORDS.into_iter().find(|word| lower.contains(word)) {
        return Some(word);
    }
    let status = lower.match_indices("status ").any(|(at, found)| {
        lower[at + found.len()..].chars().next().is_some_and(|c| c.is_ascii_digit())
    });
    status.then_some("status ")
}

/// The first of a desktop's words found in `text`: `this PC`, a flag (`--device`), a command
/// (`` `wartui ``) or `sudo`. Several lines here and several [`TransportError`]s name a remedy only
/// a desktop has, so a front end without one finds them by this rather than by a copy of their
/// words.
#[must_use]
pub fn desktop_words_in(text: &str) -> Option<&'static str> {
    ["this PC", "--device", "`wartui", "sudo"].into_iter().find(|word| text.contains(word))
}

/// Whether `word` stands in `text` with no letter, digit or underscore either side.
fn whole_word(text: &str, word: &str) -> bool {
    let joined = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    text.match_indices(word).any(|(at, _)| {
        !joined(text[..at].chars().next_back()) && !joined(text[at + word.len()..].chars().next())
    })
}

/// A supervisor's last report of a link down, so a failure that repeats is logged once.
///
/// A repeat is the same line with the same stack's words: a try that fails anew in other words
/// (`GATT status 133` after `257`) is logged as a new failure, though the operator's line is the
/// same.
#[derive(Debug, Default)]
pub(crate) struct LastDown(Option<(String, Option<String>)>);

impl LastDown {
    /// Whether nothing has been reported since the link was last up.
    pub(crate) fn is_none(&self) -> bool {
        self.0.is_none()
    }

    /// Whether `reason` and `said` repeat the last report, which they then become.
    pub(crate) fn repeats(&mut self, reason: &str, said: Option<&str>) -> bool {
        let same = self
            .0
            .as_ref()
            .is_some_and(|(last, last_said)| last == reason && last_said.as_deref() == said);
        if !same {
            self.0 = Some((reason.to_owned(), said.map(str::to_owned)));
        }
        same
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BLUETOOTH_DROPPED, LastDown, desktop_words_in, samples, stack_words_in, transport_errors,
    };
    use crate::TransportError;

    #[test]
    fn reasons_samples_hold_no_stack_words_when_every_line_is_built() {
        // Several devices sharing the octets asked for are told apart only by their whole
        // addresses, so that line alone gives them: it is the fix.
        let ambiguous =
            TransportError::AmbiguousName { spec: String::new(), boards: String::new() };
        let ambiguous = ambiguous.to_string();
        let ambiguous = ambiguous.split(" ()").next().unwrap_or_default().to_owned();
        for line in samples() {
            assert_eq!(stack_words_in(&line), None, "{line}");
            assert!(!line.to_lowercase().contains("bridge"), "{line}");
            if line.starts_with(&ambiguous) {
                continue;
            }
            // A full address is six octets: five colons between hex pairs.
            let full =
                line.split(|c: char| c.is_whitespace() || c == ',' || c == '(').any(|word| {
                    word.split(':').filter(|pair| pair.len() == 2).count() >= 6
                        && word.chars().all(|c| c.is_ascii_hexdigit() || c == ':')
                });
            assert!(!full, "{line}");
            for poison in ["257", "os error 16"] {
                assert!(!line.contains(poison), "{line}");
            }
        }
    }

    #[test]
    fn reasons_samples_list_every_public_line_when_module_gains_one() {
        // A front end's tests are fed `samples`, so a line left out of it goes unchecked.
        let source = include_str!("reasons.rs");
        let body = source.split("pub fn samples()").nth(1).expect("samples is defined");
        let body = body.split("\n}\n").next().expect("samples ends");
        let names = source.lines().filter_map(|line| {
            let rest = line.strip_prefix("pub const ").or_else(|| line.strip_prefix("pub fn "))?;
            let rest = rest.strip_prefix("fn ").unwrap_or(rest);
            rest.split([':', '(', '<']).next()
        });
        let finders = ["samples", "stack_words_in", "desktop_words_in"];
        for name in names.filter(|name| !finders.contains(name)) {
            let parts = ["ANSWERED", "NOT_ATTACHED", "NOT_OPENED", "PORT_FORBIDDEN"];
            assert!(body.contains(name) || parts.contains(&name), "{name} is not in samples()");
        }
    }

    #[test]
    fn reasons_samples_hold_every_transport_error_when_enum_gains_a_variant() {
        // The match has no wildcard, so a new variant fails to compile here until it is counted.
        const fn index(error: &TransportError) -> usize {
            match error {
                TransportError::NoBridgeFound => 0,
                TransportError::NoSuchBridge { .. } => 1,
                TransportError::AmbiguousBridge { .. } => 2,
                TransportError::AmbiguousName { .. } => 3,
                TransportError::Forbidden { .. } => 4,
                TransportError::Open { .. } => 5,
                TransportError::Enumerate { .. } => 6,
                TransportError::NoAdapter => 7,
                TransportError::NotFound { .. } => 8,
                TransportError::SeveralAdvertising { .. } => 9,
                TransportError::NotBonded { .. } => 10,
                TransportError::MaybeNotBonded { .. } => 11,
                TransportError::Bluetooth(_) => 12,
                TransportError::Radio { .. } => 13,
            }
        }
        let mut seen: Vec<usize> = transport_errors().iter().map(index).collect();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen, (0..=13).collect::<Vec<_>>());
    }

    #[test]
    fn reasons_transport_errors_expose_no_source_when_they_carry_stack_words() {
        // `wartui`'s `main` prints each source as `Caused by:`.
        for error in transport_errors() {
            assert!(std::error::Error::source(&error).is_none(), "{error}");
        }
    }

    #[test]
    fn stack_words_in_finds_each_word_when_text_holds_it() {
        let found = [
            ("the link ended (GATT status 257)", "GATT"),
            ("ATT error 0x05", "ATT"),
            ("wrote the CCCD", "CCCD"),
            ("could not Subscribe", "subscri"),
            ("the subscription ended", "subscri"),
            ("no answer over D-Bus", "d-bus"),
            ("BlueZ refused it", "bluez"),
            ("btleplug: gone", "btleplug"),
            ("not a CDC-ACM device", "cdc-acm"),
            ("Device or resource busy (os error 16)", "os error"),
            ("none answered the link protocol", "link protocol"),
            ("scan failed, status 6", "status "),
        ];
        for (text, word) in found {
            assert_eq!(stack_words_in(text), Some(word), "{text}");
        }
    }

    #[test]
    fn stack_words_in_passes_text_when_words_only_resemble_stack_words() {
        for text in [
            "the device 96:C4 is no longer attached",
            "ATTACHED",
            "the attempt failed",
            "the status is unknown",
            "the device has no pairing with this PC",
        ] {
            assert_eq!(stack_words_in(text), None, "{text}");
        }
    }

    #[test]
    fn desktop_words_in_finds_each_word_when_text_holds_it() {
        let found = [
            ("Bluetooth on this PC is not responding", "this PC"),
            ("name one with --device XX:YY", "--device"),
            ("pair once with `wartui bluetooth pair`", "`wartui"),
            ("`sudo usermod -aG dialout $USER`", "sudo"),
        ];
        for (text, word) in found {
            assert_eq!(desktop_words_in(text), Some(word), "{text}");
        }
        assert_eq!(desktop_words_in("the Bluetooth connection dropped"), None);
    }

    #[test]
    fn last_down_repeats_when_line_and_words_both_match() {
        let mut last = LastDown::default();
        assert!(!last.repeats(BLUETOOTH_DROPPED, Some("GATT status 257")));
        assert!(last.repeats(BLUETOOTH_DROPPED, Some("GATT status 257")));
        assert!(!last.is_none());
    }

    #[test]
    fn last_down_reports_anew_when_same_line_carries_other_words() {
        let mut last = LastDown::default();
        assert!(!last.repeats(BLUETOOTH_DROPPED, Some("GATT status 257")));
        assert!(!last.repeats(BLUETOOTH_DROPPED, Some("GATT status 133")));
        assert!(!last.repeats(BLUETOOTH_DROPPED, None));
        assert!(last.repeats(BLUETOOTH_DROPPED, None));
    }

    #[test]
    fn last_down_reports_anew_when_line_changes_under_same_words() {
        let mut last = LastDown::default();
        assert!(!last.repeats(BLUETOOTH_DROPPED, Some("gone")));
        assert!(!last.repeats("the device stopped answering over Bluetooth", Some("gone")));
    }
}
