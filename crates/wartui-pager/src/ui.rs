//! Which screen is up, and what a button does there: a pure state machine, so every move is tested
//! without a Pager.
//!
//! The d-pad moves, A picks and B backs out. POWER does nothing: the firmware owns it. A node is
//! named by its slot's byte (`SlotShown::index`) rather than its place in `View::nodes`, so the
//! selection stays on the node it was on whatever the snapshot's order.
//!
//! | Screen | A | B |
//! |---|---|---|
//! | Home | the item under the cursor | nothing: Exit is an item |
//! | Fleet | the selected node | the capture menu |
//! | Node | nothing yet | the fleet |
//! | Capture menu | the item under the cursor | the fleet |
//! | GPS | nothing | the capture menu |
//! | Faults and notes | nothing | the capture menu |
//! | Stopping | nothing | nothing |
//!
//! The GPS screen asks the session for the receiver's sky as it opens and stops asking as it
//! closes ([`Effect::ShowSky`]), as the terminal's GPS modal does.

use pagerctl::Buttons;
use wartui_app::view::View;

/// The screen that is up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Screen {
    /// At launch: start a capture or exit.
    Home {
        /// The item under the cursor, an index into [`HOME`].
        cursor: usize,
    },
    /// The capture's home: a tile per node.
    Fleet {
        /// The selected node's slot byte. A slot with no node selects the first present.
        selected: u8,
    },
    /// One node.
    Node {
        /// Its slot byte.
        index: u8,
    },
    /// The capture menu.
    Menu {
        /// The item under the cursor, an index into [`MENU`].
        cursor: usize,
    },
    /// The receiver and its sky.
    Gps,
    /// Every fault, then every note.
    Faults {
        /// The first line shown, an index into the faults and then the notes.
        scroll: usize,
    },
    /// The capture is stopping: the loop no longer reads the buttons.
    Stopping,
}

/// What the loop does after a button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// Nothing changed.
    None,
    /// The screen changed: draw it.
    Redraw,
    /// Start a capture, then draw.
    StartCapture,
    /// Show or stop showing the receiver's sky, then draw.
    ShowSky(bool),
    /// Stop the capture and exit.
    StopCapture,
    /// Exit.
    Quit,
}

/// Home's items, in order.
pub const HOME: [&str; 2] = ["Start capture", "Exit"];

/// The capture menu's items, in order.
pub const MENU: [&str; 3] = ["GPS", "Faults and notes", "Stop capture"];

/// [`MENU`]'s GPS item.
const MENU_GPS: usize = 0;
/// [`MENU`]'s faults item.
const MENU_FAULTS: usize = 1;
/// [`MENU`]'s stop item.
const MENU_STOP: usize = 2;

/// The tiles in a row of the fleet's grid: one bus's slots, since a slot's byte is
/// `bus * PER_BUS + index`.
pub const GRID_COLUMNS: u8 = wartui_proto::bus::PER_BUS;

/// The screen, the fleet's last selection, and a line for Home.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiState {
    /// The screen that is up.
    pub screen: Screen,
    /// The fleet's selection, kept while another screen is up.
    selected: u8,
    /// Why the last capture did not start, shown on Home.
    pub notice: Option<String>,
}

impl Default for UiState {
    fn default() -> Self {
        Self::new()
    }
}

impl UiState {
    /// Home, with the cursor on Start capture.
    #[must_use]
    pub const fn new() -> Self {
        Self { screen: Screen::Home { cursor: 0 }, selected: 0, notice: None }
    }

    /// `screen` up, as though the buttons had led there.
    #[must_use]
    pub const fn at(screen: Screen) -> Self {
        let selected = match screen {
            Screen::Fleet { selected } => selected,
            Screen::Node { index } => index,
            _ => 0,
        };
        Self { screen, selected, notice: None }
    }

    /// Back to Home, saying why the capture did not start.
    pub fn refused(&mut self, why: String) {
        self.screen = Screen::Home { cursor: 0 };
        self.notice = Some(why);
    }

