//! The user's answer to an agent's decision (HAND-5), given on a card
//! without opening the task. It goes to the agent that asked, about the
//! question it answers, or not at all.

use tauri::{AppHandle, Emitter};

use crate::error::{Error, Result};
use crate::hand_back::HandBack;
use crate::pty::{Activity, PtyManager};

use super::pane_tell::tell_from;
use super::AppState;

const MOVED_ON: &str = "It has moved on since it asked. Nothing was sent.";
/// An answer typed after it would be sent as one line with it.
const TYPED: &str = "Something is typed at its prompt already. Open it to send or clear that first.";
/// Nothing says when a terminal put back is ready for text, so an answer
/// typed into one could be lost as it starts.
const CLOSED: &str = "Open it to answer: its terminal has closed.";

/// Send `answer` to the agent that handed back `hand_id`. An agent that runs
/// as a conversation is picked up again first when it is not running.
#[tauri::command]
pub async fn answer_decision(app: AppHandle, pane_id: String, hand_id: String, answer: String) -> Result<()> {
    let handle = app.clone();
    let id = super::blocking(app.clone(), move |state| {
        let answer = answer.trim();
        if answer.is_empty() {
            return Err(Error::Other("An answer needs words.".into()));
        }
        let id = running(&handle, state, &pane_id, &hand_id)?;
        if state.ptys.typed_at(&id)? {
            return Err(Error::Other(TYPED.into()));
        }
        let mut asked = take(&state.ptys, &id, &hand_id)?;
        super::slack_replies_watch::settled(state, &id, &asked);
        let about = super::slack_replies::about(&asked);
        if about.is_some() && answer == super::slack_replies::KEEP {
            super::slack_replies::wait_on(&mut asked);
            super::hand_back::keep(state, &id, Some(asked))?;
            return Ok(id);
        }
        let text = [Some(message(&asked, answer)), about].into_iter().flatten().collect::<Vec<_>>().join("\n\n");
        if let Err(e) = tell_from(state, &id, &text, "the user", &file(&asked)) {
            // Still to be answered.
            super::hand_back::keep(state, &id, Some(asked))?;
            return Err(e);
        }
        super::hand_back::answered(state, &id, &asked.id)?;
        Ok(id)
    })
    .await?;
    let _ = app.emit("pty:activity", &id);
    Ok(())
}

/// How much of an agent's last words its card shows, and how many lines of a
/// terminal.
const SAID: usize = 1500;
const LINES: usize = 25;

/// What an agent that stopped last said, for its card (HAND-6): the end of
/// it, which is where it asks.
#[tauri::command]
pub async fn agent_said(app: AppHandle, pane_id: String) -> Result<String> {
    super::blocking(app, move |state| {
        let said = if state.ptys.info(&pane_id)?.acp {
            state.ptys.acp_with_bodies(&pane_id, |bodies| super::henchman_tools::last_turn(bodies).0)?
        } else {
            state.ptys.transcript(&pane_id, LINES)?
        };
        Ok(end_of(said.trim()))
    })
    .await
}

fn end_of(text: &str) -> String {
    match text.char_indices().rev().nth(SAID - 1) {
        Some((at, _)) if at > 0 => format!("…{}", &text[at..]),
        _ => text.to_string(),
    }
}

/// Send `words` to an agent that stopped, from its card (HAND-6).
#[tauri::command]
pub async fn tell_agent(app: AppHandle, pane_id: String, words: String) -> Result<()> {
    let id = pane_id.clone();
    super::blocking(app.clone(), move |state| {
        let words = words.trim();
        if words.is_empty() {
            return Err(Error::Other("An answer needs words.".into()));
        }
        let info = state.ptys.info(&id)?;
        // Typed to one at work or at a question of its own, it would land in that.
        if !matches!(info.activity, Activity::Done | Activity::Idle)
            || info.notice.is_some()
            || crate::hand_back::decides(&info)
        {
            return Err(Error::Other(MOVED_ON.into()));
        }
        if state.ptys.typed_at(&id)? {
            return Err(Error::Other(TYPED.into()));
        }
        if !info.acp && !state.ptys.takes_a_line(&id)? {
            return Err(Error::Other("It has only just started. Try again in half a minute.".into()));
        }
        let file = format!("{ANSWERS}{}.md", &uuid::Uuid::new_v4().to_string()[..8]);
        tell_from(state, &id, words, "the user", &file).map(|_| ())
    })
    .await?;
    let _ = app.emit("pty:activity", &pane_id);
    Ok(())
}

