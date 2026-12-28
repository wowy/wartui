//! The take and the give-back over a Pager that is a script: each test reads every command and
//! write in the order they came, the journal's changes among them.

use std::io::Cursor;
use std::path::PathBuf;

use super::*;

const DEVICE: &str = "1-1.2";
const GET: &str = "uci -q get blue5.main.hci";
const CHANGES: &str = "uci changes blue5";
const SET: &str = "uci set blue5.main.hci=1";
const REVERT: &str = "uci revert blue5.main.hci";
const COMMIT: &str = "uci commit blue5";
const RESTART: &str = "/etc/init.d/blue5 restart";
const UNBIND: &str = "unbind < 1-1.2:1.0";
const BIND: &str = "bind < 1-1.2:1.0";
const OFF: &str = "off 1-1.2";
const GPS_GET: &str = "uci -q get pineapd.@pineapd[0].pineapgps";
const GPS_OFF: &str = "uci set pineapd.@pineapd[0].pineapgps=0";
const GPS_ON: &str = "uci set pineapd.@pineapd[0].pineapgps=1";
const GPS_RESTART: &str = "/etc/init.d/pineapd restart";
const SHOW: &str = "uci show pineapd";
const P_CHANGES: &str = "uci changes pineapd";
const P_COMMIT: &str = "uci commit pineapd";
const IW_DEV0: &str = "iw dev wlan0mon info";
const IW_PHY0: &str = "iw phy phy0 channels";
const IW_DEV1: &str = "iw dev wlan1mon info";
const IW_PHY1: &str = "iw phy phy1 channels";
const BANDS_GET: &str = "uci -q get pineapd.wlan1mon.bands";
const BANDS_SET: &str = "uci set pineapd.wlan1mon.bands=6";
const BANDS_BACK: &str = "uci set pineapd.wlan1mon.bands=2,5,6";
const BANDS_REVERT: &str = "uci revert pineapd.wlan1mon.bands";
/// Notes that the journal holds a record, whenever that changed before the line that follows it.
const WRITTEN: &str = "journal written";

/// The MT7628's channels, 2.4 GHz alone, as `iw` lists them.
const PHY0: &str = "Band 1:\n\t* 2412 MHz [1] \n\t  Maximum TX power: 20.0 dBm\n";
/// The MT7921U's, with 6 GHz.
const PHY1: &str = "Band 2:\n\t* 5180 MHz [36] \n\
                    Band 4:\n\t* 5955 MHz [1] \n\t  Maximum TX power: 12.0 dBm\n";

/// What a pairing asks for.
const PAIR: &str = "take adapter\n";
/// What a Bluetooth capture asks for.
const CAPTURE: &str = "take adapter gps\n";

const NO_WAITS: Waits = Waits { lock: FORK_WITHIN, bind: Duration::ZERO };

/// An ordinary give-back, which commits nothing.
const GIVEN_BACK: [&str; 6] = [OFF, BIND, CHANGES, REVERT, GET, RESTART];

/// A Bluetooth capture's take.
const TAKEN: [&str; 9] =
    [GET, CHANGES, GPS_GET, WRITTEN, SET, RESTART, UNBIND, GPS_OFF, GPS_RESTART];

/// What a survey of `pineapd`'s bands asks, finding `wlan1mon`.
const BANDS_SURVEYED: [&str; 6] = [SHOW, IW_DEV0, IW_PHY0, IW_DEV1, IW_PHY1, P_CHANGES];

/// A USB capture's take in prefer 6 GHz.
const USB_TAKEN: [&str; 11] = [
    GPS_GET,
    SHOW,
    IW_DEV0,
    IW_PHY0,
    IW_DEV1,
    IW_PHY1,
    P_CHANGES,
    WRITTEN,
    GPS_OFF,
    BANDS_SET,
    GPS_RESTART,
];

/// Its give-back, which commits nothing.
const USB_GIVEN_BACK: [&str; 5] = [GPS_ON, P_CHANGES, BANDS_REVERT, BANDS_GET, GPS_RESTART];

/// A Pager that is a script.
struct Pager {
    _dir: tempfile::TempDir,
    journal: PathBuf,
    did: Vec<String>,
    /// Whether the journal held a record at the last thing done.
    recorded: bool,
    adapter: Result<Option<String>, String>,
    /// `blue5`'s setting in flash: `None` for no such option.
    flash: Option<String>,
    /// Its uncommitted value.
    pending: Option<String>,
    /// `pineapd`'s GPS setting: `None` for no such option.
    gps: Option<String>,
    /// Whether the GPS setting is an uncommitted change.
    gps_pending: bool,
    /// `wlan1mon`'s bands in flash.
    bands: String,
    /// Their uncommitted value.
    bands_pending: Option<String>,
    /// `wlan1mon`'s `disable` and `hop`.
    disable: &'static str,
    hop: &'static str,
    /// Interface sections on the 2.4 GHz radio, listed after `wlan0mon` and before `wlan1mon`.
    before: Vec<&'static str>,
    /// What else `uci changes blue5` lists.
    others: Vec<&'static str>,
    /// What else `uci changes pineapd` lists.
    pineapd_others: Vec<&'static str>,
    /// What someone else does as the give-back starts.
    meanwhile: Option<fn(&mut Pager)>,
    /// Whether btusb has interface 0.
    bound: bool,
    /// The steps that fail, by the line they are noted as.
    fails: Vec<&'static str>,
    /// Whether the host has no `uci`.
    no_uci: bool,
}

