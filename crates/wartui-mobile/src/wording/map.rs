//! The Map tab's wording: the title of the trail shown, and the heat legend's steps.

/// The title while the capture shown runs.
pub const RUNNING: &str = "running";

/// A heat step's networks, from `from` to below `below`: `0`, `1-9`, `80+` with no bound above.
#[must_use]
pub fn heat_range(from: u32, below: Option<u32>) -> String {
    match below {
        None => format!("{from}+"),
        Some(below) if below <= from.saturating_add(1) => from.to_string(),
        Some(below) => format!("{from}-{}", below - 1),
    }
}
