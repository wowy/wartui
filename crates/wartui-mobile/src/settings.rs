//! The Settings tab.

/// What the Settings tab shows. Empty until its fields are added.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingsModel {}

/// What the Settings tab asks for. Accepted and ignored until the tab is built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsIntent {
    /// Drop the edits not yet applied.
    Discard,
}