    /// What `button` does on the screen that is up, reading the nodes and faults from `view`.
    pub fn on_button(&mut self, button: Buttons, view: Option<&View>) -> Effect {
        let next = match (&self.screen, button) {
            (_, Buttons::POWER) => return Effect::None,
            (Screen::Home { cursor }, _) => return self.home(*cursor, button),
            (Screen::Fleet { selected }, Buttons::A) => {
                let Some(index) = view.and_then(|view| present(*selected, view)) else {
                    return Effect::None;
                };
                self.selected = index;
                Screen::Node { index }
            }
            (Screen::Fleet { selected }, Buttons::B) => {
                self.selected = *selected;
                Screen::Menu { cursor: MENU_GPS }
            }
            (Screen::Fleet { selected }, dpad) => {
                let Some(view) = view else { return Effect::None };
                let Some(moved) = step(*selected, dpad, view) else { return Effect::None };
                self.selected = moved;
                Screen::Fleet { selected: moved }
            }
            (Screen::Node { index }, Buttons::B) => Screen::Fleet { selected: *index },
            (Screen::Node { index }, Buttons::UP | Buttons::DOWN) => {
                let Some(view) = view else { return Effect::None };
                let Some(index) = neighbor(*index, button == Buttons::DOWN, view) else {
                    return Effect::None;
                };
                self.selected = index;
                Screen::Node { index }
            }
            (Screen::Menu { .. }, Buttons::B) => Screen::Fleet { selected: self.selected },
            (Screen::Menu { cursor }, Buttons::A) => match *cursor {
                MENU_GPS => {
                    self.screen = Screen::Gps;
                    return Effect::ShowSky(true);
                }
                MENU_FAULTS => Screen::Faults { scroll: 0 },
                _ => return Effect::StopCapture,
            },
            (Screen::Menu { cursor }, Buttons::UP) => {
                Screen::Menu { cursor: cursor.saturating_sub(1) }
            }
            (Screen::Menu { cursor }, Buttons::DOWN) => {
                Screen::Menu { cursor: (cursor + 1).min(MENU_STOP) }
            }
            (Screen::Gps, Buttons::B) => {
                self.screen = Screen::Menu { cursor: MENU_GPS };
                return Effect::ShowSky(false);
            }
            (Screen::Faults { .. }, Buttons::B) => Screen::Menu { cursor: MENU_FAULTS },
            (Screen::Faults { scroll }, Buttons::UP) => {
                // The list may have shrunk since the last press: step back from its last entry.
                let entries = view.map_or(0, |view| view.faults.len() + view.notes.len());
                Screen::Faults {
                    scroll: (*scroll).min(entries.saturating_sub(1)).saturating_sub(1),
                }
            }
            (Screen::Faults { scroll }, Buttons::DOWN) => {
                let entries = view.map_or(0, |view| view.faults.len() + view.notes.len());
                Screen::Faults { scroll: (scroll + 1).min(entries.saturating_sub(1)) }
            }
            _ => return Effect::None,
        };
        self.go(next)
    }

    /// Home: the cursor moves, A picks, and nothing else does anything.
    fn home(&mut self, cursor: usize, button: Buttons) -> Effect {
        let next = match button {
            Buttons::UP => Screen::Home { cursor: cursor.saturating_sub(1) },
            Buttons::DOWN => Screen::Home { cursor: (cursor + 1).min(HOME.len() - 1) },
            Buttons::A if cursor == 0 => {
                self.notice = None;
                self.selected = 0;
                self.screen = Screen::Fleet { selected: 0 };
                return Effect::StartCapture;
            }
            Buttons::A => return Effect::Quit,
            _ => return Effect::None,
        };
        self.go(next)
    }

    /// Put `next` up: a redraw when it differs.
    fn go(&mut self, next: Screen) -> Effect {
        if next == self.screen {
            return Effect::None;
        }
        self.screen = next;
        Effect::Redraw
    }
}

/// The slot the fleet shows selected: `selected` when a node sits there, else the lowest slot that
/// has one, or `None` with no node.
#[must_use]
pub fn present(selected: u8, view: &View) -> Option<u8> {
    let slots = || view.nodes.iter().map(|node| node.slot.index);
    slots().find(|&slot| slot == selected).or_else(|| slots().min())
}

/// The present tile the d-pad reaches from `selected`: the nearest one along its row for LEFT and
/// RIGHT, and the one nearest its column in the other row for UP and DOWN.
fn step(selected: u8, dpad: Buttons, view: &View) -> Option<u8> {
    let from = present(selected, view)?;
    let (row, col) = (from / GRID_COLUMNS, from % GRID_COLUMNS);
    let slots = view.nodes.iter().map(|node| node.slot.index);
    let at = |slot: u8| (slot / GRID_COLUMNS, slot % GRID_COLUMNS);
    let picked = match dpad {
        Buttons::LEFT => slots.filter(|&s| at(s).0 == row && at(s).1 < col).max(),
        Buttons::RIGHT => slots.filter(|&s| at(s).0 == row && at(s).1 > col).min(),
        Buttons::UP => slots.filter(|&s| at(s).0 < row).min_by_key(|&s| (at(s).1.abs_diff(col), s)),
        Buttons::DOWN => {
            slots.filter(|&s| at(s).0 > row).min_by_key(|&s| (at(s).1.abs_diff(col), s))
        }
        _ => None,
    };
    // Off the edge, the selection stays, and settles on a present tile.
    Some(picked.unwrap_or(from))
}

/// The node before or, with `next`, after the one in slot `index`, by slot.
fn neighbor(index: u8, next: bool, view: &View) -> Option<u8> {
    let slots = view.nodes.iter().map(|node| node.slot.index);
    if next { slots.filter(|&s| s > index).min() } else { slots.filter(|&s| s < index).max() }
}
