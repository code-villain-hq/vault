//! Plan, then build (ACP-23): a conversation plans on one model and builds
//! on another. While the agent's plan mode is on it runs on the plan model,
//! and is told to end its plan with the model it should be built on. When
//! the plan is put up for approval, that line picks the build model: the
//! preferred one, the plan model again for work that needs it, or a lighter
//! one. Outside a plan it runs on the preferred model, as Claude Code's own
//! `opusplan` does.
//!
//! Every change of model goes as one of the conversation's presets
//! (`State::presets`), so a prompt waits for it as the first prompt waits
//! for a launch's.

use serde_json::json;

use super::conn::{Conn, Effects, Question, Queued, State, Waiting};
use super::entry::{Body, Setting, SettingOption, ToolContent};

/// The value the pane's model picker shows for plan, then build: picked,
/// it turns it back on for this conversation.
pub const PLAN_BUILD: &str = "layer:plan-build";

/// Sent with the agent's own words of a prompt given while it plans, and
/// taken out of what a picked-up conversation replays (`read::user_words`).
pub(super) const TAG: &str = "layer-plan-build";

/// What a launch asks for (`Launch::plan_build`), models as the agent names
/// them.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanBuild {
    pub plan: String,
    pub build: String,
    pub light: Option<String>,
    /// The setting's category that says the agent plans, and its value then
    /// (`agents::Planning`).
    pub category: String,
    pub value: String,
    /// What leaves the plan mode for a build in a turn of its own; None for
    /// an agent that builds in the planning turn.
    pub leave: Option<String>,
}

/// Which model the plan asked to be built on.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Ask {
    Preferred,
    Stronger,
    Lighter,
}

/// A conversation's plan, then build, as it goes.
pub(super) struct Steer {
    cfg: PlanBuild,
    /// Off once the user picks a model in the pane, until they pick
    /// "Plan, then build" again.
    on: bool,
    /// The plan's pick, from when it was put up for approval until the next
    /// plan begins.
    pick: Option<Ask>,
    /// The plan was approved and the agent has not yet left its plan mode.
    leaving: bool,
    /// The plan was approved for an agent that builds in a turn of its own,
    /// which starts once the planning turn has ended.
    handoff: bool,
    /// The model last asked for: never asked for twice in a row, so an agent
    /// that refuses it, or names it differently once set, is left alone.
    asked: Option<String>,
}

impl Steer {
    pub(super) fn new(cfg: PlanBuild) -> Steer {
        Steer { cfg, on: true, pick: None, leaving: false, handoff: false, asked: None }
    }
}

fn model_setting(settings: &[Setting]) -> Option<&Setting> {
    settings.iter().find(|s| s.category.as_deref() == Some("model"))
}

fn planning(st: &State, cfg: &PlanBuild) -> bool {
    st.convo.settings.iter().any(|s| s.category.as_deref() == Some(cfg.category.as_str()) && s.current == cfg.value)
}

/// The model's name as the agent gives it, for what the user reads.
fn name_of(settings: &[Setting], value: &str) -> String {
    model_setting(settings)
        .and_then(|m| m.options.iter().find(|o| o.value == value))
        .map(|o| if o.name.is_empty() { o.value.clone() } else { o.name.clone() })
        .unwrap_or_else(|| value.to_string())
}

/// The question at `entry` is the plan's approval: it is about the
/// `switch_mode` tool call the agent made in this turn. Matched by title, as
/// the question takes its title from its tool call.
fn is_approval(st: &State, entry: usize) -> bool {
    let Some(Body::Question { title, .. }) = st.convo.entry(entry).map(|e| &e.body) else { return false };
    st.convo
        .recent()
        .filter(|e| e.index < entry)
        .find_map(|e| match &e.body {
            Body::Tool { tool, title: t, .. } if tool == "switch_mode" && t == title => Some(true),
            Body::User { .. } => Some(false),
            _ => None,
        })
        .unwrap_or(false)
}

/// The agent has put its plan up for approval, and it is still open.
fn approval_open(st: &State) -> bool {
    st.questions.iter().any(|q| is_approval(st, q.entry))
}

