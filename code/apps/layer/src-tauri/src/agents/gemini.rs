//! Gemini CLI: its state read from its window title, and the app's server
//! in the project settings of a folder of the app's own.

use std::path::Path;

/// Gemini CLI's project settings for `folder`: the app's server, and the
/// context file the app writes, keeping whatever else is there. Gemini
/// expands `$VAR` in its settings, so the token stays in the environment.
///
/// It reads GEMINI.md and nothing else by default, so the task and chat
/// context the app writes as AGENTS.md went unread, and a Gemini agent
/// started knowing nothing of its ticket.
pub(super) fn project_settings(folder: &Path, url: Option<&str>) -> std::io::Result<()> {
    let path = folder.join(".gemini").join("settings.json");
    let mut root = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .filter(|v| v.is_object())
        .unwrap_or_else(|| serde_json::json!({}));
    if let Some(url) = url {
        let servers = root.as_object_mut().map(|o| o.entry("mcpServers").or_insert_with(|| serde_json::json!({})));
        if let Some(servers) = servers.and_then(|s| s.as_object_mut()) {
            servers.insert(
                crate::mcp::SERVER_NAME.into(),
                serde_json::json!({
                    "httpUrl": url,
                    "headers": {
                        "Authorization": "Bearer $VILLAIN_MCP_TOKEN",
                        "X-Villain-Pane": "$VILLAIN_PANE"
                    }
                }),
            );
        }
    }
    let context = root.as_object_mut().map(|o| o.entry("context").or_insert_with(|| serde_json::json!({})));
    if let Some(context) = context.and_then(|c| c.as_object_mut()) {
        context.insert("fileName".into(), serde_json::json!(["AGENTS.md", "GEMINI.md"]));
    }
    std::fs::create_dir_all(folder.join(".gemini"))?;
    super::replace_file(&path, &serde_json::to_vec_pretty(&root).unwrap_or_default(), None)
}

/// What Gemini CLI's window title says it is doing.
///
/// It keeps the title on its state — "◇  Ready", "✋  Action Required",
/// "✦  <what it is thinking>", "⏲  Working…" — from the same place its own
/// UI draws from, so it also covers a denied tool, an Esc or an API error,
/// which its hooks do not. Only the leading mark is read; the words after it
/// are the model's.
pub fn title_activity(title: &str) -> Option<crate::pty::Activity> {
    use crate::pty::Activity;
    match title.trim_start().chars().next()? {
        '◇' => Some(Activity::Done),
        '✋' => Some(Activity::Asking),
        '✦' | '⏲' => Some(Activity::Working),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gemini_is_read_from_the_mark_in_its_title() {
        use crate::pty::Activity;
        assert_eq!(title_activity("◇  Ready (villain-layer)      "), Some(Activity::Done));
        assert_eq!(title_activity("✋  Action Required (api)"), Some(Activity::Asking));
        assert_eq!(title_activity("✦  Reading the auth module"), Some(Activity::Working));
        assert_eq!(title_activity("⏲  Working…"), Some(Activity::Working));
        assert_eq!(title_activity("Gemini CLI"), None);
        assert_eq!(title_activity(""), None);
    }
}
