//! `hand_back` (HAND-1): an agent in a task says, as it stops, whether it is
//! done, waits for someone, or needs a decision. Most agents run in
//! terminals, whose last words Layer cannot read apart from the rest of the
//! screen, so they say it with a tool.

use code_villain_time::Timestamp;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::config::{AppConfig, SavedPane};
use crate::error::{Error, Result};
use crate::hand_back::HandBack;
use crate::mcp::{str_prop, tool};
use crate::pty::{PaneInfo, PaneKind, PtyManager};

use super::panes::CHAT_TASK_ID;
use super::AppState;

/// The section of a task's context file that says how to stop.
pub(super) const WHEN_YOU_STOP: &str = concat!(
    "## When you stop\n\n",
    "Each time you stop, call `hand_back` on the `villain-layer` MCP server as the last thing you ",
    "do. The user follows many tasks at once and sees only what you say there:\n\n",
    "- `done`: nothing is left for you. Say what was done.\n",
    "- `waiting`: someone other than the user, or something, is next, such as a colleague's review ",
    "or a check. Say who or what. For an answer in Slack give `slack_thread`: Layer reads it and ",
    "brings you the replies.\n",
    "- `decision`: the user is next. Their approval, their go-ahead, a merge or a release only ",
    "they can do, and an answer from them are all decisions, never `waiting`: `waiting` does not ",
    "reach them. They get your question as a card, and their answer comes to you.\n\n",
    "What the ticket, the code or plain sense settles is not a decision: settle it and go on. ",
    "Steps of your plan left are no reason to stop. The user has not read this conversation, so ",
    "give the background they need to answer, up to 4 options, and which you suggest and why.\n\n",
);

/// Whether `caller` is an agent at work in a task: a chat's turns end in an
/// answer to whoever is reading it.
pub(crate) fn hand_back_offered(ptys: &PtyManager, caller: Option<&str>) -> bool {
    caller.and_then(|id| ptys.info(id).ok()).is_some_and(|p| p.kind == PaneKind::Agent && p.task_id != CHAT_TASK_ID)
}

pub fn hand_back_tools(app: &AppHandle, caller: Option<&str>) -> Vec<Value> {
    if hand_back_offered(&app.state::<AppState>().ptys, caller) {
        hand_back_listed()
    } else {
        Vec::new()
    }
}

/// The tool, whoever asks: `mcp.rs`'s tests read it.
pub fn hand_back_listed() -> Vec<Value> {
    vec![tool(
        "hand_back",
        "Say why you are stopping, as the last thing in a turn: every time you stop work in this \
         task. `done`: nothing is left for you. `waiting`: someone other than the user, or something, \
         is next, such as a colleague's review; the user is not told. `decision`: the user is next: \
         their answer, approval, go-ahead or merge. They get your question as a card and their \
         answer comes to you. What the ticket, the code or plain sense settles \
         is not a decision: settle it and go on. The user has not read your conversation, so put \
         what they need to know in `background`.",
        json!({
            "state": { "type": "string", "enum": ["done", "waiting", "decision"] },
            "text": str_prop("What you did; or for whom or what you wait; or the question. One or two sentences"),
            "background": str_prop("For a decision: what the user needs to know to answer it"),
            "options": {
                "type": "array",
                "description": "For a decision: 2 to 4 answers to pick from. Leave out for one in words",
                "items": {
                    "type": "object",
                    "properties": {
                        "label": str_prop("The answer, in a few words"),
                        "detail": str_prop("What it leads to, if the label does not say"),
                    },
                    "required": ["label"],
                },
            },
            "suggested": { "type": "integer", "description": "The option you would take, counted from 1" },
            "why": str_prop("Why you would take it"),
            "slack_thread": str_prop(
                "For waiting on an answer in Slack: the link of the message you posted, or its channel's id and its \
                 ts with a space between. Layer sends you the replies. Not for a direct message"
            ),
        }),
        vec!["state", "text"],
    )]
}

pub fn hand_back_owns(name: &str) -> bool {
    name == "hand_back"
}

pub async fn hand_back_call(app: &AppHandle, args: Value, caller: Option<&str>) -> Result<Value> {
    let pane = caller.map(str::to_string);
    let id = super::blocking(app.clone(), move |state| {
        let id = pane
            .filter(|id| hand_back_offered(&state.ptys, Some(id)))
            .ok_or_else(|| Error::Other("hand_back is for an agent in a task. Say it to the user here.".into()))?;
        keep(state, &id, Some(HandBack::from_args(&args, Timestamp::now())?))?;
        Ok(id)
    })
    .await?;
    let _ = app.emit("pty:activity", &id);
    Ok(json!({ "told": true, "next": "End your turn now." }))
}

/// Set what a pane handed back, and its saved record with it, so a card is
/// still there after a restart.
pub(crate) fn keep(state: &AppState, pane_id: &str, hand_back: Option<HandBack>) -> Result<()> {
    state.ptys.set_hand_back(pane_id, hand_back.clone())?;
    save(state, pane_id, hand_back)
}

/// Give a pane put back at launch, or reopened, what its saved record held:
/// its loop, and why it had stopped.
pub(super) fn put_back_state(app: &AppHandle, state: &AppState, pane: &PaneInfo, saved: &SavedPane) {
    super::slack_replies_watch::moved(state, &saved.id, &pane.id);
    if saved.hand_back.is_some() {
        if let Err(e) = keep(state, &pane.id, saved.hand_back.clone()) {
            eprintln!("villain-layer: a pane's hand-back could not be put back: {e}");
        }
    }
    if let Some(kept) = &saved.on_loop {
        super::loops::resume_loop(app, state, pane, kept);
    }
}

pub(super) fn save(state: &AppState, pane_id: &str, hand_back: Option<HandBack>) -> Result<()> {
    let differs = |c: &AppConfig| c.saved_panes.iter().any(|p| p.id == pane_id && p.hand_back != hand_back);
    if !state.config.with(differs) {
        return Ok(());
    }
    state.config.update(|c| {
        for p in c.saved_panes.iter_mut().filter(|p| p.id == pane_id) {
            p.hand_back = hand_back.clone();
        }
    })
}

/// The question `hand_id` was answered: its saved record goes, and one the
/// agent has asked since stays.
pub(super) fn answered(state: &AppState, pane_id: &str, hand_id: &str) -> Result<()> {
    let named = |p: &SavedPane| p.id == pane_id && p.hand_back.as_ref().is_some_and(|h| h.id == hand_id);
    if !state.config.with(|c| c.saved_panes.iter().any(named)) {
        return Ok(());
    }
    state.config.update(|c| {
        for p in c.saved_panes.iter_mut().filter(|p| named(p)) {
            p.hand_back = None;
        }
    })
}

/// Drop from the saved records what agents have since moved on from: that
/// is seen under the pane's lock, where the config is not written.
pub(crate) fn sync_saved(state: &AppState, panes: &[(PaneInfo, bool)]) {
    for (p, _) in panes.iter().filter(|(p, _)| p.kind == PaneKind::Agent && p.running && p.hand_back.is_none()) {
        if let Err(e) = save(state, &p.id, None) {
            eprintln!("villain-layer: a finished hand-back could not be dropped: {e}");
        }
    }
}