/// The `Build:` line the plan ends with, and why, from what the agent wrote
/// since the user last spoke: its words, or the plan in its approval.
fn asked(st: &State) -> Option<(Ask, String)> {
    for entry in st.convo.recent() {
        let texts: Vec<&str> = match &entry.body {
            Body::User { .. } => break,
            Body::Agent { text } => vec![text],
            Body::Tool { content, .. } => content
                .iter()
                .filter_map(|c| match c {
                    ToolContent::Text { text } => Some(text.as_str()),
                    ToolContent::Diff { .. } => None,
                })
                .collect(),
            _ => continue,
        };
        if let Some(found) = texts.iter().rev().find_map(|t| build_line(t)) {
            return Some(found);
        }
    }
    None
}

/// `Build: lighter — a two-line change`, and markdown around it.
fn build_line(text: &str) -> Option<(Ask, String)> {
    text.lines().rev().find_map(|line| {
        let line = line.trim().trim_start_matches(['*', '_', '`', '>', '-', ' ']);
        let rest = line.get(..6).filter(|h| h.eq_ignore_ascii_case("build:")).map(|_| &line[6..])?;
        let rest = rest.trim_start_matches(['*', '_', '`', ' ']);
        let word: String = rest.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
        let ask = match word.to_ascii_lowercase().as_str() {
            "preferred" => Ask::Preferred,
            "stronger" => Ask::Stronger,
            "lighter" => Ask::Lighter,
            _ => return None,
        };
        let why = rest[word.len()..].trim_start_matches(['*', '_', '`', ' ', '—', '–', '-', ':']).trim();
        Some((ask, why.to_string()))
    })
}

impl Steer {
    fn model_for(&self, ask: Option<Ask>) -> &str {
        match ask {
            Some(Ask::Stronger) => &self.cfg.plan,
            Some(Ask::Lighter) => self.cfg.light.as_deref().unwrap_or(&self.cfg.build),
            _ => &self.cfg.build,
        }
    }

    /// The plan is up for approval: read its pick, and say what it builds on.
    fn pick(&mut self, st: &mut State) {
        let found = asked(st);
        let ask = found.as_ref().map(|(a, _)| *a);
        let model = name_of(&st.convo.settings, self.model_for(ask));
        let said = match found {
            Some((Ask::Lighter, _)) if self.cfg.light.is_none() => {
                format!("Builds on {model}: the plan asks for a lighter model, and none is set in Settings → Agents.")
            }
            Some((_, why)) if !why.is_empty() => format!("Builds on {model}, as the plan asks: {why}"),
            Some(_) => format!("Builds on {model}, as the plan asks."),
            None => format!("Builds on {model}: the plan named no model to build on."),
        };
        st.convo.note(&said, false);
        self.pick = Some(ask.unwrap_or(Ask::Preferred));
    }
}

/// After everything the conversation handles: move it to the model its
/// planning calls for, or start the build an approval ended a turn for.
pub(super) fn steer(conn: &Conn, st: &mut State, fx: &mut Effects) {
    let Some(mut s) = st.steer.take() else { return };
    follow(conn, st, fx, &mut s);
    st.steer = Some(s);
}

fn follow(conn: &Conn, st: &mut State, fx: &mut Effects, s: &mut Steer) {
    let presetting = !st.presets.is_empty() || st.waiting.values().any(|w| matches!(w, Waiting::Preset(_)));
    if !s.on || !st.ready || st.session.is_none() || presetting {
        return;
    }
    if s.handoff {
        if !st.busy {
            s.handoff = false;
            build_apart(conn, st, fx, s);
        }
        return;
    }
    let planning = planning(st, &s.cfg);
    if !planning {
        s.leaving = false;
        // The build is over: outside a plan, the preferred model again.
        if !st.busy {
            s.pick = None;
        }
    }
    let approving = planning && (s.leaving || approval_open(st));
    if planning && !approving {
        s.pick = None;
    } else if approving && s.pick.is_none() {
        s.pick(st);
    }
    let want = if planning && !approving { s.cfg.plan.clone() } else { s.model_for(s.pick).to_string() };
    let Some(model) = model_setting(&st.convo.settings) else { return };
    let offered = model.options.iter().any(|o| o.value == want);
    if model.current == want || !offered || s.asked.as_deref() == Some(want.as_str()) {
        return;
    }
    s.asked = Some(want.clone());
    st.presets.push_back(("model".into(), want));
    conn.set_preset(st, fx);
}