impl Pager {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("a temp dir");
        Self {
            journal: dir.path().join("journal"),
            _dir: dir,
            did: Vec::new(),
            recorded: false,
            adapter: Ok(Some(DEVICE.to_owned())),
            flash: Some("0".to_owned()),
            pending: None,
            gps: Some("1".to_owned()),
            gps_pending: false,
            bands: "2,5,6".to_owned(),
            bands_pending: None,
            disable: "0",
            hop: "1",
            before: Vec::new(),
            others: Vec::new(),
            pineapd_others: Vec::new(),
            meanwhile: None,
            bound: true,
            fails: Vec::new(),
            no_uci: false,
        }
    }

    /// Note `what`, and whether it fails.
    fn note(&mut self, what: String) -> bool {
        let recorded = !self.text().is_empty();
        if recorded && !self.recorded {
            self.did.push(WRITTEN.to_owned());
        }
        self.recorded = recorded;
        let fails = self.fails.contains(&what.as_str());
        self.did.push(what);
        !fails
    }

    /// `uci commit blue5`, whoever runs it.
    fn commit(&mut self) {
        self.flash = self.pending.take().or(self.flash.take());
        self.others.clear();
    }

    /// The setting as `uci get` reads it.
    fn hci(&self) -> Option<&String> {
        self.pending.as_ref().or(self.flash.as_ref())
    }

    /// `uci commit pineapd`, whoever runs it.
    fn commit_pineapd(&mut self) {
        if let Some(bands) = self.bands_pending.take() {
            self.bands = bands;
        }
        self.gps_pending = false;
        self.pineapd_others.clear();
    }

    /// `wlan1mon`'s bands as `uci get` reads them.
    fn wlan1mon_bands(&self) -> &str {
        self.bands_pending.as_deref().unwrap_or(&self.bands)
    }

    /// `uci show pineapd`.
    fn show(&self) -> String {
        let mut text = String::from("pineapd.@pineapd[0]=pineapd\n");
        if let Some(gps) = &self.gps {
            text += &format!("pineapd.@pineapd[0].pineapgps='{gps}'\n");
        }
        let section = |name: &str, disable: &str, hop: &str, bands: &str| {
            format!(
                "pineapd.{name}=interface\npineapd.{name}.device='{name}'\n\
                 pineapd.{name}.disable='{disable}'\npineapd.{name}.hop='{hop}'\n\
                 pineapd.{name}.bands='{bands}'\n"
            )
        };
        text += &section("wlan0mon", "0", "1", "2,5,6");
        for name in &self.before {
            text += &section(name, "0", "1", "2,5,6");
        }
        text += &section("wlan1mon", self.disable, self.hop, self.wlan1mon_bands());
        // Listed by Hak5's config, with no radio under it.
        text + &section("wlan2mon", "0", "1", "2,5,6")
    }

    /// `uci changes pineapd`.
    fn pineapd_changes(&self) -> String {
        let mut text: String =
            self.pineapd_others.iter().map(|other| format!("{other}\n")).collect();
        if self.gps_pending {
            let gps = self.gps.as_deref().unwrap_or_default();
            text += &format!("pineapd.cfg012345.pineapgps='{gps}'\n");
        }
        if let Some(bands) = &self.bands_pending {
            text += &format!("pineapd.wlan1mon.bands='{bands}'\n");
        }
        text
    }

    /// `iw dev <device> info`, or `None` for a device with no radio.
    fn iw_dev(&self, device: &str) -> Option<String> {
        let wiphy = match device {
            "wlan1mon" => 1,
            "wlan0mon" => 0,
            _ if self.before.contains(&device) => 0,
            _ => return None,
        };
        Some(format!("Interface {device}\n\tifindex 9\n\ttype monitor\n\twiphy {wiphy}\n"))
    }

    /// The journal's text.
    fn text(&self) -> String {
        std::fs::read_to_string(&self.journal).unwrap_or_default()
    }

    /// Run the helper on `input`, and return its lines and whether all is back.
    fn hold(&mut self, input: &str) -> (Vec<String>, bool) {
        let journal = self.journal.clone();
        let mut said = Vec::new();
        let mut input = Cursor::new(input.as_bytes().to_vec());
        let clean = hold(self, &journal, NO_WAITS, &mut input, &mut said);
        let said = String::from_utf8(said).expect("text");
        (said.lines().map(str::to_owned).collect(), clean)
    }
}

impl Shell for Pager {
    fn output(&mut self, argv: &[&str]) -> io::Result<Option<String>> {
        if self.no_uci {
            return Err(io::ErrorKind::NotFound.into());
        }
        let line = argv.join(" ");
        if !self.note(line.clone()) {
            return Ok(None);
        }
        match line.as_str() {
            GET => return Ok(self.hci().map(|hci| format!("{hci}\n"))),
            GPS_GET => return Ok(self.gps.as_ref().map(|gps| format!("{gps}\n"))),
            BANDS_GET => return Ok(Some(format!("{}\n", self.wlan1mon_bands()))),
            CHANGES => {
                let key = self.pending.iter().map(|hci| format!("{KEY}='{hci}'\n"));
                let others = self.others.iter().map(|other| format!("{other}\n"));
                return Ok(Some(others.chain(key).collect()));
            }
            P_CHANGES => return Ok(Some(self.pineapd_changes())),
            SHOW => return Ok(Some(self.show())),
            IW_PHY0 => return Ok(Some(PHY0.to_owned())),
            IW_PHY1 => return Ok(Some(PHY1.to_owned())),
            REVERT => self.pending = None,
            BANDS_REVERT => self.bands_pending = None,
            COMMIT => self.commit(),
            P_COMMIT => self.commit_pineapd(),
            line if line.starts_with("iw dev ") => {
                let device = argv.get(2).copied().unwrap_or_default();
                return Ok(self.iw_dev(device));
            }
            set => {
                if let Some(gps) = set.strip_prefix("uci set pineapd.@pineapd[0].pineapgps=") {
                    (self.gps, self.gps_pending) = (Some(gps.to_owned()), true);
                } else if let Some(bands) = set.strip_prefix("uci set pineapd.wlan1mon.bands=") {
                    self.bands_pending = Some(bands.to_owned());
                } else {
                    let hci = set.strip_prefix("uci set blue5.main.hci=").expect("a known command");
                    self.pending = Some(hci.to_owned());
                }
            }
        }
        Ok(Some(String::new()))
    }

    fn restart(&mut self, argv: &[&str], wait: bool) -> io::Result<()> {
        assert!(wait, "each restart is waited for");
        if self.note(argv.join(" ")) { Ok(()) } else { Err(io::ErrorKind::NotFound.into()) }
    }

    fn exists(&mut self, path: &str) -> bool {
        assert_eq!(path, "/sys/bus/usb/drivers/btusb/1-1.2:1.0");
        self.bound
    }

    fn write(&mut self, path: &str, text: &str) -> io::Result<()> {
        let file = path.strip_prefix("/sys/bus/usb/drivers/btusb/").expect("btusb's files alone");
        if !self.note(format!("{file} < {text}")) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.bound = file == "bind";
        Ok(())
    }
}

