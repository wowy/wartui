//! The Settings tab driven through the app's intents: a row applied idle and capturing, the phone's
//! rows saved at once with a device or none, a key and the excluded list saved at once and quietly,
//! the SD card's format, and the form across the device arriving and going.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::watch;
use wartui_app::settings::form::Row;
use wartui_app::settings::testing::PhoneStore;
use wartui_app::settings::{Setting, StoredValue};
use wartui_mobile::wording::settings as words;
use wartui_mobile::{
    App, AppModel, Confirm, DeviceIntent, Intent, KeyName, RowCard, ScanIntent, SettingsIntent,
    Stage, TextLine, Tone,
};
use wartui_proto::link::HostToBridge;

use crate::common::{
    announced_on, deps, deps_kept, excluding, fleet, list_lost, new_list, relayed, relayed_noting,
    until, with_key,
};

/// A WDGWars key, never to be printed.
const KEY: &str = "abc123def456";

/// Past the 10 s a list sent is held, so the model shows the engine's reports.
const HOLD_PAST: Duration = Duration::from_secs(11);

/// [`KEY`] as the model shows it.
const MASKED: &str = "abc••••••456";

fn set_key(key: KeyName, text: &str) -> Intent {
    settings(SettingsIntent::SetKey { key, text: text.to_owned() })
}

fn simulate(nodes: u8) -> Intent {
    Intent::Device(DeviceIntent::Simulate { nodes })
}

fn settings(intent: SettingsIntent) -> Intent {
    Intent::Settings(intent)
}

fn step(row: Row, delta: i8) -> Intent {
    settings(SettingsIntent::Step { row, delta })
}

/// `row`'s card, when it is shown.
fn card(model: &AppModel, row: Row) -> Option<&RowCard> {
    model.settings.rows.iter().find(|card| card.row == row)
}

/// Whether `row` is shown with a value and no lock.
fn open(model: &AppModel, row: Row) -> bool {
    card(model, row).is_some_and(|card| card.lock.is_none() && !card.value.text.is_empty())
}

/// `row`'s value, or empty when it is not shown.
fn value(model: &AppModel, row: Row) -> String {
    card(model, row).map(|card| card.value.text.clone()).unwrap_or_default()
}

fn notice(model: &AppModel) -> &str {
    model.notice.as_ref().map_or("", |notice| notice.line.text.as_str())
}

/// `app` idle over the simulated fleet of three, its pool row open.
async fn idle(app: &App) {
    app.send(simulate(3)).expect("the app takes it");
    until(app, |model| {
        model.stage == Stage::Idle && model.scan.nodes_ok == 3 && open(model, Row::Pool)
    })
    .await;
}

/// An app over the simulated fleet whose settings live in `phone`.
fn app_kept(dir: &Path, phone: &Arc<PhoneStore>) -> App {
    App::start_with_simulator(deps_kept(dir, phone), |nodes| Ok(fleet(nodes)))
}

/// The excluded SSIDs `phone` holds.
fn excluded_in(phone: &Arc<PhoneStore>) -> Vec<String> {
    phone.config().excluded_ssids
}

#[tokio::test(start_paused = true)]
async fn app_applies_pool_when_idle() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = App::start_with_simulator(deps(dir.path(), None), |nodes| Ok(fleet(nodes)));
    idle(&app).await;
    let before = value(&app.model().value, Row::Pool);

    app.send(step(Row::Pool, 1)).expect("the app takes it");
    let staged = until(&app, |model| model.settings.dirty).await.value;
    let wanted = value(&staged, Row::Pool);
    assert_ne!(wanted, before);
    app.send(settings(SettingsIntent::Apply)).expect("the app takes it");

    let applied =
        until(&app, |model| !model.settings.dirty && value(model, Row::Pool) == wanted).await.value;
    assert!(notice(&applied).contains("sent to the device"), "{:?}", applied.notice);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_applies_fan_when_capturing() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = App::start_with_simulator(deps(dir.path(), None), |nodes| Ok(fleet(nodes)));
    idle(&app).await;
    app.send(Intent::Scan(ScanIntent::Start { bluetooth: false, utc_offset_s: 0 }))
        .expect("the app takes it");
    let scanning =
        until(&app, |model| model.stage == Stage::Scanning && open(model, Row::Fan)).await.value;
    let before = value(&scanning, Row::Fan);

    app.send(step(Row::Fan, -1)).expect("the app takes it");
    let staged = until(&app, |model| model.settings.dirty).await.value;
    let wanted = value(&staged, Row::Fan);
    assert_ne!(wanted, before);
    app.send(settings(SettingsIntent::Apply)).expect("the app takes it");

    let applied =
        until(&app, |model| !model.settings.dirty && value(model, Row::Fan) == wanted).await.value;
    assert_eq!(applied.stage, Stage::Scanning);
    assert!(notice(&applied).contains(&format!("fan {wanted}")), "{:?}", applied.notice);
    app.shutdown().await;
}