/// Ends the plan mode, moves to the build model and asks for the build: for
/// an agent whose build keeps the planning turn's model.
fn build_apart(conn: &Conn, st: &mut State, fx: &mut Effects, s: &mut Steer) {
    let Some(leave) = s.cfg.leave.clone() else { return };
    let model = s.model_for(s.pick).to_string();
    s.asked = Some(model.clone());
    st.presets.extend([(s.cfg.category.clone(), leave), ("model".into(), model)]);
    st.queue.push_front(Queued { text: "Build the plan.".into(), images: Vec::new(), entry: None });
    if !conn.set_preset(st, fx) {
        conn.next_prompt(st, fx);
    }
}

/// The user answered `q` with `option`. True when it was the plan's
/// approval for an agent that builds in a turn of its own, and so answered
/// here: the planning turn is stopped instead, and the build follows it
/// (`build_apart`). Codex builds on the planning turn's model whatever it is
/// switched to, before the answer or after it.
pub(super) fn approve(st: &mut State, fx: &mut Effects, q: &Question, option: &str) -> bool {
    let Some(mut s) = st.steer.take() else { return false };
    let approval = s.on && planning(st, &s.cfg) && is_approval(st, q.entry);
    let allows = st.convo.entry(q.entry).is_some_and(|e| match &e.body {
        Body::Question { options, .. } => options.iter().any(|o| o.id == option && o.kind.starts_with("allow")),
        _ => false,
    });
    let mut answered = false;
    if approval && allows {
        s.leaving = true;
        if let (Some(_), Some(session)) = (&s.cfg.leave, st.session.clone()) {
            fx.send.push(json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": session } }));
            fx.send.push(json!({ "jsonrpc": "2.0", "id": q.rpc, "result": { "outcome": { "outcome": "cancelled" } } }));
            st.convo.answered(q.entry, option);
            s.handoff = true;
            answered = true;
        }
    } else if approval {
        // Sent back to planning: the next approval picks again.
        s.pick = None;
    }
    st.steer = Some(s);
    answered
}

/// What goes with a prompt given while the agent plans: how to end the plan.
pub(super) fn instruction(st: &State) -> Option<String> {
    let s = st.steer.as_ref().filter(|s| s.on && planning(st, &s.cfg))?;
    let name = |v: &str| name_of(&st.convo.settings, v);
    let lighter = match &s.cfg.light {
        Some(light) => format!("\nBuild: lighter — to build on {}, for small, mechanical work", name(light)),
        None => String::new(),
    };
    Some(format!(
        "<{TAG}>\nLayer builds an approved plan on a model the plan picks. End the plan with one line of its own, \
         and after the dash, in a few words, why:\nBuild: preferred — to build on {build}, for most work\n\
         Build: stronger — to stay on {plan}, for subtle, risky or far-reaching work{lighter}\n</{TAG}>",
        build = name(&s.cfg.build),
        plan = name(&s.cfg.plan),
    ))
}

/// The user picked a model in the pane. True when it was "Plan, then
/// build", which is Layer's to turn on, not the agent's; any other model
/// turns it off for this conversation.
pub(super) fn chosen(st: &mut State, setting: &str, value: &str) -> bool {
    let is_model = model_setting(&st.convo.settings).is_some_and(|m| m.id == setting);
    let Some(s) = st.steer.as_mut().filter(|_| is_model) else { return value == PLAN_BUILD };
    s.on = value == PLAN_BUILD;
    s.asked = None;
    s.handoff = false;
    s.on
}

/// The settings as the pane shows them: the model's with "Plan, then build"
/// among its choices, and chosen while it is on.
pub(super) fn shown(st: &State) -> Vec<Setting> {
    let mut settings = st.convo.settings.clone();
    let Some(s) = &st.steer else { return settings };
    let names = (name_of(&settings, &s.cfg.plan), name_of(&settings, &s.cfg.build));
    let Some(model) = settings.iter_mut().find(|x| x.category.as_deref() == Some("model")) else { return settings };
    let now = model.options.iter().find(|o| o.value == model.current).map(|o| o.name.clone());
    let name = match (s.on, now) {
        (true, Some(now)) if !now.is_empty() => format!("Plan, then build · now {now}"),
        _ => "Plan, then build".to_string(),
    };
    model.options.insert(
        0,
        SettingOption {
            value: PLAN_BUILD.into(),
            name,
            description: Some(format!("Plans on {}, builds on {} or the model the plan asks for", names.0, names.1)),
        },
    );
    if s.on {
        model.current = PLAN_BUILD.into();
    }
    settings
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::Receiver;

    use serde_json::Value;

    use crate::acp::{Launch, Pane, Pick};
    use crate::pty::Activity;

    struct Quiet;

    impl Pane for Quiet {
        fn report(&self, _: Activity) {}
        fn print(&self, _: &str) {}
        fn changed(&self) {}
        fn topic(&self, _: String) {}
        fn session(&self, _: &str) {}
        fn failed(&self, _: &str) {}
        fn exited(&self, _: Option<i32>) {}
    }

    fn sent(rx: &Receiver<String>) -> Vec<Value> {
        rx.try_iter().map(|l| serde_json::from_str(&l).unwrap()).collect()
    }

    fn reply(c: &Conn, id: &Value, result: Value) {
        c.handle_line(&json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string());
    }

    fn update(c: &Conn, update: Value) {
        c.handle_line(&json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "s-1", "update": update } }).to_string());
    }

    fn settings(category: &str, mode: &str, model: &str) -> Value {
        json!([
            { "id": category, "name": "Mode", "category": category, "type": "select", "currentValue": mode,
              "options": [{ "value": "default", "name": "Default" }, { "value": "plan", "name": "Plan" }] },
            { "id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": model,
              "options": [{ "value": "default", "name": "Default" }, { "value": "opus", "name": "Opus" },
                          { "value": "sonnet", "name": "Sonnet" }, { "value": "haiku", "name": "Haiku" }] }
        ])
    }

    fn plan_build(category: &str, leave: Option<&str>) -> PlanBuild {
        PlanBuild {
            plan: "opus".into(),
            build: "sonnet".into(),
            light: Some("haiku".into()),
            category: category.into(),
            value: "plan".into(),
            leave: leave.map(str::to_string),
        }
    }

    /// Open, on the build model as the launch's preset asks, in `category`'s
    /// plan mode already.
    fn planning(category: &str, leave: Option<&str>) -> (Conn, Receiver<String>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let launch = Launch {
            mcp: None,
            pick: Pick::New,
            prompt: None,
            presets: vec![("model".into(), "sonnet".into())],
            meta: None,
            plan_build: Some(plan_build(category, leave)),
            on_session: None,
        };
        let c = Conn::new(launch, "/work", "pane-1", tx);
        c.begin(Box::new(Quiet));
        reply(&c, &sent(&rx)[0]["id"], json!({ "agentCapabilities": {} }));
        reply(
            &c,
            &sent(&rx)[0]["id"],
            json!({ "sessionId": "s-1", "configOptions": settings(category, "default", "default") }),
        );
        let set = sent(&rx);
        assert_eq!((set.len(), set[0]["params"]["value"].as_str()), (1, Some("sonnet")), "{set:?}");
        reply(&c, &set[0]["id"], json!({ "configOptions": settings(category, "default", "sonnet") }));
        assert!(sent(&rx).is_empty(), "on the model it builds on, nothing more to ask");
        c.set(category, "plan").unwrap();
        let set = sent(&rx);
        reply(&c, &set[0]["id"], json!({ "configOptions": settings(category, "plan", "sonnet") }));
        let set = sent(&rx);
        assert_eq!(
            (set.len(), set[0]["params"]["configId"].as_str(), set[0]["params"]["value"].as_str()),
            (1, Some("model"), Some("opus")),
            "it plans on the plan model: {set:?}"
        );
        reply(&c, &set[0]["id"], json!({ "configOptions": settings(category, "plan", "opus") }));
        (c, rx)
    }

    /// The agent puts up `plan` for approval, as Claude's adapter does: a
    /// `switch_mode` tool call with the plan, and a question about it.
    fn put_up(c: &Conn, plan: &str) {
        update(
            c,
            json!({ "sessionUpdate": "tool_call", "toolCallId": "t-plan", "title": "Approve Plan", "kind": "switch_mode",
            "status": "pending", "content": [{ "type": "content", "content": { "type": "text", "text": plan } }] }),
        );
        c.handle_line(
            &json!({ "jsonrpc": "2.0", "id": "q1", "method": "session/request_permission", "params": {
            "sessionId": "s-1", "toolCall": { "toolCallId": "t-plan", "title": "Approve Plan", "kind": "switch_mode" },
            "options": [{ "optionId": "exit-plan-default", "name": "Yes", "kind": "allow_once" },
                        { "optionId": "reject", "name": "No, keep planning", "kind": "reject_once" }] } })
            .to_string(),
        );
    }

    fn question(c: &Conn) -> usize {
        c.view(None).changes.entries.iter().rev().find(|e| matches!(e.body, Body::Question { .. })).unwrap().index
    }

    fn notes(c: &Conn) -> String {
        format!(
            "{:?}",
            c.view(None).changes.entries.iter().filter(|e| matches!(e.body, Body::Note { .. })).collect::<Vec<_>>()
        )
    }

    #[test]
    fn the_build_line_is_read_with_its_reason_and_the_markdown_around_it() {
        let plan = "## Plan\n1. Add it.\n\n**Build:** lighter — a two-line change\n";
        assert_eq!(build_line(plan), Some((Ask::Lighter, "a two-line change".into())));
        assert_eq!(
            build_line("Build: stronger - touches the locking"),
            Some((Ask::Stronger, "touches the locking".into()))
        );
        assert_eq!(build_line("build: Preferred"), Some((Ask::Preferred, String::new())));
        assert_eq!(build_line("Build: whatever you like"), None);
        assert_eq!(build_line("Rebuild: lighter"), None);
    }

    #[test]
    fn a_prompt_given_while_planning_says_how_to_end_the_plan_and_only_then() {
        let (c, rx) = planning("mode", None);
        c.prompt("Add a subtract function").unwrap();
        let prompt = &sent(&rx)[0]["params"]["prompt"];
        assert_eq!(prompt[0]["text"], "Add a subtract function");
        let how = prompt[1]["text"].as_str().unwrap();
        assert!(how.starts_with("<layer-plan-build>") && how.contains("Build: lighter — to build on Haiku"), "{how}");
        assert_eq!(super::super::read::user_words(&format!("Add it{how}")), "Add it", "a replay leaves it out");
        let shown = c.view(None).changes.entries;
        assert!(!format!("{shown:?}").contains("layer-plan-build"), "the user's entry is what they wrote");
    }

    #[test]
    fn an_approved_plan_builds_on_the_model_it_asks_for_in_the_same_turn() {
        let (c, rx) = planning("mode", None);
        c.prompt("Add a subtract function").unwrap();
        let _prompt = sent(&rx);
        put_up(&c, "1. Add subtract.\n\nBuild: lighter — a two-line change");
        let set = sent(&rx);
        assert_eq!(set[0]["params"]["value"], "haiku", "switched as the plan is put up: {set:?}");
        assert!(notes(&c).contains("Builds on Haiku, as the plan asks: a two-line change"), "{}", notes(&c));
        reply(&c, &set[0]["id"], json!({ "configOptions": settings("mode", "plan", "haiku") }));
        c.answer(question(&c), "exit-plan-default").unwrap();
        let answer = sent(&rx);
        assert_eq!(answer[0]["result"]["outcome"]["optionId"], "exit-plan-default");
        update(&c, json!({ "sessionUpdate": "current_mode_update", "currentModeId": "default" }));
        assert!(sent(&rx).is_empty(), "the build runs on in the same turn, on Haiku");
    }

    #[test]
    fn a_plan_sent_back_plans_on_the_plan_model_again() {
        let (c, rx) = planning("mode", None);
        c.prompt("Add it").unwrap();
        let _prompt = sent(&rx);
        put_up(&c, "Build: stronger — it touches the locking");
        let set = sent(&rx);
        assert!(set.is_empty(), "stronger is the plan model, which it is on: {set:?}");
        assert!(notes(&c).contains("Builds on Opus, as the plan asks: it touches the locking"));
        c.answer(question(&c), "reject").unwrap();
        assert_eq!(sent(&rx)[0]["result"]["outcome"]["optionId"], "reject");
        put_up(&c, "Build: preferred");
        assert_eq!(sent(&rx)[0]["params"]["value"], "sonnet", "picked again for the next plan");
    }

    #[test]
    fn a_plan_with_no_build_line_builds_on_the_preferred_model_and_says_so() {
        let (c, rx) = planning("mode", None);
        c.prompt("Add it").unwrap();
        let _prompt = sent(&rx);
        put_up(&c, "1. Add it.");
        assert_eq!(sent(&rx)[0]["params"]["value"], "sonnet");
        assert!(notes(&c).contains("the plan named no model"));
    }

    /// Codex keeps the planning turn's model for the build, however it is
    /// switched: its approval stops the turn, and the build is a new one.
    #[test]
    fn an_agent_that_builds_on_the_planning_model_gets_the_build_in_a_turn_of_its_own() {
        let (c, rx) = planning("collaboration_mode", Some("default"));
        c.prompt("Add it").unwrap();
        let prompt = sent(&rx).remove(0);
        put_up(&c, "Build: lighter — tiny");
        let set = sent(&rx);
        reply(&c, &set[0]["id"], json!({ "configOptions": settings("collaboration_mode", "plan", "haiku") }));
        c.answer(question(&c), "exit-plan-default").unwrap();
        let out = sent(&rx);
        assert_eq!(out[0]["method"], "session/cancel");
        assert_eq!(out[1]["result"]["outcome"]["outcome"], "cancelled");
        assert_eq!(out.len(), 2, "{out:?}");
        reply(&c, &prompt["id"], json!({ "stopReason": "cancelled" }));
        let set = sent(&rx);
        assert_eq!(
            (set.len(), set[0]["params"]["configId"].as_str(), set[0]["params"]["value"].as_str()),
            (1, Some("collaboration_mode"), Some("default")),
            "{set:?}"
        );
        reply(&c, &set[0]["id"], json!({ "configOptions": settings("collaboration_mode", "default", "haiku") }));
        let build = sent(&rx);
        assert_eq!(build[0]["method"], "session/prompt", "already on Haiku: {build:?}");
        assert_eq!(build[0]["params"]["prompt"][0]["text"], "Build the plan.");
        assert_eq!(build[0]["params"]["prompt"].as_array().map(Vec::len), Some(1), "no plan instruction");
        reply(&c, &build[0]["id"], json!({ "stopReason": "end_turn" }));
        assert_eq!(sent(&rx)[0]["params"]["value"], "sonnet", "after the build, the preferred model again");
    }

    #[test]
    fn picking_a_model_turns_it_off_and_picking_plan_then_build_turns_it_back_on() {
        let (c, rx) = planning("mode", None);
        let model = |c: &Conn| c.view(None).settings.into_iter().find(|s| s.id == "model").unwrap();
        assert_eq!(model(&c).current, PLAN_BUILD);
        assert_eq!(model(&c).options[0].name, "Plan, then build · now Opus");
        c.set("model", "sonnet").unwrap();
        let set = sent(&rx);
        assert_eq!(set[0]["params"]["value"], "sonnet");
        reply(&c, &set[0]["id"], json!({ "configOptions": settings("mode", "plan", "sonnet") }));
        assert!(sent(&rx).is_empty(), "left on Sonnet, though it plans");
        assert_eq!(model(&c).current, "sonnet");
        c.prompt("Add it").unwrap();
        assert_eq!(sent(&rx)[0]["params"]["prompt"].as_array().map(Vec::len), Some(1), "no instruction when off");
        c.set("model", PLAN_BUILD).unwrap();
        let set = sent(&rx);
        assert_eq!(set[0]["params"]["value"], "opus", "nothing named layer:… goes to the agent: {set:?}");
    }
}