impl Host for Pager {
    fn adapter(&mut self) -> Result<Option<String>, String> {
        self.adapter.clone()
    }

    fn power_off(&mut self, device: &str) -> Result<(), String> {
        if let Some(meanwhile) = self.meanwhile.take() {
            meanwhile(self);
        }
        if self.note(format!("off {device}")) { Ok(()) } else { Err("no answer".to_owned()) }
    }
}

#[test]
fn adapter_is_taken_and_given_back_in_order_when_the_app_is_done() {
    let mut pager = Pager::new();
    let (said, clean) = pager.hold(PAIR);
    assert_eq!(said, ["free", "taken 1-1.2", "back"]);
    assert!(clean);
    assert_eq!(pager.did[..6], [GET, CHANGES, WRITTEN, SET, RESTART, UNBIND]);
    assert_eq!(pager.did[6..], GIVEN_BACK);
    assert_eq!((pager.hci().map(String::as_str), pager.pending.as_ref()), (Some("0"), None));
    assert_eq!(pager.text(), "", "the journal is emptied last");
}

#[test]
fn adapter_takes_pineapd_off_the_gps_last_and_gives_it_back_last_when_taken_for_a_capture() {
    let mut pager = Pager::new();
    let (said, clean) = pager.hold(CAPTURE);
    assert_eq!(said, ["free", "taken 1-1.2", "back"]);
    assert!(clean);
    assert_eq!(pager.did[..TAKEN.len()], TAKEN);
    let back = [&GIVEN_BACK[..], &[GPS_ON, GPS_RESTART]].concat();
    assert_eq!(pager.did[TAKEN.len()..], back);
    assert_eq!(pager.gps.as_deref(), Some("1"));
    assert_eq!(pager.text(), "");
}

#[test]
fn adapter_leaves_pineapd_alone_when_taken_for_anything_but_a_capture() {
    for asked in [PAIR, "take adapter it\n"] {
        let mut pager = Pager::new();
        let (said, _) = pager.hold(asked);
        assert_eq!(said, ["free", "taken 1-1.2", "back"]);
        assert!(!pager.did.iter().any(|line| line.contains("pineapd")), "{:?}", pager.did);
    }
}

#[test]
fn adapter_changes_no_pineapd_setting_when_its_gps_is_off_or_there_is_none() {
    for gps in [Some("0".to_owned()), None] {
        let mut pager = Pager::new();
        pager.gps.clone_from(&gps);
        let (said, clean) = pager.hold(CAPTURE);
        assert_eq!((said.len(), clean), (3, true));
        let touched: Vec<_> = pager.did.iter().filter(|line| line.contains("pineapd")).collect();
        assert_eq!(touched, [GPS_GET]);
        assert_eq!(pager.gps, gps);
    }
}

#[test]
fn adapter_is_taken_all_the_same_when_pineapd_cannot_be_turned_off() {
    for fails in [GPS_OFF, GPS_RESTART] {
        let mut pager = Pager::new();
        pager.fails = vec![fails];
        let (said, _) = pager.hold(CAPTURE);
        assert_eq!(said[..2], ["free", "taken 1-1.2"], "{fails}");
        // The set may have been made all the same, so the value goes back whatever it came to.
        assert!(pager.did.contains(&GPS_ON.to_owned()), "{fails}: {:?}", pager.did);
        assert_eq!(pager.text(), "", "{fails}");
    }
}

#[test]
fn adapter_never_touches_pineapd_when_the_take_fails_before_it() {
    let mut pager = Pager::new();
    pager.fails = vec![UNBIND];
    let (said, _) = pager.hold(CAPTURE);
    assert_eq!(said[1], format!("refused {}", wording::ADAPTER_NOT_TAKEN));
    assert_eq!(pager.did[..4], TAKEN[..4]);
    let after = &pager.did[4..];
    assert!(!after.iter().any(|line| line.contains("pineapd")), "{after:?}");
    assert_eq!(pager.text(), "");
}