/// An app over a link a test drops, and what it saved and sent.
struct Droppable {
    app: App,
    phone: Arc<PhoneStore>,
    /// Drops the link at `true`, and restores it at `false`.
    down: watch::Sender<bool>,
    sent: Arc<Mutex<Vec<HostToBridge>>>,
}

impl Droppable {
    /// Idle over the simulated fleet, its settings kept in `dir`.
    async fn idle(dir: &Path) -> Self {
        let phone = PhoneStore::empty();
        let (down, link_down) = watch::channel(false);
        let sent = Arc::<Mutex<Vec<HostToBridge>>>::default();
        let noted = sent.clone();
        let app = App::start_with_simulator(deps_kept(dir, &phone), move |nodes| {
            Ok(relayed_noting(nodes, link_down.clone(), noted.clone()))
        });
        idle(&app).await;
        Self { app, phone, down, sent }
    }

    /// Stage a step of the pool, drop the link, and return the pool staged.
    async fn stage_pool_and_drop(&self) -> String {
        self.app.send(step(Row::Pool, 1)).expect("the app takes it");
        let staged = until(&self.app, |model| model.settings.dirty).await.value;
        self.down.send_replace(true);
        let dropped = until(&self.app, |model| !model.link.up).await.value;
        assert!(dropped.settings.dirty, "a dropped link keeps what is staged");
        value(&staged, Row::Pool)
    }

    /// How many pools the app gave the link.
    fn pools_sent(&self) -> usize {
        let sent = self.sent.lock().expect("the commands sent");
        sent.iter().filter(|command| matches!(command, HostToBridge::SetPool { .. })).count()
    }
}

#[tokio::test(start_paused = true)]
async fn app_applies_nothing_and_keeps_pool_staged_when_link_is_down() {
    for capturing in [false, true] {
        let dir = tempfile::tempdir().expect("temp dir");
        let held = Droppable::idle(dir.path()).await;
        if capturing {
            held.app
                .send(Intent::Scan(ScanIntent::Start { bluetooth: false, utc_offset_s: 0 }))
                .expect("the app takes it");
            until(&held.app, |model| model.stage == Stage::Scanning && open(model, Row::Pool))
                .await;
        }
        let wanted = held.stage_pool_and_drop().await;
        let written = held.phone.writes();

        held.app.send(settings(SettingsIntent::Apply)).expect("the app takes it");

        let refused = until(&held.app, |model| model.notice.is_some()).await.value;
        assert_eq!(
            refused.notice.as_ref().map(|said| &said.line),
            Some(&warning(words::NOT_APPLIED))
        );
        assert!(refused.settings.dirty, "it stays staged");
        assert_eq!(value(&refused, Row::Pool), wanted);
        assert_eq!(held.phone.writes(), written, "nothing saved");
        // Nothing waited for the link either.
        held.down.send_replace(false);
        until(&held.app, |model| model.link.up).await;
        tokio::time::sleep(HOLD_PAST).await;
        let back = held.app.model().value;
        assert!(back.settings.dirty, "the link's return keeps it staged");
        assert_eq!(value(&back, Row::Pool), wanted);
        assert_eq!(held.pools_sent(), 0);
        held.app.shutdown().await;
    }
}

