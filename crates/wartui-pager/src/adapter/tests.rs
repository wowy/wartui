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
/// Notes that the journal holds a record, whenever that changed before the line that follows it.
const WRITTEN: &str = "journal written";

const NO_WAITS: Waits = Waits { lock: FORK_WITHIN, bind: Duration::ZERO };

/// An ordinary give-back, which commits nothing.
const GIVEN_BACK: [&str; 6] = [OFF, BIND, CHANGES, REVERT, GET, RESTART];

/// A capture's take.
const TAKEN: [&str; 9] =
    [GET, CHANGES, GPS_GET, WRITTEN, SET, RESTART, UNBIND, GPS_OFF, GPS_RESTART];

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
    /// What else `uci changes` lists.
    others: Vec<&'static str>,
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
            others: Vec::new(),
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
            CHANGES => {
                let key = self.pending.iter().map(|hci| format!("{KEY}='{hci}'\n"));
                let others = self.others.iter().map(|other| format!("{other}\n"));
                return Ok(Some(others.chain(key).collect()));
            }
            REVERT => self.pending = None,
            COMMIT => self.commit(),
            set => match set.strip_prefix("uci set pineapd.@pineapd[0].pineapgps=") {
                Some(gps) => self.gps = Some(gps.to_owned()),
                None => {
                    let hci = set.strip_prefix("uci set blue5.main.hci=").expect("a known command");
                    self.pending = Some(hci.to_owned());
                }
            },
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
    let (said, clean) = pager.hold("take\n");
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
    let (said, clean) = pager.hold("take gps\n");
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
    for asked in ["take\n", "take it\n"] {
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
        let (said, clean) = pager.hold("take gps\n");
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
        let (said, _) = pager.hold("take gps\n");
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
    let (said, _) = pager.hold("take gps\n");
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
    let record = take(&mut pager, &mut locked, NO_WAITS, true).expect("taken");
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
    pager.hold("take\n");
    assert!(pager.did.contains(&"uci set blue5.main.hci=2".to_owned()), "{:?}", pager.did);
    assert!(!pager.did.contains(&REVERT.to_owned()), "a revert would drop that change");
    assert!(!pager.did.contains(&COMMIT.to_owned()), "it stays uncommitted");
}

#[test]
fn adapter_is_not_back_when_the_pending_changes_cannot_be_read() {
    let mut pager = Pager::new();
    pager.fails = vec![CHANGES];
    let (said, _) = pager.hold("take\n");
    assert_eq!(said.last(), Some(&format!("left {}", wording::ADAPTER_SETTING_LEFT)));
    assert!(pager.did.contains(&"uci set blue5.main.hci=0".to_owned()), "undone all the same");
    assert!(!pager.text().is_empty());
}

/// A take and a give-back around what `meanwhile` does to `blue5`, as the lines of the give-back,
/// the last one said, and the Pager after.
fn around(meanwhile: fn(&mut Pager)) -> (Vec<String>, String, Pager) {
    let mut pager = Pager::new();
    pager.meanwhile = Some(meanwhile);
    let (said, _) = pager.hold("take\n");
    let did = pager.did.split_off(6);
    (did, said.last().cloned().expect("a line"), pager)
}

/// How many of `lines` are `uci` commands.
fn uci_count(lines: &[String]) -> u32 {
    let count = lines.iter().filter(|line| line.starts_with("uci")).count();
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
    // Committed, then set again by someone: every step of the correction runs.
    let mut pager = Pager::new();
    pager.meanwhile = Some(|pager| {
        pager.commit();
        pager.pending = Some("3".to_owned());
    });
    let (said, _) = pager.hold("take gps\n");
    assert_eq!(said.last().map(String::as_str), Some("back"));
    let (take, back) = pager.did.split_at(TAKEN.len());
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
    assert!(abandoned(&pager.journal), "the next run tries again");

    // Once they have committed theirs, and this with it.
    pager.commit();
    assert_eq!(pager.hold(""), (vec!["free".to_owned(), "back".to_owned()], true));
    assert_eq!(pager.hci().map(String::as_str), Some("0"));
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
    let (said, clean) = pager.hold("take\n");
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
        let record = take(&mut pager, &mut locked, NO_WAITS, false).expect("taken");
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
    let (said, clean) = pager.hold("take\n");
    assert_eq!((said.len(), clean), (3, true));
    assert_eq!(pager.did, [GET, WRITTEN, UNBIND, OFF, BIND]);
}