/// What the helper says last, and the Pager after, when `fails` fail on the way back from a
/// capture.
fn left_by(fails: &[&'static str]) -> (String, Pager) {
    let mut pager = Pager::new();
    let journal = pager.journal.clone();
    let mut locked = Journal::lock(&journal, Duration::ZERO).unwrap().expect("free");
    let asked = Purpose::capture(HostLink::Bluetooth, false);
    let record = take(&mut pager, &mut locked, NO_WAITS, asked).expect("taken");
    pager.fails = fails.to_vec();
    let left = give_back(&mut pager, &mut locked, &record, NO_WAITS).expect_err("left");
    (left.to_owned(), pager)
}

#[test]
fn adapter_keeps_the_record_and_says_so_when_only_pineapd_is_not_back() {
    let (left, mut pager) = left_by(&[GPS_ON]);
    assert_eq!(left, wording::PINEAPD_LEFT);
    assert!(pager.bound);
    assert!(abandoned(&pager.journal), "the next helper tries again");

    pager.fails.clear();
    assert_eq!(pager.hold(""), (vec!["free".to_owned(), "back".to_owned()], true));
    assert_eq!(pager.gps.as_deref(), Some("1"));
    assert_eq!(pager.text(), "");
}

#[test]
fn adapter_keeps_no_record_when_pineapd_only_fails_to_restart() {
    let (left, pager) = left_by(&[GPS_RESTART]);
    assert_eq!(left, wording::PINEAPD_LEFT);
    assert_eq!(pager.gps.as_deref(), Some("1"), "its setting is back");
    assert_eq!(pager.text(), "");
}

#[test]
fn adapter_says_its_own_trouble_first_when_pineapd_is_not_back_either() {
    let cases = [(BIND, wording::ADAPTER_LEFT), (REVERT, wording::ADAPTER_SETTING_LEFT)];
    for (fails, why) in cases {
        let (left, pager) = left_by(&[fails, GPS_ON]);
        assert_eq!(left, why);
        assert!(!pager.text().is_empty());
        // And `pineapd` goes back whatever came before it.
        let (left, pager) = left_by(&[fails]);
        assert_eq!((left.as_str(), pager.gps.as_deref()), (why, Some("1")));
    }
}

#[test]
fn adapter_changes_nothing_when_the_app_ends_before_it_asks() {
    let mut pager = Pager::new();
    assert_eq!(pager.hold(""), (vec!["free".to_owned(), "back".to_owned()], true));
    assert!(pager.did.is_empty());
}

#[test]
fn adapter_sets_the_value_back_when_a_change_was_pending_before() {
    let mut pager = Pager::new();
    (pager.pending, pager.others) = (Some("2".to_owned()), vec!["blue5.main.window='30'"]);
    pager.hold(PAIR);
    assert!(pager.did.contains(&"uci set blue5.main.hci=2".to_owned()), "{:?}", pager.did);
    assert!(!pager.did.contains(&REVERT.to_owned()), "a revert would drop that change");
    assert!(!pager.did.contains(&COMMIT.to_owned()), "it stays uncommitted");
}

#[test]
fn adapter_is_not_back_when_the_pending_changes_cannot_be_read() {
    let mut pager = Pager::new();
    pager.fails = vec![CHANGES];
    let (said, _) = pager.hold(PAIR);
    assert_eq!(said.last(), Some(&format!("left {}", wording::ADAPTER_SETTING_LEFT)));
    assert!(pager.did.contains(&"uci set blue5.main.hci=0".to_owned()), "undone all the same");
    assert!(!pager.text().is_empty());
}

/// A take and a give-back around what `meanwhile` does to `blue5`, as the lines of the give-back,
/// the last one said, and the Pager after.
fn around(meanwhile: fn(&mut Pager)) -> (Vec<String>, String, Pager) {
    let mut pager = Pager::new();
    pager.meanwhile = Some(meanwhile);
    let (said, _) = pager.hold(PAIR);
    let did = pager.did.split_off(6);
    (did, said.last().cloned().expect("a line"), pager)
}

/// How many of `lines` are `uci` or `iw` commands, which are held to the same limit.
fn uci_count(lines: &[String]) -> u32 {
    let count =
        lines.iter().filter(|line| line.starts_with("uci ") || line.starts_with("iw ")).count();
    u32::try_from(count).expect("a few")
}

#[test]
fn adapter_commits_the_old_value_when_someone_committed_the_borrowed_one() {
    let (did, said, pager) = around(Pager::commit);
    let set = "uci set blue5.main.hci=0";
    let uci = [CHANGES, GET, set, CHANGES, COMMIT, GET, CHANGES];
    assert_eq!(did, [&[OFF, BIND], &uci[..], &[RESTART]].concat());
    assert_eq!(said, "back");
    assert_eq!((pager.flash.as_deref(), pager.pending.as_deref()), (Some("0"), None));
    assert_eq!(pager.text(), "");
}

#[test]
fn adapter_runs_no_more_uci_commands_than_its_wait_allows_for() {
    // Committed, then set again by someone: every step of both corrections runs. And as many
    // interfaces as are looked at, the last on the 6 GHz radio.
    let mut pager = Pager::new();
    pager.before = vec!["wlan0a", "wlan0b"];
    pager.meanwhile = Some(|pager| {
        pager.commit();
        pager.pending = Some("3".to_owned());
        pager.commit_pineapd();
        pager.bands_pending = Some(pineapd::NARROWED.to_owned());
    });
    let (said, _) = pager.hold("take adapter gps 6ghz\n");
    assert_eq!(said.last().map(String::as_str), Some("back"));
    assert_eq!(pager.wlan1mon_bands(), "2,5,6");
    let at = pager.did.iter().position(|line| line == OFF).expect("given back");
    let (take, back) = pager.did.split_at(at);
    assert_eq!((uci_count(take), uci_count(back)), (TAKE_UCI, GIVE_BACK_UCI), "{:?}", pager.did);
    for lines in [take, back] {
        let restarts = lines.iter().filter(|line| line.ends_with(" restart")).count();
        assert_eq!(restarts, RESTARTS as usize, "{lines:?}");
    }
}

#[test]
fn adapter_leaves_the_old_value_pending_when_others_have_changes_of_their_own() {
    let (did, said, mut pager) = around(|pager| {
        pager.commit();
        pager.others = vec!["blue5.main.window='30'"];
    });
    assert!(!did.contains(&COMMIT.to_owned()), "{did:?}");
    assert_eq!(did.last().map(String::as_str), Some(RESTART));
    assert_eq!(said, format!("left {}", wording::ADAPTER_SETTING_LEFT));
    assert_eq!((pager.flash.as_deref(), pager.pending.as_deref()), (Some("1"), Some("0")));
    // No later helper could commit it either, so nothing is kept to refuse the next capture.
    assert_eq!(pager.text(), "");
    assert!(!abandoned(&pager.journal));

    pager.did.clear();
    let (said, clean) = pager.hold(PAIR);
    assert_eq!(
        (said, clean),
        (vec!["free".to_owned(), "taken 1-1.2".to_owned(), "back".to_owned()], true)
    );
    // And once they commit theirs, this is saved with it.
    pager.commit();
    assert_eq!((pager.flash.as_deref(), pager.pending.as_deref()), (Some("0"), None));
}

#[test]
fn adapter_keeps_the_record_when_a_step_of_the_blue5_correction_fails() {
    // Steps the take never runs, so it is the correction that fails.
    for fails in ["uci set blue5.main.hci=0", COMMIT] {
        let mut pager = Pager::new();
        pager.meanwhile = Some(Pager::commit);
        pager.fails = vec![fails];
        let (said, clean) = pager.hold(PAIR);
        assert_eq!(
            said.last(),
            Some(&format!("left {}", wording::ADAPTER_SETTING_LEFT)),
            "{fails}"
        );
        assert!(!clean);
        assert!(abandoned(&pager.journal), "{fails}: a retry may get past it");
    }
}

#[test]
fn adapter_leaves_the_setting_alone_when_someone_chose_another() {
    let (did, said, pager) = around(|pager| {
        pager.pending = Some("2".to_owned());
        pager.commit();
    });
    assert_eq!(did, [OFF, BIND, CHANGES, GET, RESTART]);
    assert_eq!(said, "back");
    assert_eq!(pager.hci().map(String::as_str), Some("2"));
    assert_eq!(pager.text(), "");
}

#[test]
fn adapter_changes_no_setting_when_someone_reverted_the_borrowed_one() {
    let (did, said, pager) = around(|pager| pager.pending = None);
    assert_eq!(did, [OFF, BIND, CHANGES, GET, RESTART]);
    assert_eq!(said, "back");
    assert_eq!(pager.hci().map(String::as_str), Some("0"));
}

#[test]
fn adapter_commits_nothing_when_its_own_value_was_there_before() {
    let mut pager = Pager::new();
    pager.flash = Some("1".to_owned());
    let (said, clean) = pager.hold(PAIR);
    assert!(clean, "{said:?}");
    assert!(!pager.did.contains(&COMMIT.to_owned()), "{:?}", pager.did);
    assert_eq!(pager.hci().map(String::as_str), Some("1"));
}

#[test]
fn adapter_is_not_back_when_the_correction_does_not_hold() {
    let set = "uci set blue5.main.hci=0";
    for fails in [set, COMMIT, GET] {
        let mut pager = Pager::new();
        let journal = pager.journal.clone();
        let mut locked = Journal::lock(&journal, Duration::ZERO).unwrap().expect("free");
        let record = take(&mut pager, &mut locked, NO_WAITS, Purpose::PAIRING).expect("taken");
        pager.commit();
        pager.fails = vec![fails];
        let left = give_back(&mut pager, &mut locked, &record, NO_WAITS);
        assert_eq!(left, Err(wording::ADAPTER_SETTING_LEFT), "{fails}");
        assert!(locked.record().is_some(), "{fails}");
        assert_eq!(pager.did.last().map(String::as_str), Some(RESTART), "{fails}");
    }
}

#[test]
fn adapter_reads_only_its_own_key_when_changes_are_listed() {
    assert!(changes_key("blue5.main.hci='1'"));
    assert!(changes_key("-blue5.main.hci"));
    assert!(!changes_key("blue5.main.hci_extra='1'"));
    assert!(!changes_key("blue5.main.window='30'"));
    assert!(!changes_key(""));
}

#[test]
fn adapter_leaves_blue5_alone_when_there_is_none() {
    let mut pager = Pager::new();
    pager.flash = None;
    let (said, clean) = pager.hold(PAIR);
    assert_eq!((said.len(), clean), (3, true));
    assert_eq!(pager.did, [GET, WRITTEN, UNBIND, OFF, BIND]);
}

#[test]
fn adapter_unbinds_nothing_when_btusb_does_not_have_it() {
    let mut pager = Pager::new();
    pager.bound = false;
    pager.hold(PAIR);
    assert!(!pager.did.contains(&UNBIND.to_owned()), "{:?}", pager.did);
    assert!(pager.did.contains(&BIND.to_owned()), "it goes back to btusb all the same");
}

#[test]
fn adapter_is_refused_with_nothing_changed_when_the_host_is_no_pager() {
    for (adapter, no_uci) in [(Ok(None), false), (Ok(Some(DEVICE.to_owned())), true)] {
        let mut pager = Pager::new();
        (pager.adapter, pager.no_uci) = (adapter, no_uci);
        let (said, _) = pager.hold(PAIR);
        assert_eq!(said, ["free".to_owned(), format!("refused {}", wording::ADAPTER_ABSENT)]);
        assert!(pager.did.is_empty(), "{:?}", pager.did);
        assert_eq!(pager.text(), "");
    }
}

#[test]
fn adapter_undoes_a_take_when_any_step_of_it_fails() {
    // The steps that run, and btusb left bound means nothing to switch off.
    let cases: [(&str, &[&str]); 3] = [
        (SET, &[SET, CHANGES, GET, RESTART]),
        (UNBIND, &[SET, RESTART, UNBIND, CHANGES, REVERT, GET, RESTART]),
        (RESTART, &[SET, RESTART, CHANGES, REVERT, GET, RESTART]),
    ];
    for (fails, ran) in cases {
        let mut pager = Pager::new();
        pager.fails = vec![fails];
        let (said, clean) = pager.hold(PAIR);
        let refused = format!("refused {}", wording::ADAPTER_NOT_TAKEN);
        assert_eq!(said, ["free".to_owned(), refused], "{fails}");
        assert!(!clean);
        assert_eq!(pager.did[..3], [GET, CHANGES, WRITTEN], "{fails}");
        assert_eq!(pager.did[3..], *ran, "{fails}");
        assert_eq!(pager.text(), "", "{fails}: undone, so nothing is left to give back");
    }
}

#[test]
fn adapter_runs_every_step_back_when_one_fails() {
    for fails in GIVEN_BACK {
        let mut pager = Pager::new();
        let journal = pager.journal.clone();
        let mut locked = Journal::lock(&journal, Duration::ZERO).unwrap().expect("free");
        let record = take(&mut pager, &mut locked, NO_WAITS, Purpose::PAIRING).expect("taken");
        pager.did.clear();
        pager.fails = vec![fails];
        let left = give_back(&mut pager, &mut locked, &record, NO_WAITS);
        let setting = [CHANGES, REVERT, GET].contains(&fails);
        let why = if setting { wording::ADAPTER_SETTING_LEFT } else { wording::ADAPTER_LEFT };
        assert_eq!(left, Err(why), "{fails}");
        let steps = [OFF, BIND, CHANGES, REVERT, RESTART];
        assert!(steps.iter().all(|step| pager.did.contains(&(*step).to_owned())), "{fails}");
        // The journal goes only once btusb has the adapter and uci is back.
        assert_eq!(locked.record().is_some(), setting || fails == BIND, "{fails}");
    }
}

#[test]
fn adapter_says_what_is_left_when_it_cannot_be_given_back() {
    let mut pager = Pager::new();
    pager.fails = vec![BIND];
    let (said, clean) = pager.hold(PAIR);
    let left = format!("left {}", wording::ADAPTER_LEFT);
    assert_eq!(said, ["free".to_owned(), "taken 1-1.2".to_owned(), left]);
    assert!(!clean);
    assert!(abandoned(&pager.journal), "the next run gives it back");
}

#[test]
fn adapter_gives_back_what_a_dead_owner_left_when_a_helper_starts() {
    let mut pager = Pager::new();
    let record = "device 1-1.2\nhci 3\npending true\nend\n";
    std::fs::write(&pager.journal, record).expect("a journal");
    (pager.bound, pager.recorded, pager.pending) = (false, true, Some("1".to_owned()));
    assert!(abandoned(&pager.journal));
    assert_eq!(pager.hold(""), (vec!["free".to_owned(), "back".to_owned()], true));
    assert_eq!(pager.did, [OFF, BIND, CHANGES, "uci set blue5.main.hci=3", GET, RESTART]);
    assert!(!abandoned(&pager.journal));
}

#[test]
fn adapter_gives_pineapd_back_when_a_dead_owner_left_its_value() {
    let mut pager = Pager::new();
    let record = "device 1-1.2\nhci 0\npending false\ngps 2\nend\n";
    std::fs::write(&pager.journal, record).expect("a journal");
    (pager.bound, pager.recorded) = (false, true);
    (pager.pending, pager.gps) = (Some("1".to_owned()), Some("0".to_owned()));
    assert_eq!(pager.hold(""), (vec!["free".to_owned(), "back".to_owned()], true));
    let back = [&GIVEN_BACK[..], &["uci set pineapd.@pineapd[0].pineapgps=2", GPS_RESTART]];
    assert_eq!(pager.did, back.concat());
    assert!(!abandoned(&pager.journal));
}

#[test]
fn adapter_is_not_taken_again_when_a_dead_owners_cannot_be_given_back() {
    let mut pager = Pager::new();
    let record = "device 1-1.2\nhci 0\npending false\nend\n";
    std::fs::write(&pager.journal, record).expect("a journal");
    (pager.bound, pager.fails) = (false, vec![BIND]);
    let (said, clean) = pager.hold(PAIR);
    assert_eq!(said, [format!("left {}", wording::ADAPTER_LEFT)]);
    assert!(!clean);
    assert!(!pager.did.contains(&SET.to_owned()));
    assert_eq!(pager.text(), record, "what was there is still written down");
}

#[test]
fn adapter_is_left_alone_when_its_owner_lives() {
    let mut pager = Pager::new();
    let journal = pager.journal.clone();
    let mut owner = Journal::lock(&journal, Duration::ZERO).unwrap().expect("free");
    let interface = Interface::of(DEVICE);
    let record = Record { interface, ..Record::default() };
    owner.write(&record).expect("written");

    assert_eq!(super::owner(&journal), Some(Owner::Lives));
    assert!(!abandoned(&journal));
    assert!(!recover(&mut pager, &journal, NO_WAITS));
    let (said, _) = pager.hold(PAIR);
    assert_eq!(said, [format!("refused {}", wording::ADAPTER_BUSY)]);
    assert!(pager.did.is_empty(), "{:?}", pager.did);

    drop(owner);
    assert!(abandoned(&journal), "a dead owner holds no lock");
    assert!(recover(&mut pager, &journal, NO_WAITS));
}

#[test]
fn journal_is_not_made_when_nothing_was_ever_taken() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("journal");
    assert_eq!(owner(&path), None);
    assert!(!path.exists());
}

