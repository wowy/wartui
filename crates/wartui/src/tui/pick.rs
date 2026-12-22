//! The scan pop-up: the operator picks a capture's scan type before anything starts.
//!
//! **The pick comes before the link opens and before the capture file exists.** The scan type
//! holds for the run (`SessionConfig::bluetooth`), so it is plain configuration rather than a
//! command the engine orders against the device's reports. Quitting here leaves nothing behind:
//! no link was opened, nothing was sent to the device and no capture file was created. `--scan`
//! skips the pop-up.
//!
//! **Behind it is the fleet view an engine draws before its first report**, so the header and the
//! big unique counts stand where the capture will put them. That engine has the run's position
//! chain and link, so the header's position reads as the capture's will. Its Bluetooth count shows
//! while the cursor is on the type that scans Bluetooth, as that capture's will. Nothing reads its
//! commands.
//!
//! The cursor starts on Wi-Fi alone, the default of the Pager's Home and of `wartui scan start`,
//! and the choice is not saved: Bluetooth costs the fleet a node, so each capture asks again.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};
use ratatui::backend::Backend;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::{Frame, Terminal};
use tokio::sync::mpsc;
use wartui_app::session::Controls;
use wartui_app::settings::Settings;
use wartui_core::engine::{EngineConfig, FleetEngine, Snapshot, StoreStats};
use wartui_core::runtime::now;
use wartui_desktop::Terminate;

use super::confirm::draw_confirm_modal;
use super::input::{Input, quits};
use super::ui::Ui;

/// The pop-up's title.
const TITLE: &str = " scan ";

/// What the operator picked at the pop-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Picked {
    /// Start the capture: with Bluetooth too when `true`, else Wi-Fi alone.
    Scan(bool),
    /// Quit before anything started.
    Quit,
}

/// The pop-up's state: which scan type the cursor is on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Pick {
    /// Whether the cursor is on Wi-Fi and Bluetooth, else on Wi-Fi alone.
    bluetooth: bool,
}

impl Pick {
    /// What `key` does: `↑` `↓` / `k` `j` move the cursor and stop at either end, `Enter` picks
    /// the type under it, and `q`, `Esc` and ctrl-c quit. Any other key does nothing.
    pub(super) fn on_key(&mut self, key: KeyEvent) -> Option<Picked> {
        if quits(key) {
            return Some(Picked::Quit);
        }
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.bluetooth = false,
            KeyCode::Down | KeyCode::Char('j') => self.bluetooth = true,
            KeyCode::Enter => return Some(Picked::Scan(self.bluetooth)),
            _ => {}
        }
        None
    }

    /// The pop-up's lines.
    pub(super) fn lines(&self) -> Vec<String> {
        let cursor = |on: bool| if on { '▸' } else { ' ' };
        vec![
            "Choose a scan type for this session.".to_owned(),
            String::new(),
            format!("{} wifi", cursor(!self.bluetooth)),
            format!("{} wifi + bt   one node scans Bluetooth", cursor(self.bluetooth)),
            String::new(),
            "↑↓ choose · enter start · q quit".to_owned(),
        ]
    }
}

/// The fleet view behind the pop-up: the first frame of an engine built from `config`, before any
/// link opens, and a view whose commands nothing reads, over `settings`.
pub(super) fn behind(config: EngineConfig, settings: &Settings) -> (Arc<Snapshot>, Ui) {
    let at = now();
    let snapshot = FleetEngine::new(config, at).snapshot(at, StoreStats::default());
    let (tx, _rx) = mpsc::channel(1);
    (Arc::new(snapshot), Ui::new(Controls::new(tx, settings.clone(), Vec::new()), PathBuf::new()))
}

/// Draw the fleet view behind the pop-up, then the pop-up.
pub(super) fn draw_pick(frame: &mut Frame<'_>, snapshot: &Snapshot, ui: &mut Ui, pick: &Pick) {
    let snapshot = Snapshot { scans_bluetooth: pick.bluetooth, ..snapshot.clone() };
    super::draw(frame, &snapshot, ui);
    draw_confirm_modal(frame, TITLE, &pick.lines());
}

