//! Storage backends for the clipboard.
//!
//! The [`ClipboardBackend`] trait is the extension seam: the CLI only ever
//! talks to this trait, so adding a new backend (e.g. a system X11/Wayland
//! clipboard when a display is available, or a network-synced store) means
//! implementing this trait and selecting it — no CLI changes required.

pub mod file;

use crate::content::ClipItem;
use crate::error::Result;

/// An ordered, history-keeping clipboard store.
///
/// Index `0` always refers to the most recently stored entry ("current").
pub trait ClipboardBackend {
    /// Push a new entry, making it the current one.
    fn store(&self, item: ClipItem) -> Result<()>;

    /// The current (most recent) entry, if any.
    ///
    /// Convenience wrapper over `get(0)`; part of the public backend API even
    /// though the CLI currently reaches for `get` directly.
    #[allow(dead_code)]
    fn current(&self) -> Result<Option<ClipItem>> {
        self.get(0)
    }

    /// Fetch an entry by history index (0 = newest).
    fn get(&self, index: usize) -> Result<Option<ClipItem>>;

    /// All entries, newest first.
    fn history(&self) -> Result<Vec<ClipItem>>;

    /// Remove the entry at `index`. Returns `true` if something was removed.
    fn remove(&self, index: usize) -> Result<bool>;

    /// Drop the entire history.
    fn clear(&self) -> Result<()>;
}