#[test]
fn journal_has_no_owner_when_it_is_empty() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("journal");
    let locked = Journal::lock(&path, Duration::ZERO).unwrap().expect("free");
    assert_eq!(owner(&path), None, "its owner has changed nothing");
    drop(locked);
    assert_eq!(owner(&path), None);
}

#[test]
fn interface_names_only_interface_0_when_made_from_any_text() {
    for device in ["1-1.2", "2-1", "1-1.4.3", "10-12"] {
        let interface = Interface::of(device).expect(device);
        assert_eq!(interface.name(), format!("{device}:1.0"));
    }
    let others = [
        "",
        "1",
        "1-",
        "-1",
        "1-1.",
        "1-1..2",
        "1-1.2:1.1",
        "1-1.2:1.0",
        "usb1",
        "1-1.2\n",
        "../1-1",
    ];
    for text in others {
        assert_eq!(Interface::of(text), None, "{text:?}");
    }
}

/// A record with and without each setting, and the text each is held as.
fn records() -> Vec<(Record, &'static str)> {
    let interface = Interface::of(DEVICE);
    let blue5 = Some(Blue5 { hci: "0".to_owned(), pending: false });
    let gps = Taken::of("1".to_owned());
    let bands = Bands::of("wlan1mon", "2,5,6", false);
    vec![
        (
            Record {
                interface: interface.clone(),
                blue5: blue5.clone(),
                pineapd: gps.clone(),
                bands: bands.clone(),
            },
            "device 1-1.2\nhci 0\npending false\ngps 1\nbands wlan1mon 2,5,6 false\nend\n",
        ),
        (
            Record {
                interface: interface.clone(),
                blue5: blue5.clone(),
                pineapd: gps.clone(),
                bands: None,
            },
            "device 1-1.2\nhci 0\npending false\ngps 1\nend\n",
        ),
        (
            Record { interface: interface.clone(), blue5, ..Record::default() },
            "device 1-1.2\nhci 0\npending false\nend\n",
        ),
        (
            Record { interface: interface.clone(), pineapd: gps.clone(), ..Record::default() },
            "device 1-1.2\ngps 1\nend\n",
        ),
        (Record { interface, ..Record::default() }, "device 1-1.2\nend\n"),
        // A USB capture's: `pineapd` alone.
        (
            Record { pineapd: gps.clone(), bands: bands.clone(), ..Record::default() },
            "gps 1\nbands wlan1mon 2,5,6 false\nend\n",
        ),
        (Record { pineapd: gps, ..Record::default() }, "gps 1\nend\n"),
        (Record { bands, ..Record::default() }, "bands wlan1mon 2,5,6 false\nend\n"),
    ]
}

