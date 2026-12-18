//! Codex: its hooks, their trust, and the app's server, all given on its
//! command line for one launch, so nothing of the user's is rewritten.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// The hooks that say what Codex is doing, by the name its config gives an
/// event and the name it trusts one under.
///
/// Its own names for Claude Code's: it sends Claude Code's payloads, so
/// [`super::claude_hook_activity`] reads them. It has no Notification: a
/// question is PermissionRequest, which runs before its dialog and decides
/// nothing when the hook prints nothing. A failed tool is a PostToolUse.
const EVENTS: &[(&str, &str)] = &[
    ("SessionStart", "session_start"),
    ("UserPromptSubmit", "user_prompt_submit"),
    ("PostToolUse", "post_tool_use"),
    ("PermissionRequest", "permission_request"),
    ("Stop", "stop"),
];

/// How long a hook may take, in seconds.
const TIMEOUT: u32 = 5;

/// What hooks given with `-c` are trusted under: Codex files them under this
/// made-up path.
const SOURCE: &str = "/<session-flags>/config.toml";

/// `-c` overrides that plug this launch of Codex into the app.
///
/// Codex runs a hook only once it is trusted, and asks about every new one
/// before it starts: "Hooks need review", with nothing else running until it
/// is answered. It trusts a hook by a hash of its event and what it runs, so
/// these come with their own: only these hooks, for this launch. Their trust
/// is laid over the user's, which stays as it was.
///
/// The server's token is read from `VILLAIN_MCP_TOKEN`, never written here:
/// a command line is readable by any process on the Mac.
pub(super) fn args(mcp_url: Option<&str>) -> Vec<String> {
    let mut args = Vec::new();
    let mut trust = Vec::new();
    for (event, key) in EVENTS {
        let command = super::post_hook(event);
        args.push("-c".into());
        args.push(format!(
            "hooks.{event}=[{{hooks=[{{type=\"command\",command={},timeout={TIMEOUT}}}]}}]",
            toml_string(&command)
        ));
        trust.push(format!(
            "{}={{trusted_hash={}}}",
            toml_string(&format!("{SOURCE}:{key}:0:0")),
            toml_string(&trust_hash(key, &command))
        ));
    }
    args.push("-c".into());
    args.push(format!("hooks.state={{{}}}", trust.join(",")));
    if let Some(url) = mcp_url {
        args.push("-c".into());
        args.push(format!(
            "mcp_servers.{}={{url={},bearer_token_env_var=\"VILLAIN_MCP_TOKEN\",env_http_headers={{\"X-Villain-Pane\"=\"VILLAIN_PANE\"}}}}",
            crate::mcp::SERVER_NAME,
            toml_string(url)
        ));
    }
    args
}

/// `-c` overrides that trust `dir` for this launch: Codex asks "Trust this
/// folder?" on every folder it has not been told about, and every task is a
/// new one (PANE-10). Codex keeps trust in its own config; this leaves that
/// alone.
pub(super) fn trust_args(dir: &std::path::Path) -> Vec<String> {
    let dir = dir.to_string_lossy();
    vec!["-c".into(), format!("projects={{{}={{trust_level=\"trusted\"}}}}", toml_string(&dir))]
}

/// What the app's Codex shares with the user's own: their settings,
/// instructions, prompts and skills. Never their conversations, which the
/// ChatGPT app lists, nor their login (PANE-26).
const SHARED: &[&str] = &["config.toml", "AGENTS.md", "hooks.json", "prompts", "skills", "rules", "plugins"];

/// The folder the app's Codex keeps its conversations in: `codex` in the
/// app's `folder` (PANE-26), the Default profile's, which every profile
/// shares as they all share the user's own Codex: one sign-in, not one each. The ChatGPT app lists every conversation in
/// the user's own Codex folder, so the app's chats and tasks filled its
/// Recents. What [`SHARED`] names is linked in from `theirs`. Codex replaces
/// a file it saves rather than writing through it, so a link it saved over
/// stays its own copy from then on.
///
/// Its login cannot be linked: Codex saves a refreshed login by renaming over
/// the file, and each refresh retires the one before, so two folders sharing
/// one would sign each other out. It signs in once, on its own.
pub fn home(folder: &Path, theirs: &Path) -> std::io::Result<PathBuf> {
    let home = folder.join("codex");
    std::fs::create_dir_all(&home)?;
    for name in SHARED {
        let (from, to) = (theirs.join(name), home.join(name));
        if from.exists() && std::fs::symlink_metadata(&to).is_err() {
            std::os::unix::fs::symlink(&from, &to)?;
        }
    }
    Ok(home)
}

/// Codex over ACP inside the app's sandbox (PANE-27), where its own cannot
/// start: codex-acp 2.16.1 ran every command into `sandbox_apply: Operation
/// not permitted` in its Auto review and Read-only modes, and asked nothing.
/// Its sandbox set off in its config, it opens in this mode, the one without.
pub const FULL_ACCESS: &str = "agent-full-access";

/// The setting that sets it off: `CODEX_CONFIG`, merged into each session's
/// config, whose `sandbox_mode` wins over a resumed conversation's own.
pub fn outside_sandbox_env() -> (String, String) {
    ("CODEX_CONFIG".into(), serde_json::json!({ "sandbox_mode": "danger-full-access" }).to_string())
}

/// The user's own Codex folder: `CODEX_HOME` from their shell, or `~/.codex`.
pub fn users_home(env: &std::collections::HashMap<String, String>) -> Option<PathBuf> {
    env.get("CODEX_HOME").map(PathBuf::from).or_else(|| std::env::home_dir().map(|h| h.join(".codex")))
}

