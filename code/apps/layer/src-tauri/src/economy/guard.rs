//! The loop guard (ECON-6, ECON-7, ECON-8), after TokenEconomizer's
//! `loopguard`: each turn's tool calls, read from the agent's own log as its
//! hooks post, for a turn going in circles: Claude Code's, Codex's and
//! Copilot CLI's, which post the same hooks. One redirect, through the
//! PostToolUse hook's answer; then the pane needs the person. Never a stop.

pub(crate) mod logs;
mod rules;
mod spiral;
mod tail;
mod turn;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};

use parking_lot::Mutex;
use tauri::{AppHandle, Manager};

use logs::Log;
pub(crate) use rules::Usual;
pub(crate) use spiral::Snapshot;
use tail::Tail;
use turn::{Act, Turn, Verdict};

/// What the judge is told, TokenEconomizer's `STUCK_JUDGE_WITH_NUDGE_SYSTEM`.
const JUDGE: &str = concat!(
    "You monitor an AI coding agent that is partway through ONE task in a software repo. ",
    "A cheap heuristic flagged its recent process as a possible UNPRODUCTIVE LOOP. Read the digest ",
    "of its RECENT actions and judge whether it is genuinely STUCK (repeating the same kind of ",
    "edit/test/failure with no progress toward green checks, unlikely to recover if it keeps going ",
    "the same way) versus still making real progress (changing failures, narrowing the problem, ",
    "exploring new hypotheses).\n\n",
    "Judge ONLY the workflow from the digest; do NOT infer the task's solution or which lines to ",
    "change. Favor SPARING (stuck=false) when there is any sign of progress; only return stuck=true ",
    "with high confidence for a clear, repetitive dead-end.\n",
    "When stuck is true, also write a SHORT redirect (2-4 sentences) addressed to the agent that: ",
    "(1) names the specific repetitive pattern you actually see in the digest; (2) proposes a ",
    "MATERIALLY DIFFERENT next step (a different file or root cause, re-reading the failing check's ",
    "expectation, verifying a new hypothesis before editing again).\n",
    "HARD CONSTRAINTS for \"nudge\": do NOT tell it to stop, give up, or reduce effort; only redirect. ",
    "Do NOT infer the solution, name line numbers, or reference any code you cannot see in the digest. ",
    "Set \"nudge\" to \"\" when stuck is false.\n",
    "Return ONLY a JSON object: {\"stuck\": bool, \"confidence\": <0.0-1.0>, \"reason\": \"<short>\", ",
    "\"nudge\": \"<redirect or empty>\"}.\n\nRecent process digest:\n",
);

/// One pane's watch.
#[derive(Default)]
struct Watch {
    tail: Option<Tail>,
    /// The log found for a session, so it is looked for once.
    found: Option<(String, PathBuf)>,
    turn: Option<Turn>,
    /// Which turn this is, so a late verdict reaches only its own.
    turn_id: u64,
    usual: Usual,
    /// Copilot CLI was given its facts with a prompt.
    told: bool,
}

static WATCHING: LazyLock<Mutex<HashMap<String, Arc<Mutex<Watch>>>>> = LazyLock::new(Default::default);

fn watch(pane: &str) -> Arc<Mutex<Watch>> {
    WATCHING.lock().entry(pane.to_string()).or_default().clone()
}

/// The pane is gone.
pub(crate) fn forget(pane: &str) {
    WATCHING.lock().remove(pane);
}

/// A guarded pane: an agent whose log the guard reads, in a terminal, not
/// held out, with the guard on, in repositories Layer knows.
struct Guarded {
    folder: PathBuf,
    agent: String,
    log: Log,
    cwd: String,
    repos: Vec<String>,
    session: Option<String>,
}

impl Guarded {
    /// Its session's log, looked for once per session.
    fn transcript(&self, w: &mut Watch) -> Option<PathBuf> {
        let session = self.session.as_ref()?;
        if let Some((s, path)) = &w.found {
            if s == session {
                return Some(path.clone());
            }
        }
        let path = self.log.path(&self.cwd, session)?;
        w.found = Some((session.clone(), path.clone()));
        Some(path)
    }
}

fn guarded(app: &AppHandle, pane: &str) -> Option<Guarded> {
    let state = app.try_state::<crate::commands::AppState>()?;
    let info = state.ptys.info(pane).ok()?;
    let spared = info.spared.as_ref()?;
    let agent = info.agent_id.clone()?;
    let log = Log::of(&agent)?;
    if !spared.guarded || spared.held_out || spared.repos.is_empty() {
        return None;
    }
    Some(Guarded {
        folder: state.config.folder().to_path_buf(),
        agent,
        log,
        cwd: info.cwd.clone(),
        repos: spared.repos.clone(),
        session: state.ptys.session(pane).ok().flatten(),
    })
}

