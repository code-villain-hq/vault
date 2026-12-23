//! A conversation Claude Code moved to its background (PANE-14): `/bg`, or ←
//! on an empty prompt. It runs on outside any pane, and both `--resume` and
//! `--continue` refuse it.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use serde::Deserialize;

use crate::agents;
use crate::error::{Error, Result};
use crate::shellenv;

use super::panes::Resume;

/// How long `claude agents` and `claude stop` each get.
const LIMIT: Duration = Duration::from_secs(20);

/// One entry of `claude agents --json`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Running {
    /// The short id `claude stop` takes. Only a background session has one.
    id: Option<String>,
    kind: String,
    session_id: Option<String>,
    cwd: Option<String>,
}

/// Before `def` picks a conversation up in `cwd`: if that conversation runs
/// in the background, stop it there, and resume it by its id. Attaching
/// instead would leave it with the pane id it was started with, so its
/// state and the app's tools would still answer for a pane that is gone.
pub(super) fn take_back(def: &agents::AgentDef, program: &str, cwd: &str, resume: Resume) -> Result<Resume> {
    if def.id != "claude" || resume == Resume::No {
        return Ok(resume);
    }
    let session = resume.session().or_else(|| agents::newest_conversation(def.id, cwd));
    let Some(session) = session else { return Ok(resume) };
    Ok(match stop_in_background(program, cwd, &session)? {
        true => Resume::Restart { cwd: cwd.to_string(), session: Some(session) },
        false => resume,
    })
}

/// Whether `session` was running in the background, and is now stopped.
fn stop_in_background(program: &str, cwd: &str, session: &str) -> Result<bool> {
    let run = |args: &[&str]| {
        let mut cmd = Command::new(program);
        cmd.args(args).env_clear().envs(shellenv::user_env());
        if Path::new(cwd).is_dir() {
            cmd.current_dir(cwd);
        }
        crate::git::output_within(cmd, LIMIT)
    };
    // A CLI too old to list them has none to stop, and one that fails to
    // answer is no reason to refuse the resume: it says so itself.
    let Ok(Some(listed)) = run(&["agents", "--json"]) else { return Ok(false) };
    let Some(id) = in_background(&listed.stdout, cwd, session) else { return Ok(false) };
    let stopped = run(&["stop", &id])?;
    if !stopped.as_ref().is_some_and(|o| o.status.success()) {
        let why = stopped.map(|o| String::from_utf8_lossy(&o.stderr).trim().to_string()).unwrap_or_default();
        return Err(Error::Other(format!(
            "This conversation is running in Claude Code's background and did not stop. Run `claude stop {id}`, then resume. {why}"
        )));
    }
    Ok(true)
}

/// The short id of the background session holding `session` in `cwd`.
fn in_background(listed: &[u8], cwd: &str, session: &str) -> Option<String> {
    serde_json::from_slice::<Vec<Running>>(listed)
        .ok()?
        .into_iter()
        .find(|r| r.kind == "background" && r.session_id.as_deref() == Some(session) && r.cwd.as_deref() == Some(cwd))
        .and_then(|r| r.id)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// A `claude` that lists one background session and notes what it was
    /// asked to stop.
    fn fake_claude(dir: &Path, cwd: &str) -> String {
        let listed = format!(
            r#"[{{"kind":"interactive","sessionId":"s-2","cwd":"{cwd}"}},{{"kind":"background","id":"0941","sessionId":"s-1","cwd":"{cwd}"}}]"#
        );
        let script = dir.join("claude");
        let stopped = dir.join("stopped");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\nif [ \"$1\" = agents ]; then echo '{listed}'; else echo \"$2\" >> '{}'; fi\n",
                stopped.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        script.to_string_lossy().to_string()
    }

    #[test]
    fn a_conversation_in_the_background_is_stopped_and_resumed_by_its_id() {
        let dir = std::env::temp_dir().join(format!("vl-bg-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let cwd = dir.to_string_lossy().to_string();
        let program = fake_claude(&dir, &cwd);
        let claude = agents::find("claude").unwrap();
        let by_id = |id: &str| Resume::Restart { cwd: cwd.clone(), session: Some(id.into()) };

        assert_eq!(take_back(claude, &program, &cwd, by_id("s-1")).unwrap(), by_id("s-1"));
        assert_eq!(std::fs::read_to_string(dir.join("stopped")).unwrap(), "0941\n");

        // One in another pane, and a new conversation, stop nothing.
        take_back(claude, &program, &cwd, by_id("s-2")).unwrap();
        take_back(claude, &program, &cwd, Resume::No).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("stopped")).unwrap(), "0941\n");
        std::fs::remove_dir_all(&dir).ok();
    }
}
