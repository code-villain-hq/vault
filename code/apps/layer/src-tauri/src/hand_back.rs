//! What an agent says as it stops (HAND-1): done, waiting for someone, or a
//! decision only the user can make. Kept on its pane, and with the pane's
//! saved record, until the agent starts again.

use code_villain_time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Error, Result};
use crate::pty::{Activity, PaneInfo};

/// The most each part may hold, in characters. Longer is refused, not cut:
/// a question cut short can read as another question.
const TEXT: usize = 500;
const BACKGROUND: usize = 1200;
const WHY: usize = 300;
const LABEL: usize = 80;
const DETAIL: usize = 200;
/// The card picks one with the keys 1 to 4 (HAND-4).
const OPTIONS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandState {
    /// Nothing left to do.
    Done,
    /// Someone or something else is next: a reviewer, a reply, a release.
    Waiting,
    /// It cannot go on until the user answers.
    Decision,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandOption {
    pub label: String,
    #[serde(default)]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandBack {
    /// Names this one, so an answer cannot reach a later question (HAND-5).
    pub id: String,
    pub state: HandState,
    /// What was done, what it waits for, or the question.
    pub text: String,
    /// What the user needs to know to answer, who has not read the
    /// conversation.
    #[serde(default)]
    pub background: Option<String>,
    #[serde(default)]
    pub options: Vec<HandOption>,
    /// The option it would take, counted from 0.
    #[serde(default)]
    pub suggested: Option<usize>,
    #[serde(default)]
    pub why: Option<String>,
    pub at: Timestamp,
}

impl HandBack {
    /// From the tool's arguments; an error says what to put right.
    pub fn from_args(args: &Value, now: Timestamp) -> Result<Self> {
        let state = match args.get("state").and_then(Value::as_str) {
            Some("done") => HandState::Done,
            Some("waiting") => HandState::Waiting,
            Some("decision") => HandState::Decision,
            _ => return Err(refused("state is done, waiting or decision")),
        };
        let text = part(args, "text", TEXT)?.ok_or_else(|| refused("text is required"))?;
        let options = options(args)?;
        if state != HandState::Decision && !options.is_empty() {
            return Err(refused("options are for a decision"));
        }
        if options.len() == 1 || options.len() > OPTIONS {
            return Err(refused(&format!("options: give 2 to {OPTIONS}, or none for an answer in words")));
        }
        let suggested = match args.get("suggested").filter(|v| !v.is_null()) {
            None => None,
            Some(v) => Some(
                v.as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .and_then(|n| n.checked_sub(1))
                    .filter(|n| *n < options.len())
                    .ok_or_else(|| refused("suggested is the number of one of the options, from 1"))?,
            ),
        };
        Ok(HandBack {
            id: uuid::Uuid::new_v4().to_string(),
            state,
            text,
            background: part(args, "background", BACKGROUND)?,
            options,
            suggested,
            why: part(args, "why", WHY)?,
            at: now,
        })
    }
}

/// Whether this agent waits for a decision (HAND-1): looked at or not, it
/// is still the user's to make.
pub(crate) fn decides(p: &PaneInfo) -> bool {
    said(p) == Some(HandState::Decision) && matches!(p.activity, Activity::Done | Activity::Idle)
}

/// Whether it said it is done, or that someone else is next: nothing for
/// the user to do.
pub(crate) fn settled(p: &PaneInfo) -> bool {
    matches!(said(p), Some(HandState::Done | HandState::Waiting))
}

fn said(p: &PaneInfo) -> Option<HandState> {
    p.hand_back.as_ref().map(|h| h.state)
}

fn refused(why: &str) -> Error {
    Error::Other(format!("{why}. Nothing was handed back."))
}

/// One text, trimmed; None when missing or blank.
fn part(from: &Value, key: &str, most: usize) -> Result<Option<String>> {
    let Some(text) = from.get(key).and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty()) else {
        return Ok(None);
    };
    let n = text.chars().count();
    if n > most {
        return Err(refused(&format!("{key} is {n} characters, of at most {most}: say it shorter")));
    }
    Ok(Some(text.to_string()))
}

fn options(args: &Value) -> Result<Vec<HandOption>> {
    let Some(list) = args.get("options").and_then(Value::as_array) else { return Ok(Vec::new()) };
    list.iter()
        .map(|o| {
            // Some agents send plain words for an option with no detail.
            let label = match o.as_str() {
                Some(word) => part(&serde_json::json!({ "label": word }), "label", LABEL)?,
                None => part(o, "label", LABEL)?,
            };
            let label = label.ok_or_else(|| refused("each of options needs a label"))?;
            Ok(HandOption { label, detail: part(o, "detail", DETAIL)? })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn from(args: Value) -> std::result::Result<HandBack, String> {
        HandBack::from_args(&args, Timestamp::now()).map_err(|e| e.to_string())
    }

    #[test]
    fn a_question_nobody_could_answer_is_refused() {
        let two = json!([{ "label": "A" }, { "label": "B" }]);
        let five = json!([{ "label": "1" }, { "label": "2" }, { "label": "3" }, { "label": "4" }, { "label": "5" }]);
        let refused = |args: Value, names: &str| {
            let e = from(args).unwrap_err();
            assert!(e.contains(names), "{e}");
        };
        refused(json!({ "state": "decision", "text": " \n" }), "text");
        refused(json!({ "state": "maybe", "text": "Which?" }), "state");
        refused(json!({ "state": "decision", "text": "Which?", "options": [{ "label": "A" }] }), "options");
        refused(json!({ "state": "decision", "text": "Which?", "options": five }), "options");
        refused(json!({ "state": "decision", "text": "Which?", "options": two, "suggested": 3 }), "suggested");
        refused(json!({ "state": "decision", "text": "Which?", "options": two, "suggested": 0 }), "suggested");
        refused(json!({ "state": "decision", "text": "x".repeat(501) }), "text");
        refused(json!({ "state": "decision", "text": "Which?", "options": [{ "label": "A" }, {}] }), "label");
    }

    #[test]
    fn a_decision_may_have_no_options() {
        assert!(from(json!({ "state": "decision", "text": "What is it called?" })).unwrap().options.is_empty());
    }

    #[test]
    fn done_and_waiting_take_no_options() {
        for state in ["done", "waiting"] {
            let e = from(json!({ "state": state, "text": "It is.", "options": ["A", "B"] })).unwrap_err();
            assert!(e.contains("options"), "{e}");
        }
    }

    #[test]
    fn suggested_counts_from_one_for_the_agent() {
        let h = from(json!({ "state": "decision", "text": "Which?", "options": ["A", "B"], "suggested": 1 })).unwrap();
        assert_eq!(h.suggested, Some(0));
        assert_eq!(h.options[1].label, "B");
    }
}