#[test]
fn journal_reads_the_record_it_holds_when_any_setting_is_in_it() {
    for (record, text) in records() {
        assert_eq!(record.text(), text);
        assert_eq!(Record::parse(text), Some(record));
    }
    let others = [
        "device 1-1.2\nmore\nend\n",
        "device 1-1.2\ngps 1\ngps 1\nend\n",
        "bands wlan1mon 2,5,6 false\ngps 1\nend\n",
        "bands wlan1mon 2,5,6\nend\n",
        "bands wlan1mon 2,5,6 false extra\nend\n",
        "bands wlan1mon 2,5,6 maybe\nend\n",
        "bands wlan1mon;reboot 2,5,6 false\nend\n",
        "bands wlan1mon 2,5,6;reboot false\nend\n",
        "bands  6 false\nend\n",
    ];
    for text in others {
        assert_eq!(Record::parse(text), None, "{text:?}");
    }
}

#[test]
fn journal_reads_no_record_when_it_is_cut_short() {
    for (record, text) in records() {
        for end in 0..text.len() {
            assert_eq!(Record::parse(&text[..end]), None, "{:?}", &text[..end]);
        }
        if record.interface.is_some() {
            let other = text.replace("1-1.2", "1-1.2:1.1");
            assert_eq!(Record::parse(&other), None, "no other interface comes out of a journal");
        }
    }
}

