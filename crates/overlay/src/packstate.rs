//! Watching `pack_state.json`. The watcher process writes this file when the player picks
//! a pack or toggles motion blur in the in-game panel; the overlay polls it about four
//! times a second and reports a new [`PackState`] when the file has changed, so the look
//! switches live without a relaunch.
//!
//! Polling, not a file notification: the file is tiny, the check is one `metadata` call,
//! and this keeps the overlay off any extra OS handles.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use crate::profile::PackState;

/// How often the file is checked.
const POLL_PERIOD: Duration = Duration::from_millis(250);

pub(crate) struct PackWatcher {
    path: PathBuf,
    next_poll: Instant,
    /// Change key of the file as last read (modified time, length). `None` until first read.
    seen: Option<(Option<SystemTime>, u64)>,
}

impl PackWatcher {
    pub(crate) fn new(path: PathBuf) -> Self {
        // First poll right away so the overlay picks up whatever is already on disk.
        Self { path, next_poll: Instant::now(), seen: None }
    }

    /// Call every loop turn. Returns a parsed [`PackState`] the first time, and thereafter
    /// only when the file's modified-time or length has changed since the last read. `None`
    /// means nothing new (or the file is absent or unreadable).
    pub(crate) fn poll(&mut self) -> Option<PackState> {
        let now = Instant::now();
        if now < self.next_poll {
            return None;
        }
        self.next_poll = now + POLL_PERIOD;
        let key = change_key(&self.path)?;
        if self.seen.as_ref() == Some(&key) {
            return None;
        }
        // Read and parse before marking it seen, so a half-written file is retried next
        // poll rather than skipped. (The watcher writes atomically via a temp-file rename,
        // so a torn read is unlikely, but a failed parse should not stick.)
        let text = std::fs::read_to_string(&self.path).ok()?;
        let state = PackState::parse(&text)?;
        self.seen = Some(key);
        Some(state)
    }
}

/// (modified time, length) of the file, or None if it cannot be stat'd.
fn change_key(path: &Path) -> Option<(Option<SystemTime>, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok(), meta.len()))
}

/// Writes the live state the in-game panel just changed back to `pack_state.json`, in the
/// same shape (camelCase, pretty) the watcher uses, via a temp file and rename so a reader
/// never sees a half-written file. Best effort: a failure is ignored (the look is already
/// applied in memory; the file is only the shared record of the choice).
pub(crate) fn write(path: &Path, state: &PackState) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let Ok(bytes) = serde_json::to_vec_pretty(state) else { return };
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, bytes).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}