/// Take one hook post. The hook's answer, when there is something to tell
/// the agent. Blocking: it reads the agent's log.
pub(crate) fn hook(app: &AppHandle, pane: &str, event: &str) -> Option<serde_json::Value> {
    let told = if event == "UserPromptSubmit" { copilot_facts(app, pane) } else { None };
    let said = guarded(app, pane).and_then(|g| Some(answer(g.log, event, &take(app, pane, &g, event)?)));
    said.or_else(|| Some(answer(Log::Copilot, event, &told?)))
}

/// Copilot CLI takes no system prompt on its command line, so its facts
/// (ECON-4) come with the pane's first prompt, as the hook's answer: it
/// keeps them for the rest of the session.
fn copilot_facts(app: &AppHandle, pane: &str) -> Option<String> {
    let state = app.try_state::<crate::commands::AppState>()?;
    let info = state.ptys.info(pane).ok()?;
    let told = info.spared.as_ref().map(|s| s.told.clone()).filter(|t| !t.is_empty())?;
    if info.agent_id.as_deref() != Some("copilot") || std::mem::replace(&mut watch(pane).lock().told, true) {
        return None;
    }
    Some(told)
}

fn take(app: &AppHandle, pane: &str, g: &Guarded, event: &str) -> Option<String> {
    let watch = watch(pane);
    let mut w = watch.lock();
    let transcript = g.transcript(&mut w);
    let log = g.log;
    let fresh = |w: &mut Watch, path: &PathBuf| {
        if w.tail.as_ref().map(Tail::path) != Some(path.as_path()) {
            w.tail = Some(Tail::at_end(path.clone(), log));
            true
        } else {
            false
        }
    };
    match event {
        "SessionStart" => w.tail = None,
        "UserPromptSubmit" => {
            w.turn = Some(Turn::default());
            w.turn_id += 1;
            w.usual = super::store::usual(&g.folder, &g.agent, &g.repos);
            if let Some(path) = &transcript {
                if !fresh(&mut w, path) {
                    if let Some(t) = w.tail.as_mut() {
                        t.skip();
                    }
                }
            }
            set_stuck(app, pane, None);
        }
        "PostToolUse" | "PostToolUseFailure" => {
            let path = transcript.as_ref()?;
            if w.turn.is_none() || fresh(&mut w, path) {
                return None;
            }
            let calls = w.tail.as_mut()?.read();
            let Watch { turn, usual, turn_id, .. } = &mut *w;
            let turn = turn.as_mut()?;
            let mut said = None;
            for call in &calls {
                match turn.fold(call, usual) {
                    Some(Act::Judge(digest)) => ask(app.clone(), pane.to_string(), *turn_id, turn.segment(), digest),
                    Some(Act::Redirect(text)) => said = Some(text),
                    Some(Act::Stuck(why)) => set_stuck(app, pane, Some(why)),
                    None => {}
                }
            }
            if said.is_some() {
                if let Some(state) = app.try_state::<crate::commands::AppState>() {
                    let _ = state.ptys.count_spared(pane, |s| s.redirects += 1);
                }
            }
            return said;
        }
        "Stop" => {
            let calls = w.tail.as_mut().map(Tail::read).unwrap_or_default();
            let usual = w.usual.clone();
            if let Some(mut turn) = w.turn.take() {
                for call in &calls {
                    let _ = turn.fold(call, &usual);
                }
                if turn.green() {
                    let _ = super::store::ended_green(&g.folder, &g.agent, &g.repos, turn.calls(), turn.snapshot());
                }
            }
        }
        _ => {}
    }
    None
}

/// Show the pane as stuck, or not, and say so to the window.
fn set_stuck(app: &AppHandle, pane: &str, why: Option<String>) {
    use tauri::Emitter;
    let Some(state) = app.try_state::<crate::commands::AppState>() else { return };
    let stuck = why.is_some();
    if state.ptys.set_stuck(pane, why).unwrap_or(false) {
        if stuck {
            let _ = state.ptys.count_spared(pane, |s| s.stuck += 1);
        }
        let _ = app.emit("pty:activity", pane);
    }
}

