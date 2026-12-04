//! OpenCode 2: a plugin that says what it is doing, and the app's server,
//! both handed over in `OPENCODE_CONFIG_CONTENT` for one launch.

/// A plugin for OpenCode that forwards its own event bus, reduced to the one
/// word the app wants.
///
/// OpenCode 2 loads a configured plugin only from a folder, and only as a
/// default export with an `id` and a `setup`: the 1.x plugin, a file exporting
/// a function, was skipped with a warning in its log, and every OpenCode pane
/// sat on "starting" whatever it did. It imports nothing, so it needs no
/// package beside it. Posting is never awaited, so it cannot hold the agent
/// up.
///
/// A subagent runs as a session of its own, and its parent's turn ends while
/// it works — so the parent's end is "done" only once no subagent is still
/// running. When the last one ends, its parent starts again a moment later:
/// "done" waits a second and a half for that, or it flashed done, and
/// working again, between the two. A subagent's question is still a
/// question for you.
pub const OPENCODE_PLUGIN: &str = r#"// Written by Layer, which reads it to tell whether this OpenCode is
// working, asking or done. Rewritten on every launch; edits here are lost.
export default {
  id: "villain-layer",
  async setup(ctx) {
    const url = process.env.VILLAIN_HOOK_URL;
    const pane = process.env.VILLAIN_PANE;
    if (!url || !pane) return;
    const token = process.env.VILLAIN_HOOK_TOKEN ?? "";
    const say = (state) => {
      fetch(`${url}/${pane}`, {
        method: "POST",
        headers: { "Content-Type": "application/json", Authorization: `Bearer ${token}` },
        body: JSON.stringify({ state }),
      }).catch(() => {});
    };
    const children = new Set();
    const busy = new Set();
    const busyChildren = new Set();
    let pending;
    const settle = () => {
      clearTimeout(pending);
      if (busy.size === 0 && busyChildren.size === 0) pending = setTimeout(() => say("done"), 1500);
    };
    const working = () => {
      clearTimeout(pending);
      say("working");
    };
    const stop = new AbortController();
    say("started");
    (async () => {
      for await (const event of ctx.event.subscribe({ signal: stop.signal })) {
        const d = event?.data ?? {};
        const session = d.sessionID ?? d.form?.sessionID;
        const child = session !== undefined && children.has(session);
        switch (event?.type) {
          case "session.created":
            if (d.parentID) children.add(d.sessionID);
            break;
          case "session.execution.started":
            (child ? busyChildren : busy).add(session);
            working();
            break;
          case "session.execution.succeeded":
          case "session.execution.failed":
          case "session.execution.interrupted":
            (child ? busyChildren : busy).delete(session);
            settle();
            break;
          case "permission.asked":
          case "form.created":
            clearTimeout(pending);
            say("asking");
            break;
          case "permission.replied":
          case "form.replied":
          case "form.cancelled":
            working();
            break;
        }
      }
    })().catch(() => {});
    return () => stop.abort();
  },
};
"#;

/// The user's `OPENCODE_CONFIG_CONTENT` with the plugin, and the app's server
/// when there is one, added. One that does not parse as a JSON object is left
/// alone rather than guessed at: losing the plugin costs a state dot, losing
/// their config costs their setup.
///
/// OpenCode fills `{env:NAME}` in from the environment, so the token is not
/// written into the variable. The keys are OpenCode 2's: `plugins`, and the
/// servers under `mcp.servers`. It dropped 1.x's server shape without a word,
/// so its agents had none of the app's tools. `oauth: false`, or it tries to
/// sign in to a server that takes only the header.
pub(super) fn config_with(existing: Option<&str>, spec: &str, mcp_url: Option<&str>) -> String {
    let mut root = match existing.map(str::trim).filter(|s| !s.is_empty()) {
        None => serde_json::json!({}),
        Some(text) => match serde_json::from_str::<serde_json::Value>(text) {
            Ok(v) if v.is_object() => v,
            _ => return text.to_string(),
        },
    };
    let plugins = root.as_object_mut().map(|o| o.entry("plugins").or_insert_with(|| serde_json::json!([])));
    if let Some(list) = plugins.and_then(|p| p.as_array_mut()) {
        if !list.iter().any(|p| p.as_str() == Some(spec)) {
            list.push(serde_json::Value::String(spec.to_string()));
        }
    }
    if let Some(url) = mcp_url {
        let servers = root
            .as_object_mut()
            .and_then(|o| o.entry("mcp").or_insert_with(|| serde_json::json!({})).as_object_mut())
            .map(|m| m.entry("servers").or_insert_with(|| serde_json::json!({})));
        if let Some(servers) = servers.and_then(|s| s.as_object_mut()) {
            servers.insert(
                crate::mcp::SERVER_NAME.into(),
                serde_json::json!({
                    "type": "remote",
                    "url": url,
                    "headers": {
                        "Authorization": "Bearer {env:VILLAIN_MCP_TOKEN}",
                        "X-Villain-Pane": "{env:VILLAIN_PANE}"
                    },
                    "oauth": false
                }),
            );
        }
    }
    root.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plugin_and_the_server_are_added_to_the_users_config() {
        let spec = "/app/opencode-plugin";
        assert_eq!(config_with(None, spec, None), r#"{"plugins":["/app/opencode-plugin"]}"#);
        let theirs = r#"{"model":"x","plugins":["their-plugin"],"mcp":{"servers":{"theirs":{"type":"local"}}}}"#;
        let merged: serde_json::Value =
            serde_json::from_str(&config_with(Some(theirs), spec, Some("http://127.0.0.1:9/mcp"))).unwrap();
        assert_eq!(merged["model"], "x");
        assert_eq!(merged["plugins"], serde_json::json!(["their-plugin", spec]));
        // Their servers stay; ours is added, its token left to the environment.
        let servers = &merged["mcp"]["servers"];
        assert_eq!(servers["theirs"]["type"], "local");
        assert_eq!(servers["villain-layer"]["url"], "http://127.0.0.1:9/mcp");
        assert_eq!(servers["villain-layer"]["headers"]["Authorization"], "Bearer {env:VILLAIN_MCP_TOKEN}");
        assert_eq!(servers["villain-layer"]["headers"]["X-Villain-Pane"], "{env:VILLAIN_PANE}");
        assert_eq!(servers["villain-layer"]["oauth"], false);
        // Twice is still once.
        let again = config_with(Some(&merged.to_string()), spec, None);
        assert_eq!(again.matches(spec).count(), 1);
        // Not ours to fix.
        assert_eq!(config_with(Some("not json"), spec, None), "not json");
    }

    #[test]
    fn the_opencode_plugin_is_one_default_export_with_an_id_and_a_setup() {
        // OpenCode 2 reads the default export and nothing else.
        assert_eq!(OPENCODE_PLUGIN.matches("export ").count(), 1);
        assert!(OPENCODE_PLUGIN.contains("export default {"));
        assert!(OPENCODE_PLUGIN.contains("id: \"villain-layer\""));
        assert!(OPENCODE_PLUGIN.contains("async setup(ctx)"));
        // Nothing beside it to import from.
        assert!(!OPENCODE_PLUGIN.contains("import "));
    }
}
