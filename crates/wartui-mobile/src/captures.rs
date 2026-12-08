//! The Captures tab.

/// What the Captures tab shows. Empty until its fields are added.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CapturesModel {}

/// What the Captures tab asks for. Accepted and ignored until the tab is built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CapturesIntent {
    /// Read the captures again.
    Refresh,
}