/// Ask the judge on a thread of its own; its verdict waits for the turn's
/// next call. A judge that fails could not tell.
fn ask(app: AppHandle, pane: String, turn_id: u64, segment: u32, digest: String) {
    std::thread::spawn(move || {
        let verdict = judge(&digest).unwrap_or_default();
        let watch = watch(&pane);
        let mut w = watch.lock();
        if w.turn_id == turn_id {
            if let Some(turn) = w.turn.as_mut() {
                turn.answered(segment, verdict);
            }
        }
        drop(app);
    });
}

fn judge(digest: &str) -> Option<Verdict> {
    let program = crate::shellenv::which("claude")?;
    let answer =
        crate::oneshot::oneshot_haiku(&program, std::env::temp_dir(), &format!("{JUDGE}{digest}"), |_| {}).ok()?;
    Some(verdict(&answer))
}

/// The judge's JSON, wherever it is in its answer. Anything it left out
/// reads as "could not tell".
fn verdict(answer: &str) -> Verdict {
    let (Some(from), Some(to)) = (answer.find('{'), answer.rfind('}')) else { return Verdict::default() };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(answer.get(from..=to).unwrap_or("")) else {
        return Verdict::default();
    };
    let stuck = v.get("stuck").and_then(serde_json::Value::as_bool);
    Verdict {
        stuck,
        confidence: v.get("confidence").and_then(serde_json::Value::as_f64).unwrap_or(0.0).clamp(0.0, 1.0),
        redirect: (stuck == Some(true))
            .then(|| {
                v.get("nudge").and_then(serde_json::Value::as_str).unwrap_or("").trim().chars().take(1200).collect()
            })
            .filter(|s: &String| !s.is_empty()),
    }
}

/// The hook's answer that tells the agent `text` after this call.
fn answer(log: Log, event: &str, text: &str) -> serde_json::Value {
    match log {
        // Copilot CLI 1.0.100 reads only a top-level `additionalContext`.
        Log::Copilot => serde_json::json!({ "additionalContext": text }),
        Log::Claude | Log::Codex => {
            serde_json::json!({ "hookSpecificOutput": { "hookEventName": event, "additionalContext": text } })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_verdict_is_read_from_the_judges_json_wherever_it_is() {
        let v = verdict("Sure.\n{\"stuck\": true, \"confidence\": 0.82, \"reason\": \"same test\", \"nudge\": \"Read the fixture.\"}");
        assert_eq!(v, Verdict { stuck: Some(true), confidence: 0.82, redirect: Some("Read the fixture.".into()) });
        assert_eq!(verdict("{\"stuck\": false, \"confidence\": 0.9, \"nudge\": \"x\"}").redirect, None);
        assert_eq!(verdict("no idea"), Verdict::default());
    }

    /// Replays a real transcript through the guard as five green turns of
    /// eight calls would see it, asking Haiku for real.
    #[test]
    #[ignore = "runs Claude Code: [LAYER_GUARD_AGENT=codex|copilot] LAYER_GUARD_TRANSCRIPT=<file.jsonl> cargo test --lib guard_on_a_real_transcript -- --ignored --nocapture"]
    fn guard_on_a_real_transcript() {
        let Ok(path) = std::env::var("LAYER_GUARD_TRANSCRIPT") else { return };
        let mut usual = Usual::default();
        for _ in 0..5 {
            usual.ended_green(8, Snapshot::default());
        }
        let mut turn = Turn::default();
        let log = std::env::var("LAYER_GUARD_AGENT").ok().and_then(|a| Log::of(&a)).unwrap_or(Log::Claude);
        for (i, call) in Tail::at_start(path.into(), log).read().iter().enumerate() {
            match turn.fold(call, &usual) {
                Some(Act::Judge(digest)) => {
                    println!("#{} judge:\n{digest}", i + 1);
                    let v = judge(&digest).unwrap_or_default();
                    println!("-> {v:?}\n");
                    turn.answered(turn.segment(), v);
                }
                Some(act) => println!("#{} {act:?}\n", i + 1),
                None => {}
            }
        }
        println!("{} calls, green: {}", turn.calls(), turn.green());
    }

    #[test]
    fn the_answer_is_additional_context_where_each_cli_reads_it() {
        for log in [Log::Claude, Log::Codex] {
            let a = answer(log, "PostToolUse", "Try another file.");
            assert_eq!(a["hookSpecificOutput"]["hookEventName"], "PostToolUse");
            assert_eq!(a["hookSpecificOutput"]["additionalContext"], "Try another file.");
        }
        assert_eq!(answer(Log::Copilot, "PostToolUse", "Try another file.")["additionalContext"], "Try another file.");
    }
}
