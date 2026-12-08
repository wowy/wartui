//! The Settings tab driven through the app's intents: a row applied idle and capturing, the phone's
//! rows and keys saved with no device, the SD card's format, and the form across the device
//! arriving and going.

use std::path::Path;
use std::sync::Arc;

use tokio::sync::watch;
use wartui_app::settings::form::Row;
use wartui_app::settings::parse;
use wartui_mobile::wording::settings as words;
use wartui_mobile::{
    App, AppModel, DeviceIntent, Intent, KeyName, KeyState, RowCard, ScanIntent, SettingsIntent,
    Stage,
};

use crate::common::{Kept, deps, deps_kept, fleet, relayed, until};

/// A WDGWars key, never to be printed.
const KEY: &str = "abc123def456";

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
    model.notice.as_ref().map_or("", |notice| notice.text.as_str())
}

/// `app` idle over the simulated fleet of three, its pool row open.
async fn idle(app: &App) {
    app.send(simulate(3)).expect("the app takes it");
    until(app, |model| {
        model.stage == Stage::Idle && model.scan.nodes_ok == 3 && open(model, Row::Pool)
    })
    .await;
}

/// An app over the simulated fleet whose settings live in `file` and `keychain`.
fn app_kept(dir: &Path, file: &Arc<Kept>, keychain: &Arc<Kept>) -> App {
    App::start_with_simulator(deps_kept(dir, file, keychain), |nodes| Ok(fleet(nodes)))
}