/// Whether the Codex in `home` has a login: a saved one, or one its settings
/// keep in the keychain, which nothing here can see.
pub fn signed_in(home: &Path) -> bool {
    home.join("auth.json").exists()
        || std::fs::read_to_string(home.join("config.toml"))
            .is_ok_and(|c| c.lines().any(|l| l.trim_start().starts_with("cli_auth_credentials_store")))
}

/// What Codex 0.174 trusts a hook by: the SHA-256 of its event and handler as
/// compact JSON, keys sorted, with the defaults it fills in.
fn trust_hash(key: &str, command: &str) -> String {
    let handler = serde_json::json!({
        "event_name": key,
        "hooks": [{ "async": false, "command": command, "timeout": TIMEOUT, "type": "command" }],
    });
    // Written in sorted order, so it stays sorted whether or not serde_json
    // keeps the order keys were inserted in.
    format!("sha256:{}", hex::encode(Sha256::digest(handler.to_string().as_bytes())))
}

/// `s` as a TOML string. A JSON string is one, escapes and all.
fn toml_string(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The hash Codex 0.174.0 itself saved for a Stop hook running this
    /// command, when it was trusted from its own "Hooks need review" dialog.
    #[test]
    fn a_hook_is_trusted_by_the_hash_codex_gives_it() {
        let command = "/private/tmp/claude-501/s/853205171750/scratchpad/cx/hook.sh";
        assert_eq!(
            trust_hash("stop", command),
            "sha256:a213fcbf867937417867109a059083241ce8e854fbefdcf5ae842d88f751c8e3"
        );
        assert_eq!(
            trust_hash("permission_request", command),
            "sha256:624716f715805f552441266c36f6ff8cbfdd699bd5467821178aea30ce6290e7"
        );
    }

    #[test]
    fn every_hook_comes_with_its_trust_and_the_token_stays_in_the_environment() {
        let all = args(Some("http://127.0.0.1:9/mcp"));
        let values: Vec<&str> = all.iter().skip(1).step_by(2).map(String::as_str).collect();
        assert!(all.iter().step_by(2).all(|a| a == "-c"));
        for (event, key) in EVENTS {
            assert!(values
                .iter()
                .any(|v| v.starts_with(&format!("hooks.{event}=[{{hooks=[{{type=\"command\",command="))));
            let state = values.iter().find(|v| v.starts_with("hooks.state=")).unwrap();
            assert!(state.contains(&format!("\"{SOURCE}:{key}:0:0\"={{trusted_hash=\"sha256:")), "{key}");
        }
        let server = values.iter().find(|v| v.starts_with("mcp_servers.")).unwrap();
        assert!(server.starts_with("mcp_servers.villain-layer={url=\"http://127.0.0.1:9/mcp\""));
        assert!(server.contains("bearer_token_env_var=\"VILLAIN_MCP_TOKEN\""));
        assert!(!args(None).iter().any(|a| a.starts_with("mcp_servers.")));
    }

    #[test]
    fn a_folder_is_trusted_for_the_launch_by_its_path_quoted() {
        assert_eq!(
            trust_args(std::path::Path::new("/w/a \"b\"")),
            ["-c", "projects={\"/w/a \\\"b\\\"\"={trust_level=\"trusted\"}}"]
        );
    }

    /// A folder of its own, gone after the test.
    struct Scratch(PathBuf);
    impl Scratch {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("vl-codex-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_apps_codex_shares_the_users_settings_but_not_their_conversations_or_login() {
        let tmp = Scratch::new();
        let theirs = tmp.path().join("theirs");
        std::fs::create_dir_all(theirs.join("sessions")).unwrap();
        std::fs::create_dir_all(theirs.join("skills")).unwrap();
        std::fs::write(theirs.join("config.toml"), "model = \"x\"\n").unwrap();
        std::fs::write(theirs.join("auth.json"), "{}").unwrap();

        let home = home(&tmp.path().join("profile"), &theirs).unwrap();
        assert_eq!(home, tmp.path().join("profile/codex"));
        assert_eq!(std::fs::read_link(home.join("config.toml")).unwrap(), theirs.join("config.toml"));
        assert_eq!(std::fs::read_link(home.join("skills")).unwrap(), theirs.join("skills"));
        assert!(!home.join("sessions").exists() && !home.join("auth.json").exists());
        assert!(!home.join("AGENTS.md").exists(), "nothing to link");
        assert!(!signed_in(&home));

        // A link Codex saved over stays its own copy.
        std::fs::remove_file(home.join("config.toml")).unwrap();
        std::fs::write(home.join("config.toml"), "model = \"y\"\n").unwrap();
        super::home(&tmp.path().join("profile"), &theirs).unwrap();
        assert_eq!(std::fs::read_to_string(home.join("config.toml")).unwrap(), "model = \"y\"\n");

        std::fs::write(home.join("auth.json"), "{}").unwrap();
        assert!(signed_in(&home));
    }

    #[test]
    fn codex_over_acp_in_the_apps_sandbox_is_told_to_start_without_its_own() {
        let (key, value) = outside_sandbox_env();
        let config: serde_json::Value = serde_json::from_str(&value).unwrap();
        assert_eq!((key.as_str(), config["sandbox_mode"].as_str()), ("CODEX_CONFIG", Some("danger-full-access")));
    }

    #[test]
    fn a_login_kept_in_the_keychain_counts_as_signed_in() {
        let tmp = Scratch::new();
        std::fs::write(tmp.path().join("config.toml"), "cli_auth_credentials_store = \"keyring\"\n").unwrap();
        assert!(signed_in(tmp.path()));
    }
}