/// The pane to answer: the one that asked, or the one its conversation was
/// picked up in.
fn running(app: &AppHandle, state: &AppState, pane_id: &str, hand_id: &str) -> Result<String> {
    let Ok(info) = state.ptys.info(pane_id) else {
        // Not put back at launch (PANE-7): it waits, by its saved id.
        let saved = state.config.with(|c| {
            let asked = |h: &HandBack| h.id == hand_id;
            c.saved_panes
                .iter()
                .find(|p| p.id == pane_id && p.waiting && p.hand_back.as_ref().is_some_and(asked))
                .map(|p| p.acp)
        });
        return match saved {
            Some(true) => Ok(super::panes_restore::reopen_waiting_pane_inner(app, state, pane_id)?.id),
            Some(false) => Err(Error::Other(CLOSED.into())),
            None => Err(Error::Other(MOVED_ON.into())),
        };
    };
    if info.running {
        return Ok(info.id);
    }
    if !info.hand_back.as_ref().is_some_and(|h| h.id == hand_id) {
        return Err(Error::Other(MOVED_ON.into()));
    }
    if !info.acp {
        return Err(Error::Other(CLOSED.into()));
    }
    Ok(super::panes_restart::restart(app, state, pane_id)?.id)
}

/// Taken before it is sent, so a second click finds nothing to answer.
fn take(ptys: &PtyManager, id: &str, hand_id: &str) -> Result<HandBack> {
    ptys.take_hand_back(id, hand_id)?.ok_or_else(|| Error::Other(MOVED_ON.into()))
}

/// Where an answer too long to type is left for a terminal agent: a file for
/// each question, as two agents in one task may both be answered before
/// either has read its own.
fn file(asked: &HandBack) -> String {
    let id: String = asked.id.chars().take(8).collect();
    format!("{ANSWERS}{id}.md")
}

const ANSWERS: &str = "ANSWER-";

/// Whether a file in a task folder, by its path there, is such an answer.
pub(super) fn is_answer(rel: &str) -> bool {
    let named = rel.strip_prefix(ANSWERS).or_else(|| rel.strip_prefix(super::slack_replies::REPLIES));
    named.and_then(|r| r.strip_suffix(".md")).is_some_and(|id| id.len() == 8 && !id.contains('/'))
}

/// The question goes with the answer: the agent may have been told other
/// things since, and "the second one" means nothing without it.
fn message(asked: &HandBack, answer: &str) -> String {
    format!("You asked: \"{}\" The answer: {answer}", asked.text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use code_villain_time::Timestamp;

    fn decision() -> HandBack {
        let args = serde_json::json!({ "state": "decision", "text": "Old emails too?" });
        HandBack::from_args(&args, Timestamp::now()).unwrap()
    }

    fn agent(ptys: &PtyManager) -> String {
        use crate::pty::{PaneKind, SpawnOptions};
        let options = SpawnOptions {
            task_id: "t".into(),
            checkout_id: None,
            cwd: std::env::temp_dir().to_string_lossy().to_string(),
            kind: PaneKind::Agent,
            title: "claude".into(),
            program: "/bin/sh".into(),
            args: vec!["-c".into(), "sleep 5".into()],
            agent_id: Some("claude".into()),
            rows: None,
            cols: None,
            prompted: true,
            env: Vec::new(),
            title_activity: None,
            title_topic: None,
            spared: None,
        };
        ptys.spawn(tauri::test::mock_app().handle(), options).unwrap().id
    }

    #[test]
    fn a_long_turn_shows_its_end() {
        assert_eq!(end_of("Shall I?"), "Shall I?");
        let long = end_of(&format!("{}Shall I?", "é".repeat(2000)));
        assert!(long.starts_with("…é") && long.ends_with("Shall I?") && long.chars().count() == SAID + 1);
    }

    #[test]
    fn an_answer_carries_the_question_it_answers() {
        assert_eq!(message(&decision(), "Only new ones"), "You asked: \"Old emails too?\" The answer: Only new ones");
    }

    #[test]
    fn two_long_answers_in_one_task_are_left_in_two_files_that_go_with_it() {
        let (one, two) = (file(&decision()), file(&decision()));
        assert_ne!(one, two);
        assert!(is_answer(&one) && is_answer(&two) && !is_answer("ANSWER-to-everything.md"));
        let dir = std::env::temp_dir().join(format!("answers-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in [one.as_str(), "ANSWER-to-everything.md"] {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        crate::commands::panes::remove_generated(&dir);
        assert!(!dir.join(&one).exists() && dir.join("ANSWER-to-everything.md").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_question_is_answered_once_and_not_one_the_agent_moved_on_from() {
        let ptys = PtyManager::default();
        let id = agent(&ptys);
        let asked = decision();
        ptys.set_hand_back(&id, Some(asked.clone())).unwrap();
        let moved_on = |hand: &str| take(&ptys, &id, hand).unwrap_err().to_string();
        assert_eq!(moved_on(&decision().id), MOVED_ON, "an answer to an earlier question");
        assert_eq!(take(&ptys, &id, &asked.id).unwrap(), asked);
        assert_eq!(moved_on(&asked.id), MOVED_ON, "a second click");
        ptys.close(&id).unwrap();
    }
}