/// The excluded SSIDs `file` holds.
fn excluded_in(file: &Kept) -> Vec<String> {
    parse(&file.text().unwrap_or_default()).expect("valid settings").excluded_ssids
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

#[tokio::test(start_paused = true)]
async fn app_saves_phone_rows_when_no_bridge_is_connected() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (file, keychain) = (Kept::holding(""), Kept::holding(""));
    let app = app_kept(dir.path(), &file, &keychain);
    let first = app.model().value;
    assert_eq!(value(&first, Row::WaitForFix), "on", "absent means wait");

    app.send(step(Row::WaitForFix, 1)).expect("the app takes it");
    app.send(settings(SettingsIntent::Apply)).expect("the app takes it");

    let saved = until(&app, |model| model.notice.is_some()).await.value;
    assert_eq!(notice(&saved), "settings saved to wartui.toml");
    assert!(!saved.settings.dirty);
    assert_eq!(value(&saved, Row::WaitForFix), "off");
    let text = file.text().unwrap_or_default();
    assert_eq!(parse(&text).expect("valid settings").gps.wait_for_fix, Some(false), "{text}");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_saves_key_to_secret_store_when_applied() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (file, keychain) = (Kept::holding(""), Kept::holding(""));
    let app = app_kept(dir.path(), &file, &keychain);

    let key = SettingsIntent::SetKey { key: KeyName::Wdgwars, text: KEY.to_owned() };
    app.send(settings(key)).expect("the app takes it");
    let staged = until(&app, |model| model.settings.dirty).await.value;
    assert_eq!(staged.settings.keys.wdgwars, KeyState::Changed);
    app.send(settings(SettingsIntent::Apply)).expect("the app takes it");

    let saved = until(&app, |model| model.settings.keys.wdgwars == KeyState::Set).await.value;
    assert!(!saved.settings.dirty);
    assert!(keychain.text().unwrap_or_default().contains(KEY), "the keychain holds it");
    assert!(!file.text().unwrap_or_default().contains(KEY), "the file does not");
    assert!(!format!("{saved:?}").contains(KEY), "the model never carries it");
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
    assert!(confirm.line.text.starts_with("everything on the "), "{:?}", confirm.line);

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
async fn app_keeps_excluded_ssids_when_a_row_is_applied_while_idle() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (file, keychain) = (Kept::holding("excluded-ssids = [\"HomeNet\"]\n"), Kept::holding(""));
    let app = app_kept(dir.path(), &file, &keychain);
    idle(&app).await;
    let shown = until(&app, |model| model.settings.excluded == ["HomeNet"]).await.value;
    assert!(!shown.settings.dirty);

    app.send(step(Row::Pool, 1)).expect("the app takes it");
    app.send(settings(SettingsIntent::Apply)).expect("the app takes it");

    let applied = until(&app, |model| notice(model).contains("saved to")).await.value;
    assert_eq!(applied.settings.excluded, ["HomeNet"]);
    assert_eq!(excluded_in(&file), ["HomeNet"]);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_keeps_excluded_ssids_when_applied_with_no_bridge() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (file, keychain) = (Kept::holding("excluded-ssids = [\"HomeNet\"]\n"), Kept::holding(""));
    let app = app_kept(dir.path(), &file, &keychain);
    assert_eq!(app.model().value.settings.excluded, ["HomeNet"]);

    app.send(step(Row::WaitForFix, 1)).expect("the app takes it");
    app.send(settings(SettingsIntent::Apply)).expect("the app takes it");

    let saved = until(&app, |model| model.notice.is_some()).await.value;
    assert_eq!(notice(&saved), "settings saved to wartui.toml");
    assert_eq!(saved.settings.excluded, ["HomeNet"]);
    assert_eq!(excluded_in(&file), ["HomeNet"]);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_drops_staged_bridge_rows_when_bridge_is_lost() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = App::start_with_simulator(deps(dir.path(), None), |nodes| Ok(fleet(nodes)));
    idle(&app).await;
    app.send(step(Row::Pool, 1)).expect("the app takes it");
    let key = SettingsIntent::SetKey { key: KeyName::WigleName, text: "AIDexamplename".to_owned() };
    app.send(settings(key)).expect("the app takes it");
    until(&app, |model| model.settings.dirty).await;

    app.send(Intent::Device(DeviceIntent::Disconnect)).expect("the app takes it");

    let gone =
        until(&app, |model| model.stage == Stage::NoBridge && model.notice.is_some()).await.value;
    assert_eq!(notice(&gone), "staged device settings dropped: the device disconnected");
    let pool = card(&gone, Row::Pool).expect("the pool row");
    assert_eq!(pool.lock.as_ref().map(|lock| lock.text.as_str()), Some("no device"));
    assert_eq!(gone.settings.keys.wigle_name, KeyState::Changed, "the phone's side stays");
    assert!(gone.settings.dirty);
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_keeps_staged_key_when_bridge_connects() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = App::start_with_simulator(deps(dir.path(), None), |nodes| Ok(fleet(nodes)));
    let key = SettingsIntent::SetKey { key: KeyName::Wdgwars, text: KEY.to_owned() };
    app.send(settings(key)).expect("the app takes it");
    until(&app, |model| model.settings.keys.wdgwars == KeyState::Changed).await;

    idle(&app).await;

    let model = app.model().value;
    assert_eq!(model.settings.keys.wdgwars, KeyState::Changed);
    assert!(model.settings.dirty);
    assert!(open(&model, Row::Pool), "the device's rows follow it");
    assert_eq!(model.notice, None, "no device row was staged");
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn app_discards_edits_when_asked() {
    let dir = tempfile::tempdir().expect("temp dir");
    let app = App::start_with_simulator(deps(dir.path(), None), |nodes| Ok(fleet(nodes)));
    idle(&app).await;
    let before = value(&app.model().value, Row::Pool);
    app.send(step(Row::Pool, 1)).expect("the app takes it");
    let key = SettingsIntent::SetKey { key: KeyName::Wdgwars, text: KEY.to_owned() };
    app.send(settings(key)).expect("the app takes it");
    app.send(settings(SettingsIntent::AddExcluded("HomeNet".to_owned())))
        .expect("the app takes it");
    until(&app, |model| model.settings.excluded == ["HomeNet"]).await;

    app.send(settings(SettingsIntent::Discard)).expect("the app takes it");

    let discarded = until(&app, |model| !model.settings.dirty).await.value;
    assert_eq!(value(&discarded, Row::Pool), before);
    assert_eq!(discarded.settings.keys.wdgwars, KeyState::NotSet);
    assert!(discarded.settings.excluded.is_empty());
    app.shutdown().await;
}
