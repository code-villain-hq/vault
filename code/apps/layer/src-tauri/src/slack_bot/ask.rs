//! An agent's question for the person (MCP-10), sent to the bot's owner in
//! Slack while the window is away (BOT-19): one direct message with Allow
//! for this task and Deny, changed to the answer once there is one, from
//! Slack, from the app or from nobody. Before, an agent driven from a phone
//! waited on a dialog in a window nobody was at.

use serde_json::{json, Value};

use super::Bot;
use crate::commands::Ask;
use crate::integrations::slack_bot::clip;

/// What an approval button carries back: the question's id, and the answer.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub id: u64,
    pub allow: bool,
}

impl Answer {
    pub fn value(&self) -> String {
        json!({ "approval": self.id, "allow": self.allow }).to_string()
    }

    /// None for any other button, a permission card's included.
    pub fn read(value: &str) -> Option<Answer> {
        let v: Value = serde_json::from_str(value).ok()?;
        Some(Answer { id: v.get("approval")?.as_u64()?, allow: v.get("allow")?.as_bool()? })
    }
}

/// Slack's markup takes `&`, `<` and `>` as its own.
fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn title(a: &Ask) -> String {
    if a.once {
        format!("{} wants to {}", a.who, a.what)
    } else {
        format!("{} in {} wants to {}", a.who, a.place, a.what)
    }
}

/// The message for `a`: the text a notification shows, and the blocks.
/// `settled` is the answer once there is one: allowed, denied, or None for
/// one nobody gave in time.
pub fn render(a: &Ask, settled: Option<Option<bool>>) -> (String, Value) {
    let head = title(a);
    let mut blocks = vec![
        json!({ "type": "section", "text": { "type": "mrkdwn", "text": format!(":raised_hand: *{}*", escaped(&head)) } }),
        json!({ "type": "context", "elements": [{ "type": "mrkdwn", "text": format!("`{}`", escaped(&clip(&a.detail, 400)).replace('`', "'")) }] }),
    ];
    match settled {
        None => {
            let allow = if a.once { "Allow once" } else { "Allow for this task" };
            blocks.push(json!({ "type": "actions", "elements": [
                { "type": "button", "action_id": format!("approval-{}-deny", a.id), "style": "danger",
                  "text": { "type": "plain_text", "text": "Deny" },
                  "value": Answer { id: a.id, allow: false }.value() },
                { "type": "button", "action_id": format!("approval-{}-allow", a.id),
                  "text": { "type": "plain_text", "text": allow },
                  "value": Answer { id: a.id, allow: true }.value() },
            ] }));
        }
        Some(said) => {
            let done = match said {
                Some(true) => ":white_check_mark: Allowed",
                Some(false) => ":no_entry_sign: Denied",
                None => ":hourglass: Not answered in ten minutes: refused",
            };
            blocks.push(json!({ "type": "section", "text": { "type": "mrkdwn", "text": done } }));
        }
    }
    (clip(&head, 300), Value::Array(blocks))
}

impl Bot {
    /// Ask the owner in Slack, when the bot is on. A failure is told in the
    /// message center; the dialog in the app still asks.
    pub fn ask_owner(&self, ask: Ask) {
        let Some(app) = self.app.get().cloned() else { return };
        let Some(api) = self.api() else { return };
        let owner = {
            use tauri::Manager;
            let state = app.state::<crate::commands::AppState>();
            state.config.with(|c| c.slack_bot.as_ref().filter(|b| b.enabled).map(|b| b.owner.clone()))
        };
        let Some(owner) = owner.filter(|o| !o.is_empty()) else { return };
        tauri::async_runtime::spawn(async move {
            use tauri::Manager;
            let state = app.state::<crate::commands::AppState>();
            let bot = &state.slack_bot;
            let (shown, blocks) = render(&ask, None);
            match api.post_direct(&owner, &shown, &blocks).await {
                Ok((channel, ts)) => {
                    bot.asks.lock().insert(ask.id, (ask, channel, ts));
                }
                Err(e) => bot.tell_error("Could not ask you in Slack".into(), e.to_string()),
            }
        });
    }

    /// The question was answered, anywhere, or nobody answered it: its
    /// message says so and loses its buttons.
    pub fn settle_ask(&self, id: u64, said: Option<bool>) {
        let Some((ask, channel, ts)) = self.asks.lock().remove(&id) else { return };
        let Some(api) = self.api() else { return };
        tauri::async_runtime::spawn(async move {
            let (shown, blocks) = render(&ask, Some(said));
            let _ = api.update_blocks(&channel, &ts, &shown, &blocks).await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(once: bool) -> Ask {
        Ask {
            id: 7,
            kind: "tickets".into(),
            who: "Claude Code".into(),
            place: "DT-22000".into(),
            what: "file, comment on or move tickets in Jira or GitHub".into(),
            detail: "subtasks_file".into(),
            once,
            at: 0,
        }
    }

    #[test]
    fn a_waiting_question_offers_deny_and_allow_for_the_task_and_names_both() {
        let (text, blocks) = render(&ask(false), None);
        assert!(text.starts_with("Claude Code in DT-22000 wants to file"), "{text}");
        let all = blocks.to_string();
        assert!(all.contains("Allow for this task"), "{all}");
        let buttons = blocks.as_array().unwrap().iter().find(|b| b["type"] == "actions").unwrap()["elements"]
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(Answer::read(buttons[0]["value"].as_str().unwrap()), Some(Answer { id: 7, allow: false }));
        assert_eq!(Answer::read(buttons[1]["value"].as_str().unwrap()), Some(Answer { id: 7, allow: true }));
    }

    #[test]
    fn a_caller_no_pane_owns_is_allowed_once_not_for_a_task() {
        let all = render(&ask(true), None).1.to_string();
        assert!(all.contains("Allow once") && !all.contains("for this task"), "{all}");
    }

    #[test]
    fn a_settled_question_says_how_and_loses_its_buttons() {
        for (said, word) in [(Some(true), "Allowed"), (Some(false), "Denied"), (None, "ten minutes")] {
            let all = render(&ask(false), Some(said)).1.to_string();
            assert!(!all.contains("\"actions\""), "{all}");
            assert!(all.contains(word), "{all}");
        }
    }

    #[test]
    fn a_permission_cards_button_is_not_read_as_an_approval() {
        let card = super::super::card::Click { room: "/chat/a".into(), entry: 1, option: "allow".into() };
        assert_eq!(Answer::read(&card.value()), None);
    }
}