#[test]
fn purpose_says_each_word_it_asks_for_and_reads_it_back() {
    let cases = [
        (Purpose::PAIRING, "take adapter"),
        (Purpose::capture(HostLink::Bluetooth, false), "take adapter gps"),
        (Purpose::capture(HostLink::Bluetooth, true), "take adapter gps 6ghz"),
        (Purpose::capture(HostLink::Usb, false), "take gps"),
        (Purpose::capture(HostLink::Usb, true), "take gps 6ghz"),
    ];
    for (purpose, line) in cases {
        assert_eq!(purpose.line(), line);
        assert_eq!(Purpose::of(line), purpose);
    }
    // With no device, what a USB capture takes: `blue5` keeps the adapter.
    for six_ghz in [false, true] {
        let none = Purpose::capture(HostLink::None, six_ghz);
        assert!(!none.adapter, "{none:?}");
        assert_eq!(none, Purpose::capture(HostLink::Usb, six_ghz));
    }
    assert_eq!(Purpose::of("take"), Purpose::default());
    assert_eq!(
        Purpose::of("take gps wifi"),
        Purpose::capture(HostLink::Usb, false),
        "unknown: none"
    );
}

#[test]
fn adapter_narrows_pineapds_bands_and_gives_them_back_when_a_usb_capture_asks_for_6ghz() {
    let mut pager = Pager::new();
    let (said, clean) = pager.hold("take gps 6ghz\n");
    assert_eq!(said, ["free", "taken", "back"]);
    assert!(clean);
    assert_eq!(pager.did[..USB_TAKEN.len()], USB_TAKEN);
    assert_eq!(pager.did[USB_TAKEN.len()..], USB_GIVEN_BACK);
    assert!(!pager.did.iter().any(|line| line.contains("blue5") || line.contains("btusb")));
    assert_eq!((pager.bands.as_str(), pager.bands_pending.as_deref()), ("2,5,6", None));
    assert_eq!(pager.gps.as_deref(), Some("1"));
    assert_eq!(pager.text(), "");
}

#[test]
fn adapter_restarts_pineapd_once_for_gps_and_bands_when_a_bluetooth_capture_asks_for_6ghz() {
    let mut pager = Pager::new();
    let (said, clean) = pager.hold("take adapter gps 6ghz\n");
    assert_eq!(said, ["free", "taken 1-1.2", "back"]);
    assert!(clean);
    let take = [
        &[GET, CHANGES, GPS_GET][..],
        &BANDS_SURVEYED,
        &[WRITTEN, SET, RESTART, UNBIND, GPS_OFF, BANDS_SET, GPS_RESTART],
    ]
    .concat();
    assert_eq!(pager.did[..take.len()], take);
    assert_eq!(pager.did[take.len()..], [&GIVEN_BACK[..], &USB_GIVEN_BACK].concat());
    assert_eq!(pager.wlan1mon_bands(), "2,5,6");
}

#[test]
fn adapter_narrows_only_the_interface_whose_radio_lists_6_ghz_when_asked_for_6ghz() {
    let mut pager = Pager::new();
    pager.hold("take gps 6ghz\n");
    let sets: Vec<_> = pager.did.iter().filter(|line| line.contains(".bands=")).collect();
    assert_eq!(sets, [BANDS_SET], "wlan0mon keeps its bands");
}

#[test]
fn adapter_changes_no_bands_when_no_hopping_interface_lists_6_ghz() {
    let cases: [fn(&mut Pager); 4] = [
        |pager| pager.disable = "1",
        |pager| pager.hop = "0",
        |pager| pager.bands = "2,5".to_owned(),
        |pager| pager.bands = pineapd::NARROWED.to_owned(),
    ];
    for (case, set) in cases.into_iter().enumerate() {
        let mut pager = Pager::new();
        set(&mut pager);
        let (said, clean) = pager.hold("take 6ghz\n");
        assert_eq!(
            (said, clean),
            (vec!["free".to_owned(), "taken".to_owned(), "back".to_owned()], true)
        );
        assert!(!pager.did.iter().any(|line| line.contains(".bands")), "{case}: {:?}", pager.did);
        assert!(!pager.did.contains(&WRITTEN.to_owned()), "{case}: nothing to write down");
        assert!(!pager.did.contains(&GPS_RESTART.to_owned()), "{case}: no restart");
    }
}

#[test]
fn adapter_sets_the_bands_back_when_a_change_was_pending_before() {
    let mut pager = Pager::new();
    pager.bands_pending = Some("2,6".to_owned());
    pager.hold("take gps 6ghz\n");
    assert!(
        pager.did.contains(&"uci set pineapd.wlan1mon.bands=2,6".to_owned()),
        "{:?}",
        pager.did
    );
    assert!(!pager.did.contains(&BANDS_REVERT.to_owned()), "a revert would drop that change");
    assert!(!pager.did.contains(&P_COMMIT.to_owned()), "it stays uncommitted");
    assert_eq!((pager.bands.as_str(), pager.bands_pending.as_deref()), ("2,5,6", Some("2,6")));
}

#[test]
fn adapter_commits_the_old_bands_when_someone_committed_the_narrowed_ones() {
    let mut pager = Pager::new();
    pager.meanwhile = Some(Pager::commit_pineapd);
    let (said, clean) = pager.hold("take adapter gps 6ghz\n");
    assert_eq!((said.last().map(String::as_str), clean), (Some("back"), true));
    assert!(pager.did.contains(&P_COMMIT.to_owned()), "{:?}", pager.did);
    assert_eq!((pager.bands.as_str(), pager.bands_pending.as_deref()), ("2,5,6", None));
    assert_eq!(pager.gps.as_deref(), Some("1"), "the GPS is saved with them");
    assert_eq!(pager.text(), "");
}

