//! Pi and oh-my-pi (omp), its fork: an extension, loaded with `-e <folder>`,
//! that says what the agent is doing in OpenCode's one word, and the app's
//! server, handed over the way each of them takes one. Both were checked
//! against a stand-in model (pi 1.10.0, omp 19.6.0): the posts, the server's
//! headers, and a tool call through it.

use std::path::Path;

/// Pi's extension. Pi reads MCP servers only from its own config folders
/// and the project's `.pi/mcp.json`, which in a worktree would be a stray
/// file in the user's repository. An extension can register one for its run
/// instead, and Pi fills `${VAR}` in its headers from the environment, so the
/// token stays there. `agent_settled` is the end of a prompt: `agent_end`
/// comes before Pi decides whether to go on. Pi asks nothing of its own;
/// `ui_prompt_start` is a dialog another extension put up, waiting for you.
const PI_EXTENSION: &str = r#"// Written by Layer, which reads it to tell whether this Pi is
// working, asking or done. Rewritten on every launch; edits here are lost.
export default function (pi) {
  const url = process.env.VILLAIN_HOOK_URL;
  const pane = process.env.VILLAIN_PANE;
  if (!url || !pane) return;
  const token = process.env.VILLAIN_HOOK_TOKEN ?? "";
  const say = (state, extra) => {
    fetch(`${url}/${pane}`, {
      method: "POST",
      headers: { "Content-Type": "application/json", Authorization: `Bearer ${token}` },
      body: JSON.stringify({ state, ...extra }),
    }).catch(() => {});
  };
  const mcp = __MCP_URL__;
  if (mcp && process.env.VILLAIN_MCP_TOKEN && typeof pi.registerMcpServer === "function") {
    pi.registerMcpServer("villain-layer", {
      url: mcp,
      headers: { Authorization: "Bearer ${VILLAIN_MCP_TOKEN}", "X-Villain-Pane": "${VILLAIN_PANE}" },
    });
  }
  pi.on("session_start", (_event, ctx) => say("started", { session_id: ctx.sessionManager?.getSessionId?.() }));
  pi.on("agent_start", () => say("working"));
  pi.on("agent_settled", () => say("done"));
  pi.on("ui_prompt_start", () => say("asking"));
  pi.on("ui_prompt_end", () => say("working"));
}
"#;

/// omp's extension. omp has no `agent_settled`: `session_stop` is the main
/// session's end, which a subagent's never is, where `agent_end` is any
/// agent's. It asks before a tool runs only in an approval mode that asks
/// (its own default asks nothing), and tells an extension so only when one
/// listens for it.
const OMP_EXTENSION: &str = r#"// Written by Layer, which reads it to tell whether this omp is
// working, asking or done. Rewritten on every launch; edits here are lost.
export default function (pi) {
  const url = process.env.VILLAIN_HOOK_URL;
  const pane = process.env.VILLAIN_PANE;
  if (!url || !pane) return;
  const token = process.env.VILLAIN_HOOK_TOKEN ?? "";
  const say = (state, extra) => {
    fetch(`${url}/${pane}`, {
      method: "POST",
      headers: { "Content-Type": "application/json", Authorization: `Bearer ${token}` },
      body: JSON.stringify({ state, ...extra }),
    }).catch(() => {});
  };
  pi.on("session_start", (_event, ctx) => say("started", { session_id: ctx.sessionManager?.getSessionId?.() }));
  pi.on("agent_start", () => say("working"));
  pi.on("session_stop", () => {
    say("done");
  });
  pi.on("tool_approval_requested", () => say("asking"));
  pi.on("tool_approval_resolved", () => say("working"));
}
"#;

/// Pi's extension, written into `dir`, the app's own folder, and the
/// arguments that load it.
pub(super) fn pi_args(dir: &Path, mcp_url: Option<&str>) -> std::io::Result<Vec<String>> {
    let ext = dir.join("pi-extension");
    std::fs::create_dir_all(&ext)?;
    super::replace_file(&ext.join("index.js"), pi_extension(mcp_url).as_bytes(), None)?;
    Ok(vec!["-e".into(), ext.to_string_lossy().into()])
}

/// omp's, with the app's server beside it, or none where there is none.
pub(super) fn omp_args(dir: &Path, mcp_url: Option<&str>) -> std::io::Result<Vec<String>> {
    let ext = dir.join("omp-extension");
    std::fs::create_dir_all(&ext)?;
    super::replace_file(&ext.join("index.js"), OMP_EXTENSION.as_bytes(), None)?;
    let servers = ext.join(".mcp.json");
    match mcp_url {
        Some(url) => {
            super::replace_file(&servers, &serde_json::to_vec_pretty(&omp_mcp_json(url)).unwrap_or_default(), None)?
        }
        None => {
            let _ = std::fs::remove_file(&servers);
        }
    }
    Ok(vec!["-e".into(), ext.to_string_lossy().into()])
}

/// Pi's extension, with the app's server where there is one. The address is
/// no secret; the token is filled in by Pi from `VILLAIN_MCP_TOKEN`.
fn pi_extension(mcp_url: Option<&str>) -> String {
    let url = mcp_url.map_or("null".to_string(), |u| serde_json::Value::from(u).to_string());
    PI_EXTENSION.replace("__MCP_URL__", &url)
}

/// The `.mcp.json` omp reads beside an extension it was given, which it
/// fills `${VAR}` in from the environment. One in the folder it starts in
/// (a task root's, the app's own) is read too, but this one is used.
fn omp_mcp_json(url: &str) -> serde_json::Value {
    serde_json::json!({
        "mcpServers": {
            crate::mcp::SERVER_NAME: {
                "type": "http",
                "url": url,
                "headers": {
                    "Authorization": "Bearer ${VILLAIN_MCP_TOKEN}",
                    "X-Villain-Pane": "${VILLAIN_PANE}"
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pi_is_given_the_servers_address_and_never_its_token() {
        let with = pi_extension(Some("http://127.0.0.1:9/mcp"));
        assert!(with.contains(r#"const mcp = "http://127.0.0.1:9/mcp";"#));
        assert!(with.contains("Bearer ${VILLAIN_MCP_TOKEN}"));
        assert!(!with.contains("__MCP_URL__"));
        assert!(pi_extension(None).contains("const mcp = null;"));
    }

    #[test]
    fn omps_server_takes_its_token_from_the_environment() {
        let v = omp_mcp_json("http://127.0.0.1:9/mcp");
        let s = &v["mcpServers"]["villain-layer"];
        assert_eq!(s["url"], "http://127.0.0.1:9/mcp");
        assert_eq!(s["headers"]["Authorization"], "Bearer ${VILLAIN_MCP_TOKEN}");
        assert_eq!(s["headers"]["X-Villain-Pane"], "${VILLAIN_PANE}");
    }
}
