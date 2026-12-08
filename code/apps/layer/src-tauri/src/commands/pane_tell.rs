//! One message to a running agent or chat, from the Henchman (HEN-4) or
//! from a chat (CHAT-9): the panes it is refused for are the same for both.

use std::path::Path;

use serde_json::{json, Value};

use crate::error::{Error, Result};
use crate::pty::{Activity, PaneKind};

use super::henchman::is_henchman;
use super::henchman_tools::pane_name;
use super::panes::{hand_over, typeable, CHAT_TASK_ID};
use super::AppState;

/// One message to a running agent or chat, marked as from `from`; one too
/// long to type is left in `file`, in its folder.
pub(crate) fn tell_from(state: &AppState, pane_id: &str, text: &str, from: &str, file: &str) -> Result<Value> {
    let info = state.ptys.info(pane_id)?;
    if is_henchman(&info) {
        return Err(Error::Other("that pane is you".into()));
    }
    if info.kind != PaneKind::Agent {
        return Err(Error::Other("that is a shell: pane_tell is for agents and chats".into()));
    }
    if !info.running {
        return Err(Error::Other(format!("{} has exited", pane_name(&info))));
    }
    // Typed into a permission question, a message picks one of its answers.
    if !info.acp && info.activity == Activity::Asking {
        return Err(Error::Other(format!(
            "{} is at a permission question, which only the user answers: tell them",
            pane_name(&info)
        )));
    }
    let text = format!("[villain-layer · from {from}] {text}");
    if info.task_id == CHAT_TASK_ID {
        let typed = if info.acp { text } else { typeable(Some(Path::new(&info.cwd)), file, &text)? };
        state.ptys.submit(pane_id, &typed)?;
    } else {
        let task = state.config.task(&info.task_id)?;
        hand_over(state, &task, pane_id, file, &text)?;
    }
    Ok(json!({ "told": pane_name(&info) }))
}
