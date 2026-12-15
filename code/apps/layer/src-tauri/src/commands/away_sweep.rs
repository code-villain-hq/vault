//! The PR sweep while the window is not the front one (PR-8).
//!
//! The window sweeps on its own timer, and stops when it loses focus: a
//! webview's timers are the ones macOS throttles. Tickets follow their pull
//! requests inside that sweep (TKT-8), so a pull request merged while Layer
//! sat behind the browser moved nothing until it came back. The backend now
//! sweeps in its place, with the same rules, and hands the rows to the window
//! (`prs:swept`), so a window on a second screen is current too.

use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager};

use super::AppState;

/// How often to sweep while the window is away: the idle cadence of the
/// window's own sweep (PR-8). Settled tasks are left to their 15 minutes.
const EVERY: Duration = Duration::from_secs(180);

pub fn spawn_away_sweep(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(EVERY).await;
            if in_front(&app) {
                continue;
            }
            let state = app.state::<AppState>();
            if !state.config.with(|c| c.github_any_connected()) {
                continue;
            }
            let rows = super::github::sweep_all(&state, None).await;
            if !rows.is_empty() {
                let _ = app.emit("prs:swept", &rows);
            }
        }
    });
}

/// The window is the one being used: it sweeps for itself.
fn in_front(app: &AppHandle) -> bool {
    app.get_webview_window("main").is_none_or(|w| w.is_focused().unwrap_or(true))
}
