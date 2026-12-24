//! The app's look, its banners, and how its terminals behave: Settings →
//! Appearance, Notifications and Agents.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::yes;

/// The reviewer's and the verifiers' models when none is chosen (REVW-31).
pub const REVIEW_MODEL: &str = "opus";
pub const VERIFY_MODEL: &str = "sonnet";

/// `model` if `claude --model` can be given it as it is, else `fallback`.
/// It reaches a command line: one starting with `-` would be read as a flag.
pub fn model_or(model: &str, fallback: &str) -> String {
    let model = model.trim();
    let fits = !model.is_empty()
        && !model.starts_with('-')
        && model.len() <= 80
        && model.chars().all(|c| c.is_ascii_alphanumeric() || "-._[]".contains(c));
    if fits { model } else { fallback }.to_string()
}

/// Presentation preferences. Terminal text scales separately from the chrome,
/// because xterm measures its own cell grid and a page zoom would fight it.
///
/// Every field defaults, the struct as a whole: one missing field without
/// its own default made the whole config unreadable, and the app started
/// with no tasks.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UiPrefs {
    pub scale: f32,
    /// The app's colours (SET-5): a palette `THEMES` names, or "system" for
    /// the Mac's own appearance, followed as it changes. Nightshade's night
    /// by default, the studio's theme. "dark" and "light", the names before
    /// Nightshade, read as its night and day.
    #[serde(default = "crate::theme::night", deserialize_with = "crate::theme::saved_name")]
    pub theme: String,
    pub terminal_font_size: u16,
    /// Reading text: an agent's conversation over ACP (ACP-15), which is the
    /// app's own page and not a terminal, and a review's sentences (REVW-19).
    pub conversation_font_size: u16,
    /// Put back the panes that were open when the app last closed, resuming
    /// each agent's conversation where its CLI can.
    #[serde(default = "yes")]
    pub restore_panes: bool,
    /// How many panes may run at once (PANE-2): 32, raised for someone who
    /// runs more agents than that, up to `pty::MAX_PANES`. A ceiling either
    /// way; `PtyManager::set_limit` keeps it between the two.
    pub pane_limit: usize,
    /// Answer Claude Code's workspace-trust dialog for folders this app made,
    /// so a new task or chat starts working instead of waiting on a question.
    #[serde(default = "yes")]
    pub trust_agent_dirs: bool,
    /// Move the ticket into progress when a task is started for it, so the
    /// board and this app do not disagree about what is being worked on.
    #[serde(default = "yes")]
    pub sync_jira_status: bool,
    /// A banner when a review is requested or a ticket is assigned, and only
    /// while the window is in the background. On by default: the first sweep
    /// after launch is silent, so turning the app on does not announce the
    /// queue that was already waiting.
    #[serde(default = "yes")]
    pub system_notifications: bool,
    /// A banner when an agent stops to wait on you — gone quiet, asking to
    /// trust its folder, out of budget, or exited — while the window is in the
    /// background, and the count of those waiting on the dock icon.
    #[serde(default = "yes")]
    pub notify_waiting_agents: bool,
    /// Let agents read the output of terminals in this app.
    ///
    /// Off by default, and deliberately: a shell's scrollback holds whatever
    /// has been typed and whatever printed, which can include tokens echoed by
    /// a failing script or a remote URL with credentials in it.
    #[serde(default)]
    pub agents_read_panes: bool,
    /// Start Claude Code in its `auto` mode (PANE-18). On by default: in its
    /// own mode an agent stopped to ask before most commands, the same
    /// questions in every task, and someone driving twenty tickets answered
    /// them all day.
    #[serde(default = "yes")]
    pub agents_auto_mode: bool,
    /// Start agents in macOS's sandbox, writing only in their task folder
    /// (PANE-27). Off by default: an agent that needs more (a global
    /// install, another repository, Docker's socket aside) fails in it, and
    /// each CLI's needs were tried one by one.
    #[serde(default)]
    pub agents_sandbox: bool,
    /// Let agents in the sandbox read `~/.aws` and renew its sign-ins
    /// (PANE-27). Off by default: they can do whatever the profiles can.
    #[serde(default)]
    pub agents_aws: bool,
    /// Let agents in the sandbox read what `ssh` and `gh` need to push as
    /// the user; private key files stay closed. Off by default.
    #[serde(default)]
    pub agents_push: bool,
    /// Start Claude Code without the built-in tools a repository's agents
    /// have not used in a long while (ECON-2). On by default: each is a
    /// schema sent with every request, and one launch in five still gets
    /// them all, which both measures the saving and gives a tool back.
    #[serde(default = "yes")]
    pub spend_less_tools: bool,
    /// Start Claude Code with the facts Layer learned from what earlier
    /// sessions in its repositories ran into (ECON-4). On by default: each
    /// stands on three sessions' evidence, and one launch in five goes
    /// without, to measure them.
    #[serde(default = "yes")]
    pub spend_less_facts: bool,
    /// Step in when Claude Code goes in circles (ECON-6): once, with a
    /// redirect, then by telling the person. On by default: it acts only in
    /// repositories with five green turns, and never stops a turn.
    #[serde(default = "yes")]
    pub spend_less_guard: bool,
    /// Keep the Mac from idle sleep while an agent is working (STATE-7).
    /// Off by default: on battery, an agent left working overnight would
    /// keep the machine up until it ran flat.
    #[serde(default)]
    pub keep_awake: bool,
    /// Start Layer's review by itself after a push Layer makes to a branch
    /// with an open pull request (REVW-12). On by default: the PR's review
    /// section and status otherwise say "out of date" until someone clicks.
    #[serde(default = "yes")]
    pub review_after_push: bool,
    /// Send what reviewers and CI say on a pull request to its task's agent
    /// (NEWS-1). On by default: pressing Feedback → agent in every task was
    /// most of what going round them was for.
    #[serde(default = "yes")]
    pub send_pr_news: bool,
    /// Bots whose review threads and check reports may be sent that way
    /// (NEWS-2), by login. None by default: that an account is a bot says
    /// what it is, not that anyone here vouches for it.
    #[serde(default)]
    pub trusted_bots: Vec<String>,
    /// Send the replies in a Slack thread to the agent that waits for them
    /// (SLK-1). On by default: it takes a connected bot, and an agent that
    /// said it waits there.
    #[serde(default = "yes")]
    pub send_slack_replies: bool,
    /// Have the reviewer draw how the change flows (REVW-27), the Review
    /// tab's Draw a diagram. Off by default: it lengthens every answer.
    #[serde(default)]
    pub review_diagram: bool,
    /// The Claude Code model each stage of Layer's review runs on (REVW-31),
    /// as `claude --model` takes it. Opus by default: the review is read
    /// once and has to find what the agent missed.
    pub review_model: String,
    /// The model each finding's verifier runs on (REVW-31). Sonnet by
    /// default: there is one per finding, up to four at a time.
    pub verify_model: String,
    /// Plan, then build, by agent id (ACP-23). Claude's is on by default,
    /// as Claude Code's own `opusplan` is: Opus plans, Sonnet builds.
    pub plan_build: BTreeMap<String, PlanBuildPrefs>,
}