#[test]
fn adapter_leaves_the_old_bands_pending_when_others_have_changes_of_their_own() {
    let mut pager = Pager::new();
    pager.meanwhile = Some(|pager| {
        pager.commit_pineapd();
        pager.pineapd_others = vec!["pineapd.wlan0mon.channel='6'"];
    });
    let (said, clean) = pager.hold("take adapter gps 6ghz\n");
    assert_eq!(said.last(), Some(&format!("left {}", wording::PINEAPD_BANDS_LEFT)));
    assert!(!clean);
    assert!(pager.did.contains(&BANDS_BACK.to_owned()), "{:?}", pager.did);
    assert!(!pager.did.contains(&P_COMMIT.to_owned()), "{:?}", pager.did);
    assert_eq!(pager.did.last().map(String::as_str), Some(GPS_RESTART), "restarted all the same");
    assert_eq!((pager.bands.as_str(), pager.bands_pending.as_deref()), ("6", Some("2,5,6")));
    // No later helper could commit them either, so nothing is kept to refuse the next capture.
    assert_eq!(pager.text(), "");
    assert!(!abandoned(&pager.journal));

    let (said, clean) = pager.hold("take gps 6ghz\n");
    assert_eq!(
        (said, clean),
        (vec!["free".to_owned(), "taken".to_owned(), "back".to_owned()], true)
    );
    // And once they commit theirs, this is saved with it.
    pager.commit_pineapd();
    assert_eq!(pager.bands, "2,5,6");
}

#[test]
fn adapter_commits_no_bands_when_the_gps_is_not_back() {
    let mut pager = Pager::new();
    pager.meanwhile = Some(Pager::commit_pineapd);
    pager.fails = vec![GPS_ON];
    let (said, clean) = pager.hold("take adapter gps 6ghz\n");
    assert_eq!(said.last(), Some(&format!("left {}", wording::PINEAPD_BANDS_LEFT)));
    assert!(!clean);
    // The commit would save the GPS's `0` with them.
    assert!(!pager.did.contains(&P_COMMIT.to_owned()), "{:?}", pager.did);
    assert!(pager.did.contains(&BANDS_BACK.to_owned()), "set back all the same");
    assert!(abandoned(&pager.journal), "the next helper tries again");
}

#[test]
fn adapter_commits_no_bands_when_someone_elses_gps_change_pends() {
    let mut pager = Pager::new();
    pager.meanwhile = Some(|pager| {
        pager.commit_pineapd();
        (pager.gps, pager.gps_pending) = (Some("0".to_owned()), true);
    });
    // This capture leaves the GPS alone, so its pending change is someone else's.
    let (said, clean) = pager.hold("take adapter 6ghz\n");
    assert_eq!(said.last(), Some(&format!("left {}", wording::PINEAPD_BANDS_LEFT)));
    assert!(!clean);
    assert!(!pager.did.contains(&P_COMMIT.to_owned()), "{:?}", pager.did);
    assert_eq!((pager.bands.as_str(), pager.bands_pending.as_deref()), ("6", Some("2,5,6")));
    assert_eq!(pager.text(), "", "blocked: nothing kept");
    let (said, _) = pager.hold(PAIR);
    assert_eq!(said.first().map(String::as_str), Some("free"));
}

#[test]
fn adapter_gives_the_bands_back_all_the_same_when_their_set_fails() {
    let mut pager = Pager::new();
    pager.fails = vec![BANDS_SET];
    let (said, clean) = pager.hold("take gps 6ghz\n");
    assert_eq!(
        (said, clean),
        (vec!["free".to_owned(), "taken".to_owned(), "back".to_owned()], true)
    );
    // It may have been made all the same, so the record keeps the value.
    let back = pager.did.iter().position(|line| line == GPS_ON).expect("given back");
    assert!(pager.did[back..].contains(&BANDS_GET.to_owned()), "{:?}", pager.did);
    assert_eq!(pager.wlan1mon_bands(), "2,5,6");
}

#[test]
fn adapter_gives_the_bands_back_when_a_dead_owner_left_them() {
    let mut pager = Pager::new();
    std::fs::write(&pager.journal, "bands wlan1mon 2,5,6 false\nend\n").expect("a journal");
    (pager.recorded, pager.bands_pending) = (true, Some(pineapd::NARROWED.to_owned()));
    assert!(abandoned(&pager.journal));
    let journal = pager.journal.clone();
    assert!(recover(&mut pager, &journal, NO_WAITS));
    assert_eq!(pager.did, [P_CHANGES, BANDS_REVERT, BANDS_GET, GPS_RESTART]);
    assert_eq!((pager.bands.as_str(), pager.bands_pending.as_deref()), ("2,5,6", None));
    assert!(!abandoned(&pager.journal));
}

#[test]
fn adapter_says_the_bands_are_left_when_they_cannot_be_read_back() {
    let mut pager = Pager::new();
    let journal = pager.journal.clone();
    let mut locked = Journal::lock(&journal, Duration::ZERO).unwrap().expect("free");
    let asked = Purpose::capture(HostLink::Usb, true);
    let record = take(&mut pager, &mut locked, NO_WAITS, asked).expect("taken");
    pager.fails = vec![BANDS_GET];
    let left = give_back(&mut pager, &mut locked, &record, NO_WAITS);
    assert_eq!(left, Err(wording::PINEAPD_BANDS_LEFT));
    assert!(locked.record().is_some(), "kept for the next helper");
    assert_eq!(pager.did.last().map(String::as_str), Some(GPS_RESTART));
}

#[test]
fn adapter_keeps_the_record_when_a_step_of_the_bands_correction_fails() {
    for fails in [BANDS_BACK, P_COMMIT, P_CHANGES] {
        let mut pager = Pager::new();
        let journal = pager.journal.clone();
        let mut locked = Journal::lock(&journal, Duration::ZERO).unwrap().expect("free");
        let asked = Purpose::capture(HostLink::Usb, true);
        let record = take(&mut pager, &mut locked, NO_WAITS, asked).expect("taken");
        pager.commit_pineapd();
        pager.fails = vec![fails];
        let left = give_back(&mut pager, &mut locked, &record, NO_WAITS);
        assert_eq!(left, Err(wording::PINEAPD_BANDS_LEFT), "{fails}");
        assert!(locked.record().is_some(), "{fails}: a retry may get past it");
    }
}