/// Show the pop-up over the view an engine built from `config` draws, over `settings`, and take
/// `inputs` until the operator picks or quits. A paste is ignored. A stop signal from `terminate`,
/// or the input thread ending, quits.
pub(super) async fn pick<B>(
    terminal: &mut Terminal<B>,
    inputs: &mut mpsc::Receiver<Input>,
    terminate: &mut Terminate,
    config: EngineConfig,
    settings: &Settings,
) -> Result<Picked>
where
    B: Backend<Error: std::error::Error + Send + Sync + 'static>,
{
    let (snapshot, mut ui) = behind(config, settings);
    let mut pick = Pick::default();
    loop {
        terminal
            .draw(|frame| draw_pick(frame, &snapshot, &mut ui, &pick))
            .context("drawing the screen")?;
        tokio::select! {
            input = inputs.recv() => match input {
                Some(Input::Key(key)) => {
                    if let Some(picked) = pick.on_key(key) {
                        return Ok(picked);
                    }
                }
                Some(Input::Paste(_)) => {}
                // The input thread died. Carrying on would leave a pop-up nobody can answer.
                None => return Ok(Picked::Quit),
            },
            () = terminate.recv() => return Ok(Picked::Quit),
        }
    }
}

#[cfg(test)]
mod tests {
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::KeyModifiers;

    use wartui_core::position::{DEFAULT_MAX_AGE, PositionChain, Tier};

    use super::*;
    use crate::text::jargon_in;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    /// The pop-up over its view on a screen of `width` by `height`.
    fn drawn(pick: &Pick, width: u16, height: u16) -> String {
        drawn_over(EngineConfig::default(), pick, width, height)
    }

    /// The pop-up over the view an engine built from `config` draws.
    fn drawn_over(config: EngineConfig, pick: &Pick, width: u16, height: u16) -> String {
        let (snapshot, mut ui) = behind(config, &Settings::default());
        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test backend");
        terminal.draw(|frame| draw_pick(frame, &snapshot, &mut ui, pick)).expect("drawing");
        terminal.backend().to_string()
    }

    /// `inputs` fed to the pick loop on a 58 by 26 screen, and what it returned.
    async fn picked(inputs: Vec<Input>) -> Picked {
        let (tx, mut rx) = mpsc::channel(inputs.len().max(1));
        for input in inputs {
            tx.send(input).await.expect("room");
        }
        drop(tx);
        let mut terminal = Terminal::new(TestBackend::new(58, 26)).expect("test backend");
        let mut terminate = Terminate::new();
        pick(&mut terminal, &mut rx, &mut terminate, EngineConfig::default(), &Settings::default())
            .await
            .expect("drawn")
    }

    #[test]
    fn pick_shows_no_missing_position_behind_when_run_has_a_position() {
        let config = EngineConfig {
            position: PositionChain::new(vec![Tier::fixed(0.001, 0.001, None)], DEFAULT_MAX_AGE),
            ..EngineConfig::default()
        };
        let screen = drawn_over(config, &Pick::default(), 120, 30);
        assert!(!screen.contains("pos none"), "{screen}");

        // A run with no position tier says so before it starts, as it will once it has.
        let screen = drawn(&Pick::default(), 120, 30);
        assert!(screen.contains("pos none"), "{screen}");
    }