#[tokio::test(start_paused = true)]
async fn app_applies_staged_pool_when_link_is_back() {
    let dir = tempfile::tempdir().expect("temp dir");
    let held = Droppable::idle(dir.path()).await;
    let wanted = held.stage_pool_and_drop().await;
    held.app.send(settings(SettingsIntent::Apply)).expect("the app takes it");
    until(&held.app, |model| notice(model) == words::NOT_APPLIED).await;
    held.down.send_replace(false);
    until(&held.app, |model| model.link.up).await;

    held.app.send(settings(SettingsIntent::Apply)).expect("the app takes it");

    let applied = until(&held.app, |model| !model.settings.dirty).await.value;
    assert!(notice(&applied).contains("sent to the device"), "{:?}", applied.notice);
    // Past the hold, the row shows what the device reports.
    tokio::time::sleep(HOLD_PAST).await;
    assert_eq!(value(&held.app.model().value, Row::Pool), wanted, "the device holds it");
    assert_eq!(held.pools_sent(), 1);
    held.app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_discards_staged_pool_when_link_is_down() {
    let dir = tempfile::tempdir().expect("temp dir");
    let held = Droppable::idle(dir.path()).await;
    let before = value(&held.app.model().value, Row::Pool);
    let wanted = held.stage_pool_and_drop().await;
    assert_ne!(wanted, before);

    held.app.send(settings(SettingsIntent::Discard)).expect("the app takes it");

    let discarded = until(&held.app, |model| !model.settings.dirty).await.value;
    assert!(!discarded.link.up);
    held.down.send_replace(false);
    let back = until(&held.app, |model| model.link.up && open(model, Row::Pool)).await.value;
    assert_eq!(value(&back, Row::Pool), before);
    assert!(!back.settings.dirty);
    assert_eq!(held.pools_sent(), 0);
    held.app.shutdown().await;
}

/// Whether `phone` holds wait for gps off.
fn waits_off_in(phone: &Arc<PhoneStore>) -> bool {
    phone.config().gps.wait_for_fix == Some(false)
}

#[tokio::test(start_paused = true)]
async fn app_saves_wait_for_fix_at_once_when_flipped_with_no_device() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = PhoneStore::empty();
    let app = app_kept(dir.path(), &phone);
    let first = app.model().value;
    assert_eq!(value(&first, Row::WaitForFix), "on", "absent means wait");

    app.send(step(Row::WaitForFix, 1)).expect("the app takes it");

    let saved = until(&app, |model| model.notice.is_some()).await.value;
    assert_eq!(notice(&saved), "gps wait from the next scan");
    assert!(!saved.settings.dirty, "a phone row is never staged");
    assert_eq!(value(&saved, Row::WaitForFix), "off");
    assert!(waits_off_in(&phone));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_saves_wait_for_fix_at_once_and_keeps_pool_staged_when_flipped_while_idle() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = PhoneStore::empty();
    let app = app_kept(dir.path(), &phone);
    idle(&app).await;
    let before = value(&app.model().value, Row::Pool);
    app.send(step(Row::Pool, 1)).expect("the app takes it");

    app.send(step(Row::WaitForFix, 1)).expect("the app takes it");

    let saved = until(&app, |model| model.notice.is_some()).await.value;
    assert_eq!(notice(&saved), "gps wait from the next scan", "nothing went to the device");
    assert_eq!(value(&saved, Row::WaitForFix), "off");
    assert!(waits_off_in(&phone));
    assert!(saved.settings.dirty, "the pool stays staged");
    assert_ne!(value(&saved, Row::Pool), before);
    // Only the pool makes the tab dirty.
    app.send(step(Row::Pool, -1)).expect("the app takes it");
    let back = until(&app, |model| !model.settings.dirty).await.value;
    assert_eq!(value(&back, Row::WaitForFix), "off");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_saves_key_to_secret_store_quietly_when_set() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = PhoneStore::empty();
    let app = app_kept(dir.path(), &phone);

    app.send(set_key(KeyName::Wdgwars, KEY)).expect("the app takes it");

    let saved = until(&app, |model| model.settings.keys.wdgwars.is_some()).await.value;
    assert_eq!(saved.settings.keys.wdgwars.as_deref(), Some(MASKED));
    assert_eq!(saved.notice, None, "the masked key is the confirmation");
    assert!(!saved.settings.dirty, "nothing staged");
    assert_eq!(phone.secret(Setting::WdgwarsKey).as_deref(), Some(KEY), "the keychain holds it");
    assert_eq!(phone.writes(), [["api-keys.wdgwars"]], "and nothing else was written");
    let printed = format!("{saved:?}");
    assert!(!printed.contains(KEY) && !printed.contains(MASKED), "{printed}");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_clears_key_quietly_when_set_empty() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = with_key(KEY);
    let app = app_kept(dir.path(), &phone);
    assert_eq!(app.model().value.settings.keys.wdgwars.as_deref(), Some(MASKED));

    app.send(set_key(KeyName::Wdgwars, "")).expect("the app takes it");

    let cleared = until(&app, |model| model.settings.keys.wdgwars.is_none()).await.value;
    assert_eq!(cleared.notice, None);
    assert_eq!(phone.secret(Setting::WdgwarsKey), None, "the keychain lets it go");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_warns_and_keeps_keys_when_key_save_fails() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = with_key(KEY);
    phone.fail_secrets(true);
    let app = app_kept(dir.path(), &phone);

    app.send(set_key(KeyName::Wdgwars, "newkey000111")).expect("the app takes it");

    let refused = until(&app, |model| model.notice.is_some()).await.value;
    assert_eq!(notice(&refused), "WDGWars key not saved");
    assert_eq!(refused.settings.keys.wdgwars.as_deref(), Some(MASKED), "as it was");
    assert!(!refused.settings.dirty);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_says_nothing_when_key_is_set_to_its_saved_text() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = with_key(KEY);
    let app = app_kept(dir.path(), &phone);

    app.send(set_key(KeyName::Wdgwars, KEY)).expect("the app takes it");
    // Taken after the key, so the key's turn has passed once the row's notice shows.
    app.send(step(Row::WaitForFix, 1)).expect("the app takes it");

    let model = until(&app, |model| model.notice.is_some()).await.value;
    assert_eq!(notice(&model), "gps wait from the next scan", "the key said nothing");
    assert_eq!(model.settings.keys.wdgwars.as_deref(), Some(MASKED));
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_keeps_device_row_staged_when_key_is_set() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = PhoneStore::empty();
    let app = app_kept(dir.path(), &phone);
    idle(&app).await;
    let before = value(&app.model().value, Row::Pool);
    app.send(step(Row::Pool, 1)).expect("the app takes it");

    app.send(set_key(KeyName::WigleToken, "exampletoken789")).expect("the app takes it");

    let saved = until(&app, |model| model.settings.keys.wigle_token.is_some()).await.value;
    assert!(saved.settings.dirty, "the pool stays staged");
    assert_ne!(value(&saved, Row::Pool), before);
    // Only the row makes the tab dirty.
    app.send(step(Row::Pool, -1)).expect("the app takes it");
    let back = until(&app, |model| !model.settings.dirty).await.value;
    assert_eq!(value(&back, Row::Pool), before);
    assert!(back.settings.keys.wigle_token.is_some());
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_formats_sd_only_when_ticket_matches() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = App::start_with_simulator(deps(dir.path(), None), |nodes| Ok(fleet(nodes)));
    idle(&app).await;
    until(&app, |model| model.settings.can_format_sd).await;

    app.send(settings(SettingsIntent::FormatSd)).expect("the app takes it");
    let asked = until(&app, |model| model.settings.sd_format.is_some()).await.value;
    let confirm = asked.settings.sd_format.expect("a confirm");
    assert!(confirm.line.text.starts_with("erase everything on the "), "{:?}", confirm.line);

    let stale = SettingsIntent::ConfirmFormatSd { ticket: confirm.ticket + 1 };
    app.send(settings(stale)).expect("the app takes it");
    let refused = until(&app, |model| model.notice.is_some()).await.value;
    assert_eq!(notice(&refused), words::FORMAT_STALE);
    assert_eq!(refused.settings.sd_format, Some(confirm.clone()), "the confirm stays");

    let yes = SettingsIntent::ConfirmFormatSd { ticket: confirm.ticket };
    app.send(settings(yes)).expect("the app takes it");
    let formatted = until(&app, |model| notice(model) == "SD card formatted").await.value;
    assert_eq!(formatted.settings.sd_format, None);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_sends_no_format_when_link_is_down_at_the_yes() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (down, link_down) = watch::channel(false);
    let app = App::start_with_simulator(deps(dir.path(), None), move |nodes| {
        Ok(relayed(nodes, link_down.clone()))
    });
    idle(&app).await;
    until(&app, |model| model.settings.can_format_sd).await;
    app.send(settings(SettingsIntent::FormatSd)).expect("the app takes it");
    let asked = until(&app, |model| model.settings.sd_format.is_some()).await.value;
    let ticket = asked.settings.sd_format.expect("a confirm").ticket;

    down.send_replace(true);
    let dropped = until(&app, |model| !model.link.up).await.value;
    assert!(!dropped.settings.can_format_sd);
    app.send(settings(SettingsIntent::ConfirmFormatSd { ticket })).expect("the app takes it");

    let refused = until(&app, |model| notice(model) == words::SD_NOT_CONNECTED).await.value;
    assert_eq!(refused.settings.sd_format, None);
    // Back up, the card is as it was: nothing was sent.
    down.send_replace(false);
    let back = until(&app, |model| model.link.up && model.settings.sd.is_some()).await.value;
    let sd = back.settings.sd.map(|sd| sd.text).unwrap_or_default();
    assert!(sd.ends_with("not FAT32"), "{sd}");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_drops_format_confirm_when_bridge_is_lost() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = App::start_with_simulator(deps(dir.path(), None), |nodes| Ok(fleet(nodes)));
    idle(&app).await;
    until(&app, |model| model.settings.can_format_sd).await;
    app.send(settings(SettingsIntent::FormatSd)).expect("the app takes it");
    let asked = until(&app, |model| model.settings.sd_format.is_some()).await.value;
    let ticket = asked.settings.sd_format.expect("a confirm").ticket;

    app.send(Intent::Device(DeviceIntent::Disconnect)).expect("the app takes it");
    let gone =
        until(&app, |model| model.stage == Stage::NoBridge && model.notice.is_some()).await.value;
    assert_eq!(notice(&gone), "SD card not formatted: the device disconnected");
    assert_eq!(gone.settings.sd_format, None);

    // Connected again, the old ticket formats nothing.
    idle(&app).await;
    app.send(settings(SettingsIntent::ConfirmFormatSd { ticket })).expect("the app takes it");
    let refused = until(&app, |model| notice(model) == words::FORMAT_STALE).await.value;
    assert_eq!(refused.settings.sd_format, None);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_saves_excluded_ssids_quietly_when_no_bridge_is_connected() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = PhoneStore::empty();
    let app = app_kept(dir.path(), &phone);

    app.send(settings(SettingsIntent::AddExcluded("HomeNet".to_owned())))
        .expect("the app takes it");

    let saved = until(&app, |model| model.settings.excluded == ["HomeNet"]).await.value;
    assert_eq!(saved.notice, None, "the list shown is the confirmation");
    assert!(!saved.settings.dirty, "the list is never staged");
    assert_eq!(excluded_in(&phone), ["HomeNet"]);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_saves_excluded_ssids_quietly_when_one_is_removed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = excluding(&["HomeNet", "Cafe"]);
    let app = app_kept(dir.path(), &phone);

    let remove = SettingsIntent::RemoveExcluded("HomeNet".to_owned());
    app.send(settings(remove)).expect("the app takes it");

    let saved = until(&app, |model| model.settings.excluded == ["Cafe"]).await.value;
    assert_eq!(saved.notice, None);
    assert!(!saved.settings.dirty);
    assert_eq!(excluded_in(&phone), ["Cafe"]);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_warns_and_keeps_excluded_ssids_when_save_fails() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = excluding(&["HomeNet"]);
    phone.fail_values(true);
    let app = app_kept(dir.path(), &phone);

    app.send(settings(SettingsIntent::AddExcluded("Cafe".to_owned()))).expect("the app takes it");

    let refused = until(&app, |model| model.notice.is_some()).await.value;
    assert_eq!(notice(&refused), "excluded ssids not saved");
    assert_eq!(refused.settings.excluded, ["HomeNet"], "as it was");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_saves_excluded_ssids_in_engine_and_file_quietly_when_idle() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = PhoneStore::empty();
    let app = app_kept(dir.path(), &phone);
    idle(&app).await;

    app.send(settings(SettingsIntent::AddExcluded("HomeNet".to_owned())))
        .expect("the app takes it");

    let saved = until(&app, |model| model.settings.excluded == ["HomeNet"]).await.value;
    assert_eq!(saved.notice, None, "the list shown is the confirmation");
    assert!(!saved.settings.dirty, "the list is never staged");
    assert_eq!(excluded_in(&phone), ["HomeNet"]);
    // The engine's reports show it once the hold has passed.
    tokio::time::sleep(HOLD_PAST).await;
    assert_eq!(app.model().value.settings.excluded, ["HomeNet"], "the engine holds it");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_puts_excluded_ssids_in_engine_when_added_while_connecting() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = PhoneStore::empty();
    let (go, held) = watch::channel(false);
    let app = App::start_with_simulator(deps_kept(dir.path(), &phone), move |nodes| {
        Ok(announced_on(nodes, held.clone()))
    });
    app.send(simulate(3)).expect("the app takes it");
    until(&app, |model| model.stage == Stage::Connecting).await;

    app.send(settings(SettingsIntent::AddExcluded("HomeNet".to_owned())))
        .expect("the app takes it");
    let saved = until(&app, |model| model.settings.excluded == ["HomeNet"]).await.value;
    assert_eq!(saved.stage, Stage::Connecting, "taken before the device announced itself");
    assert_eq!(saved.notice, None);
    assert_eq!(excluded_in(&phone), ["HomeNet"]);

    go.send_replace(true);

    // The watch's engine starts from the saved list, and the device's rows seed from its view.
    let arrived = until(&app, |model| model.stage == Stage::Idle && open(model, Row::Pool)).await;
    assert_eq!(arrived.value.settings.excluded, ["HomeNet"], "the engine holds it");
    tokio::time::sleep(HOLD_PAST).await;
    assert_eq!(app.model().value.settings.excluded, ["HomeNet"], "and keeps it");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_keeps_excluded_ssids_when_a_row_is_applied_while_idle() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = excluding(&["HomeNet"]);
    let app = app_kept(dir.path(), &phone);
    idle(&app).await;
    let shown = until(&app, |model| model.settings.excluded == ["HomeNet"]).await.value;
    assert!(!shown.settings.dirty);

    app.send(step(Row::Pool, 1)).expect("the app takes it");
    app.send(settings(SettingsIntent::Apply)).expect("the app takes it");

    let applied = until(&app, |model| notice(model).ends_with("; saved")).await.value;
    assert_eq!(applied.settings.excluded, ["HomeNet"]);
    assert_eq!(excluded_in(&phone), ["HomeNet"]);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_keeps_excluded_ssids_when_applied_with_no_bridge() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = excluding(&["HomeNet"]);
    let app = app_kept(dir.path(), &phone);
    assert_eq!(app.model().value.settings.excluded, ["HomeNet"]);

    app.send(settings(SettingsIntent::Apply)).expect("the app takes it");

    let saved = until(&app, |model| model.notice.is_some()).await.value;
    assert_eq!(notice(&saved), "settings saved");
    assert_eq!(saved.settings.excluded, ["HomeNet"]);
    assert_eq!(excluded_in(&phone), ["HomeNet"]);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_drops_staged_bridge_rows_when_bridge_is_lost() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = PhoneStore::empty();
    let app = app_kept(dir.path(), &phone);
    idle(&app).await;
    app.send(step(Row::Pool, 1)).expect("the app takes it");
    app.send(set_key(KeyName::WigleName, "AIDexamplename")).expect("the app takes it");
    until(&app, |model| model.settings.dirty && model.settings.keys.wigle_name.is_some()).await;

    app.send(Intent::Device(DeviceIntent::Disconnect)).expect("the app takes it");

    let dropped = "wartui discarded the unsaved device settings: the device disconnected";
    let gone =
        until(&app, |model| model.stage == Stage::NoBridge && notice(model) == dropped).await.value;
    let pool = card(&gone, Row::Pool).expect("the pool row");
    assert_eq!(pool.lock.as_ref().map(|lock| lock.text.as_str()), Some("no device"));
    let name = gone.settings.keys.wigle_name.as_deref();
    assert_eq!(name, Some("AID••••••ame"), "a saved key stays");
    assert!(!gone.settings.dirty);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_keeps_saved_key_when_bridge_connects() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = PhoneStore::empty();
    let app = app_kept(dir.path(), &phone);
    app.send(set_key(KeyName::Wdgwars, KEY)).expect("the app takes it");
    until(&app, |model| model.settings.keys.wdgwars.is_some()).await;

    idle(&app).await;

    let model = app.model().value;
    assert_eq!(model.settings.keys.wdgwars.as_deref(), Some(MASKED));
    assert!(!model.settings.dirty);
    assert!(open(&model, Row::Pool), "the device's rows follow it");
    assert!(!notice(&model).contains("dropped"), "no device row was staged");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_discards_edits_when_asked() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = PhoneStore::empty();
    let app = app_kept(dir.path(), &phone);
    idle(&app).await;
    let before = value(&app.model().value, Row::Pool);
    app.send(step(Row::Pool, 1)).expect("the app takes it");
    app.send(set_key(KeyName::Wdgwars, KEY)).expect("the app takes it");
    app.send(settings(SettingsIntent::AddExcluded("HomeNet".to_owned())))
        .expect("the app takes it");
    until(&app, |model| model.settings.excluded == ["HomeNet"]).await;

    app.send(settings(SettingsIntent::Discard)).expect("the app takes it");

    let discarded = until(&app, |model| !model.settings.dirty).await.value;
    assert_eq!(value(&discarded, Row::Pool), before);
    let wdgwars = discarded.settings.keys.wdgwars.as_deref();
    assert_eq!(wdgwars, Some(MASKED), "a saved key is not staged");
    assert_eq!(discarded.settings.excluded, ["HomeNet"], "nor is the list");
    app.shutdown().await;
}

