//! Restarting an agent in place on its own conversation (PANE-14).

use std::path::PathBuf;

use tauri::{AppHandle, Emitter};

use crate::agents;
use crate::error::{Error, Result};
use crate::pty::PaneInfo;
use crate::shellenv;

use super::panes::{open_chat, start_agent, Resume, CHAT_TASK_ID};
use super::panes_restore::saved_session;
use super::AppState;

/// Stop an agent and start it again where it was, on the same conversation
/// (PANE-14): how a CLI that updated itself gets to run its new version, and
/// how one that exited is picked back up. Off the command thread: stopping
/// waits up to five seconds for the agent to save.
#[tauri::command]
pub async fn restart_pane(app: AppHandle, pane_id: String) -> Result<PaneInfo> {
    let handle = app.clone();
    super::blocking(app, move |state| restart(&handle, state, &pane_id)).await
}

pub(crate) fn restart(app: &AppHandle, state: &AppState, id: &str) -> Result<PaneInfo> {
    let old = state.ptys.info(id)?;
    // Over ACP the conversation is picked up by its id, whatever the CLI
    // (ACP-9).
    let def = old
        .agent_id
        .as_deref()
        .and_then(agents::find)
        .filter(|d| if old.acp { d.acp.is_some() } else { d.resume_args.is_some() })
        .ok_or_else(|| {
            Error::Other(format!("{} cannot pick its conversation back up, so a restart would lose it.", old.title))
        })?;
    // Checked before it is stopped: stopped, then not started, is the one
    // way this loses an agent.
    let program = match (old.acp, def.acp) {
        (true, Some(cmd)) => cmd.program,
        _ => def.program,
    };
    shellenv::which(program).ok_or_else(|| Error::NotFound(format!("{program} is not on your PATH")))?;
    // Stopped before its agent named its conversation, it goes back to the
    // one it was opened on (ACP-9), which its saved record keeps.
    let session = state.ptys.session(id)?.or_else(|| state.config.with(|c| saved_session(&c.saved_panes, id)));
    let saved = may_have_saved(def, &old.cwd);
    let resume = on_restart(old.cwd.clone(), session, old.acp, saved);
    let session = resume.session();
    // Without its id, `--continue` takes the folder's newest conversation,
    // and another agent there may be the one writing it.
    let shared = resume != Resume::No
        && state
            .ptys
            .list(None)
            .into_iter()
            .any(|p| p.id != id && p.running && p.agent_id == old.agent_id && p.cwd == old.cwd);
    if session.is_none() && shared && !old.acp {
        return Err(Error::Other(format!(
            "Another {} is open in this folder, and this one never said which conversation it is in, so a restart could pick up the other's.",
            def.name,
        )));
    }

    // Stopped first, so its transcript is saved before the CLI reads it back.
    state.ptys.close(id)?;
    let agent_id = def.id.to_string();
    let started = if old.task_id == CHAT_TASK_ID {
        open_chat(app, state, agent_id, None, Some(PathBuf::from(&old.cwd)), resume, old.acp)
    } else {
        start_agent(
            app,
            state,
            old.task_id.clone(),
            agent_id,
            old.checkout_id.clone(),
            None,
            resume,
            None,
            None,
            old.acp,
        )
    };
    let _ = state.config.update(|c| match &started {
        Ok(_) => c.saved_panes.retain(|p| p.id != id),
        // Not lost: it waits to be reopened, as one a launch did not put
        // back does (PANE-7).
        Err(_) => c.saved_panes.iter_mut().filter(|p| p.id == id).for_each(|p| p.waiting = true),
    });
    if started.is_err() {
        let _ = app.emit("panes:waiting", ());
    }
    let pane = started?;
    state.ptys.keep_place(&pane.id, old.started_at)?;
    super::slack_replies_watch::moved(state, &old.id, &pane.id);
    if old.hand_back.is_some() {
        super::hand_back::keep(state, &pane.id, old.hand_back)?;
    }
    state.ptys.info(&pane.id)
}

/// Whether `def` may have a conversation in `cwd` to pick up.
fn may_have_saved(def: &agents::AgentDef, cwd: &str) -> bool {
    agents::resumes_unseen(def.id) || agents::resumable(cwd).iter().any(|r| r.agent_id == def.id)
}

/// How a restarted agent picks its conversation up (PANE-14). An agent that
/// exited before it saved any conversation has none: `--continue` then only
/// said "No conversation found to continue" and exited, every time Resume
/// was pressed. It starts a new one instead, as a new agent would.
fn on_restart(cwd: String, session: Option<String>, acp: bool, saved: bool) -> Resume {
    if session.is_none() && !acp && !saved {
        return Resume::No;
    }
    Resume::Restart { cwd, session }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_that_saved_no_conversation_starts_a_new_one_on_resume() {
        assert_eq!(on_restart("/t".into(), None, false, false), Resume::No);
    }

    #[test]
    fn an_agent_with_a_conversation_resumes_it() {
        let by_id = Resume::Restart { cwd: "/t".into(), session: Some("s-1".into()) };
        assert_eq!(on_restart("/t".into(), Some("s-1".into()), false, false), by_id);
        let newest = Resume::Restart { cwd: "/t".into(), session: None };
        assert_eq!(on_restart("/t".into(), None, false, true), newest);
        // Over ACP the agent lists its own conversations (ACP-9).
        assert_eq!(on_restart("/t".into(), None, true, false), newest);
    }

    #[test]
    fn codex_resumes_its_newest_conversation_though_the_app_cannot_see_it() {
        assert!(agents::resumes_unseen("codex") && !agents::resumes_unseen("claude"));
        // Nothing to resume at all.
        assert!(!agents::resumes_unseen("gemini"));
        let nowhere = "/nowhere/villain-layer-no-such-folder";
        assert!(may_have_saved(agents::find("codex").unwrap(), nowhere));
        assert!(!may_have_saved(agents::find("claude").unwrap(), nowhere));
    }
}
