//! The Map tab.

/// What the Map tab shows. Empty until its fields are added.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MapModel {}

/// What the Map tab asks for. Accepted and ignored until the tab is built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MapIntent {
    /// The map is on screen, or not.
    Visible(bool),
}