fn warning(text: &str) -> TextLine {
    TextLine::new(text, Tone::Warning)
}

/// Ask for a new excluded list and wait for its confirm.
async fn ask_new_list(app: &App) -> Confirm {
    app.send(settings(SettingsIntent::StartNewExcluded)).expect("the app takes it");
    let asked = until(app, |model| model.settings.new_excluded.is_some()).await.value;
    asked.settings.new_excluded.expect("a confirm")
}

#[tokio::test(start_paused = true)]
async fn app_names_each_fault_when_stored_settings_could_not_be_used() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = with_key(KEY);
    phone.set(Setting::GpsWaitForFix, StoredValue::Text("off".to_owned()));
    phone.set(Setting::DeviceMac, StoredValue::Text("not a mac".to_owned()));
    phone.set(Setting::DeviceSerial, StoredValue::Flag(true));
    let listed = ["HomeNet", "", "HomeNet"].map(str::to_owned).to_vec();
    phone.set(Setting::ExcludedSsids, StoredValue::Texts(listed));
    phone.refuse(Setting::WdgwarsKey);
    let app = app_kept(dir.path(), &phone);

    let model = app.model().value;

    let mut faults: Vec<&str> =
        model.settings.faults.iter().map(|line| line.text.as_str()).collect();
    faults.sort_unstable();
    assert_eq!(
        faults,
        [
            "2 excluded ssids could not be used and were removed: check the list",
            "WDGWars key could not be read: set it again",
            "the remembered device could not be read: connect to it again",
            "wait for gps could not be read: back to on",
        ]
    );
    assert_eq!(model.settings.excluded, ["HomeNet"], "the rest of the list holds");
    assert_eq!(model.settings.excluded_lock, None);
    assert_eq!(value(&model, Row::WaitForFix), "on");

    // Setting the key ends its line alone.
    app.send(set_key(KeyName::Wdgwars, KEY)).expect("the app takes it");
    let set = until(&app, |model| model.settings.faults.len() == 3).await.value;
    assert!(set.settings.faults.iter().all(|line| !line.text.contains("key")), "{set:?}");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_refuses_start_when_excluded_list_is_unreadable() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = app_kept(dir.path(), &list_lost());
    let lost = warning("the excluded ssids could not be read: start a new list in Settings");
    let locks = |model: &AppModel| {
        let lock = &model.scan.start_lock;
        (lock.wifi.clone(), lock.wifi_bluetooth.clone())
    };
    let shown = app.model().value;
    assert_eq!(locks(&shown), (Some(lost.clone()), Some(lost.clone())), "with no device");
    let named = warning("excluded ssids could not be read: start a new list to scan again");
    assert_eq!(shown.settings.faults, [named]);

    idle(&app).await;
    for bluetooth in [false, true] {
        assert_eq!(locks(&app.model().value), (Some(lost.clone()), Some(lost.clone())));
        app.send(Intent::Scan(ScanIntent::Start { bluetooth, utc_offset_s: 0 }))
            .expect("the app takes it");
        let refused = until(&app, |model| model.notice.is_some()).await.value;
        assert_eq!((refused.stage, notice(&refused)), (Stage::Idle, lost.text.as_str()));
        until(&app, |model| model.notice.is_none()).await;
    }

    let new = new_list(&app).await;
    assert_eq!(locks(&new), (None, None), "in the same model as the new list");
    assert_eq!(new.settings.faults, []);
    assert_eq!(new.notice, None, "the page is the confirmation");
    app.send(Intent::Scan(ScanIntent::Start { bluetooth: false, utc_offset_s: 0 }))
        .expect("the app takes it");
    until(&app, |model| model.stage == Stage::Scanning).await;
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_changes_no_excluded_ssid_when_list_is_unreadable() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = list_lost();
    let app = app_kept(dir.path(), &phone);
    let lock = warning("the excluded ssids could not be read: start a new list to change them");
    assert_eq!(app.model().value.settings.excluded_lock, Some(lock.clone()));

    for edit in [
        SettingsIntent::AddExcluded("Cafe".to_owned()),
        SettingsIntent::RemoveExcluded("HomeNet".to_owned()),
    ] {
        app.send(settings(edit)).expect("the app takes it");
        let refused = until(&app, |model| model.notice.is_some()).await.value;
        assert_eq!(refused.notice.map(|notice| notice.line), Some(lock.clone()));
        assert_eq!(refused.settings.excluded, Vec::<String>::new());
        until(&app, |model| model.notice.is_none()).await;
    }
    assert!(phone.writes().is_empty());

    // The other settings and the keys still save.
    app.send(step(Row::WaitForFix, 1)).expect("the app takes it");
    app.send(set_key(KeyName::Wdgwars, KEY)).expect("the app takes it");
    until(&app, |model| model.settings.keys.wdgwars.is_some()).await;
    app.send(settings(SettingsIntent::Apply)).expect("the app takes it");
    until(&app, |model| notice(model) == "settings saved").await;
    assert_eq!(phone.writes(), [["gps.wait-for-fix"], ["api-keys.wdgwars"]]);
    phone.refuse_none();
    assert_eq!(excluded_in(&phone), ["HomeNet"], "left as it was");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_starts_new_excluded_list_only_when_ticket_matches() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = list_lost();
    let app = app_kept(dir.path(), &phone);
    let asked = ask_new_list(&app).await;
    let given_up = "the networks you excluded before will be recorded until you add them again";
    assert_eq!(asked.line, warning(given_up));

    let stale = SettingsIntent::ConfirmNewExcluded { ticket: asked.ticket + 1 };
    app.send(settings(stale)).expect("the app takes it");
    // Taken after it, so the stale yes has had its turn once this shows.
    app.send(step(Row::WaitForFix, 1)).expect("the app takes it");
    let kept = until(&app, |model| model.notice.is_some()).await.value;
    assert_eq!(notice(&kept), "gps wait from the next scan", "the stale yes said nothing");
    assert_eq!(kept.settings.new_excluded, Some(asked), "the confirm stays");
    assert!(kept.settings.excluded_lock.is_some());

    app.send(settings(SettingsIntent::CancelNewExcluded)).expect("the app takes it");
    let canceled = until(&app, |model| model.settings.new_excluded.is_none()).await.value;
    assert!(canceled.settings.excluded_lock.is_some(), "nothing was started");
    assert_eq!(phone.writes(), [["gps.wait-for-fix"]]);

    new_list(&app).await;
    phone.refuse_none();
    assert_eq!(excluded_in(&phone), Vec::<String>::new());
    app.send(settings(SettingsIntent::AddExcluded("Cafe".to_owned()))).expect("the app takes it");
    until(&app, |model| model.settings.excluded == ["Cafe"]).await;
    // Readable now, so there is nothing to ask.
    app.send(settings(SettingsIntent::StartNewExcluded)).expect("the app takes it");
    app.send(step(Row::WaitForFix, 1)).expect("the app takes it");
    let model = until(&app, |model| value(model, Row::WaitForFix) == "on").await.value;
    assert_eq!(model.settings.new_excluded, None);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_keeps_excluded_list_locked_when_new_one_is_not_saved() {
    let dir = tempfile::tempdir().expect("temp dir");
    let phone = list_lost();
    phone.fail_values(true);
    let app = app_kept(dir.path(), &phone);
    let ticket = ask_new_list(&app).await.ticket;

    app.send(settings(SettingsIntent::ConfirmNewExcluded { ticket })).expect("the app takes it");

    let failed = until(&app, |model| model.notice.is_some()).await.value;
    assert_eq!(
        failed.notice.map(|notice| notice.line),
        Some(warning(words::NEW_EXCLUDED_NOT_SAVED))
    );
    assert_eq!(failed.settings.new_excluded, None);
    assert!(failed.settings.excluded_lock.is_some());
    assert!(failed.scan.start_lock.wifi.is_some());
    // Asked again once the store takes it.
    phone.fail_values(false);
    new_list(&app).await;
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_keeps_new_excluded_confirm_when_device_arrives_and_goes() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = app_kept(dir.path(), &list_lost());
    let asked = ask_new_list(&app).await;

    idle(&app).await;
    assert_eq!(app.model().value.settings.new_excluded, Some(asked.clone()));
    app.send(Intent::Device(DeviceIntent::Disconnect)).expect("the app takes it");
    let gone = until(&app, |model| model.stage == Stage::NoBridge).await.value;
    assert_eq!(gone.settings.new_excluded, Some(asked.clone()));

    let yes = SettingsIntent::ConfirmNewExcluded { ticket: asked.ticket };
    app.send(settings(yes)).expect("the app takes it");
    until(&app, |model| model.settings.excluded_lock.is_none()).await;
    app.shutdown().await;
}
