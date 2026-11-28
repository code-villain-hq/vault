//! Layer's review in the pull request (REVW-15, REVW-16): filled in by the
//! next piece of work. Until then a finished review stays on the tab.

use tauri::AppHandle;

/// After a review finishes: carry it into the task's open pull requests.
pub(crate) fn publish_later(_app: &AppHandle, _task_id: &str) {}