    #[test]
    fn pick_draws_lines_and_big_counts_when_shown_at_120_by_30_and_58_by_26() {
        for (width, height) in [(120, 30), (58, 26)] {
            let screen = drawn(&Pick::default(), width, height);
            for text in [
                " scan ",
                "Choose a scan type for this session.",
                "▸ wifi",
                "  wifi + bt   one node scans Bluetooth",
                "↑↓ choose · enter start · q quit",
            ] {
                assert!(screen.contains(text), "{width}x{height}: {text:?} in {screen}");
            }
            // The glance values stay on screen around the pop-up.
            assert!(screen.contains("unique APs"), "{width}x{height}: {screen}");
            assert!(!screen.contains("unique BLE"), "{width}x{height}: {screen}");
            let screen = drawn(&Pick { bluetooth: true }, width, height);
            assert!(screen.contains("unique APs"), "{width}x{height}: {screen}");
            assert!(screen.contains("unique BLE"), "{width}x{height}: {screen}");
        }
    }

    #[test]
    fn pick_moves_cursor_to_bluetooth_when_j_pressed() {
        let mut pick = Pick::default();
        assert_eq!(pick.on_key(key(KeyCode::Char('j'))), None);
        let lines = pick.lines();
        assert_eq!(lines[2], "  wifi");
        assert_eq!(lines[3], "▸ wifi + bt   one node scans Bluetooth");
    }

    #[test]
    fn pick_keeps_cursor_when_k_pressed_at_top_or_j_at_bottom() {
        let mut pick = Pick::default();
        for code in [KeyCode::Char('k'), KeyCode::Up] {
            assert_eq!(pick.on_key(key(code)), None);
            assert_eq!(pick, Pick::default(), "{code:?} at the top stays put");
        }
        pick.on_key(key(KeyCode::Down));
        let bottom = pick;
        for code in [KeyCode::Char('j'), KeyCode::Down] {
            assert_eq!(pick.on_key(key(code)), None);
            assert_eq!(pick, bottom, "{code:?} at the bottom does not wrap");
        }
    }

    #[test]
    fn pick_changes_nothing_when_unbound_key_pressed() {
        let mut pick = Pick::default();
        for code in [KeyCode::Char('x'), KeyCode::Char('c'), KeyCode::Char(' '), KeyCode::Tab] {
            assert_eq!(pick.on_key(key(code)), None, "{code:?}");
            assert_eq!(pick, Pick::default(), "{code:?}");
        }
    }

    #[test]
    fn pick_quits_when_q_esc_or_ctrl_c_pressed() {
        for quit in [
            key(KeyCode::Char('q')),
            key(KeyCode::Esc),
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
        ] {
            let mut pick = Pick { bluetooth: true };
            assert_eq!(pick.on_key(quit), Some(Picked::Quit), "{quit:?}");
        }
    }

    #[test]
    fn pick_says_plain_words_within_58_columns_when_shown() {
        for pick in [Pick::default(), Pick { bluetooth: true }] {
            for line in pick.lines() {
                assert_eq!(jargon_in(&line), None, "{line}");
                // The box's border and margin take four columns.
                assert!(line.chars().count() + 4 <= 58, "{line}");
            }
        }
        assert_eq!(jargon_in(TITLE), None);
    }

    #[tokio::test(start_paused = true)]
    async fn pick_returns_wifi_when_enter_pressed() {
        assert_eq!(picked(vec![Input::Key(key(KeyCode::Enter))]).await, Picked::Scan(false));
    }

    #[tokio::test(start_paused = true)]
    async fn pick_returns_wifi_and_bluetooth_when_j_then_enter_pressed() {
        let inputs = vec![Input::Key(key(KeyCode::Char('j'))), Input::Key(key(KeyCode::Enter))];
        assert_eq!(picked(inputs).await, Picked::Scan(true));
    }

    #[tokio::test(start_paused = true)]
    async fn pick_returns_quit_when_q_or_esc_pressed() {
        for code in [KeyCode::Char('q'), KeyCode::Esc] {
            assert_eq!(picked(vec![Input::Key(key(code))]).await, Picked::Quit, "{code:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn pick_ignores_paste_when_one_arrives() {
        // A pasted newline is no `Enter`.
        let inputs = vec![Input::Paste("\n".to_owned()), Input::Key(key(KeyCode::Char('q')))];
        assert_eq!(picked(inputs).await, Picked::Quit);
    }
}