/// Plan, then build for one agent (ACP-23): the model it plans on, the one
/// it builds on unless the plan asks for another, and a lighter one the plan
/// may ask for. Each as the agent names its models; empty for none.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct PlanBuildPrefs {
    pub on: bool,
    pub plan: String,
    pub build: String,
    pub light: String,
}

impl PlanBuildPrefs {
    /// On, with a model to plan on and one to build on.
    pub fn ready(&self) -> bool {
        self.on && !self.plan.is_empty() && !self.build.is_empty()
    }
}

impl UiPrefs {
    /// Claude Code in a terminal plans and builds on two models only as its
    /// own `opusplan`, which is Opus and Sonnet (ACP-23).
    pub fn terminal_model(&self, agent: &str) -> Option<&'static str> {
        let p = self.plan_build.get(agent).filter(|p| p.ready())?;
        (agent == "claude" && p.plan == "opus" && p.build == "sonnet").then_some("opusplan")
    }
}

fn plan_build_defaults() -> BTreeMap<String, PlanBuildPrefs> {
    let claude = PlanBuildPrefs { on: true, plan: "opus".into(), build: "sonnet".into(), light: "haiku".into() };
    BTreeMap::from([("claude".to_string(), claude)])
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            scale: 1.0,
            theme: crate::theme::night(),
            terminal_font_size: 13,
            conversation_font_size: 15,
            restore_panes: true,
            pane_limit: crate::pty::PANE_LIMIT,
            trust_agent_dirs: true,
            sync_jira_status: true,
            system_notifications: true,
            notify_waiting_agents: true,
            agents_read_panes: false,
            agents_auto_mode: true,
            agents_sandbox: false,
            agents_aws: false,
            agents_push: false,
            spend_less_tools: true,
            spend_less_facts: true,
            spend_less_guard: true,
            keep_awake: false,
            review_after_push: true,
            send_pr_news: true,
            trusted_bots: Vec::new(),
            send_slack_replies: true,
            review_diagram: false,
            review_model: REVIEW_MODEL.into(),
            verify_model: VERIFY_MODEL.into(),
            plan_build: plan_build_defaults(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_review_model_is_kept_as_claude_names_it() {
        for m in ["opus", "sonnet", "haiku", "claude-opus-5-5", "sonnet[1m]"] {
            assert_eq!(model_or(m, REVIEW_MODEL), m);
        }
    }

    #[test]
    fn a_review_model_that_is_not_a_model_name_falls_back() {
        for m in ["", "  ", "--dangerously-skip-permissions", "opus; rm -rf ~", "op us"] {
            assert_eq!(model_or(m, VERIFY_MODEL), VERIFY_MODEL, "{m:?}");
        }
    }

    #[test]
    fn an_older_config_reviews_on_opus_and_verifies_on_sonnet() {
        let ui: UiPrefs = serde_json::from_str("{}").unwrap();
        assert_eq!((ui.review_model.as_str(), ui.verify_model.as_str()), ("opus", "sonnet"));
    }
}