#[test]
fn adapter_unbinds_nothing_when_btusb_does_not_have_it() {
    let mut pager = Pager::new();
    pager.bound = false;
    pager.hold("take\n");
    assert!(!pager.did.contains(&UNBIND.to_owned()), "{:?}", pager.did);
    assert!(pager.did.contains(&BIND.to_owned()), "it goes back to btusb all the same");
}

#[test]
fn adapter_is_refused_with_nothing_changed_when_the_host_is_no_pager() {
    for (adapter, no_uci) in [(Ok(None), false), (Ok(Some(DEVICE.to_owned())), true)] {
        let mut pager = Pager::new();
        (pager.adapter, pager.no_uci) = (adapter, no_uci);
        let (said, _) = pager.hold("take\n");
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
        let (said, clean) = pager.hold("take\n");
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
        let record = take(&mut pager, &mut locked, NO_WAITS, false).expect("taken");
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
    let (said, clean) = pager.hold("take\n");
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
    let (said, clean) = pager.hold("take\n");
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
    let interface = Interface::of(DEVICE).expect("a device");
    owner.write(&Record { interface, blue5: None, pineapd: Taken::default() }).expect("written");

    assert!(held(&journal));
    assert!(!abandoned(&journal));
    assert!(!recover(&mut pager, &journal, NO_WAITS));
    let (said, _) = pager.hold("take\n");
    assert_eq!(said, [format!("refused {}", wording::ADAPTER_BUSY)]);
    assert!(pager.did.is_empty(), "{:?}", pager.did);

    drop(owner);
    assert!(abandoned(&journal), "a dead owner holds no lock");
    assert!(!held(&journal), "and would refuse a USB capture for good");
    assert!(recover(&mut pager, &journal, NO_WAITS));
}

#[test]
fn journal_is_not_made_when_nothing_was_ever_taken() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("journal");
    assert!(!abandoned(&path) && !held(&path));
    assert!(!path.exists());
}

#[test]
fn journal_has_no_owner_when_it_is_empty() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("journal");
    let locked = Journal::lock(&path, Duration::ZERO).unwrap().expect("free");
    assert!(!held(&path) && !abandoned(&path), "its owner has changed nothing");
    drop(locked);
    assert!(!held(&path) && !abandoned(&path));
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

#[test]
fn journal_reads_no_record_when_it_is_cut_short() {
    for record in records() {
        let text = record.text();
        for end in 0..text.len() {
            assert_eq!(Record::parse(&text[..end]), None, "{:?}", &text[..end]);
        }
        let other = text.replace("1-1.2", "1-1.2:1.1");
        assert_eq!(Record::parse(&other), None, "no other interface comes out of a journal");
    }
}

/// A record with and without each setting.
fn records() -> Vec<Record> {
    let blue5 = Blue5 { hci: "0".to_owned(), pending: false };
    let mut records = Vec::new();
    for blue5 in [Some(blue5), None] {
        for pineapd in [Taken::of("1".to_owned()), Taken::default()] {
            let interface = Interface::of(DEVICE).expect("a device");
            records.push(Record { interface, blue5: blue5.clone(), pineapd });
        }
    }
    records
}

#[test]
fn journal_reads_the_record_it_holds_when_any_setting_is_in_it() {
    let texts = [
        "device 1-1.2\nhci 0\npending false\ngps 1\nend\n",
        "device 1-1.2\nhci 0\npending false\nend\n",
        "device 1-1.2\ngps 1\nend\n",
        "device 1-1.2\nend\n",
    ];
    for (record, text) in records().into_iter().zip(texts) {
        assert_eq!(record.text(), text);
        assert_eq!(Record::parse(text), Some(record));
    }
    for text in ["device 1-1.2\nmore\nend\n", "device 1-1.2\ngps 1\ngps 1\nend\n"] {
        assert_eq!(Record::parse(text), None, "{text:?}");
    }
}
