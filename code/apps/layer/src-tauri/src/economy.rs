//! Spending less (§34): what a run cost, and, from what past runs did, what
//! the next one is spared. After Microsoft's TokenEconomizer, ported rather
//! than installed: it writes into the repository's own agent settings,
//! which Layer never touches, and keeps what it learns on one Mac.

pub(crate) mod facts;
pub(crate) mod guard;
mod observe;
pub(crate) mod pricing;
mod store;
pub(crate) mod tools;
mod trace;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use code_villain_time::Timestamp;
use serde::{Deserialize, Serialize};

/// One launch in this many is held out (ECON-3): enough that a fortnight's
/// runs compare, few enough that most launches save.
pub(crate) const HOLDOUT: u32 = 5;

/// What a launch was spared (ECON-2, ECON-3), kept on its pane so the run
/// it ends in says so, and the pane can show it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spared {
    /// Drawn to get everything, as the measure of what the rest save.
    pub held_out: bool,
    /// Tools left out of it, sorted.
    pub left_out: Vec<String>,
    /// The learned facts it was given (ECON-4), by id.
    #[serde(default)]
    pub facts: Vec<String>,
    /// Those facts, as they are added to its system prompt.
    #[serde(skip)]
    pub told: String,
    /// The repositories it learns for, by remote key.
    #[serde(skip)]
    pub repos: Vec<String>,
    /// Watched for going in circles (ECON-6).
    #[serde(default)]
    pub guarded: bool,
    /// Times the loop guard redirected it (ECON-6).
    #[serde(default)]
    pub redirects: u32,
    /// Times it went on in circles after that, so it needed you (ECON-7).
    #[serde(default)]
    pub stuck: u32,
}

/// What Settings lets a launch be spared.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Wants {
    pub tools: bool,
    pub facts: bool,
    pub guard: bool,
}

impl Wants {
    /// As far as this agent can be spared: Claude Code, Codex and Copilot
    /// CLI all of it, every other agent nothing.
    pub(crate) fn for_agent(self, agent: &str) -> Option<Wants> {
        let known = matches!(agent, "claude" | "codex" | "copilot");
        (known && (self.tools || self.facts || self.guard)).then_some(self)
    }
}

/// What a launch of `agent` in these repositories is spared, with one
/// launch in `holdout` held out (none at 0). The draw comes first: a
/// held-out launch gets every tool and no facts, which is also how a tool
/// left out here comes back once the work needs it.
pub(crate) fn plan(folder: &Path, agent: &str, repos: Vec<String>, holdout: u32, wants: Wants) -> Spared {
    let held_out = holdout > 0 && uuid::Uuid::new_v4().as_u128().is_multiple_of(u128::from(holdout));
    let left_out = if held_out || !wants.tools { Vec::new() } else { store::left_out(folder, agent, &repos) };
    let given = if held_out || !wants.facts { Vec::new() } else { store::given(folder, &repos) };
    let told = told(&given);
    let facts = given.into_iter().map(|(_, id, _)| id).collect();
    Spared { held_out, left_out, facts, told, repos, guarded: !held_out && wants.guard, ..Spared::default() }
}

/// What Layer learned about a repository's environment (ECON-5).
pub(crate) fn learned(folder: &Path, repo: &str) -> Vec<facts::LearnedFact> {
    store::facts(folder, repo)
}

/// One agent's launches in a repository (ECON-9): the tools they leave out,
/// and the sessions that was learned from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct LeftOut {
    pub sessions: u32,
    pub tools: Vec<String>,
}

/// What each agent's launches in a repository leave out, by agent.
pub(crate) fn left_out_by_agent(folder: &Path, repo: &str) -> std::collections::BTreeMap<String, LeftOut> {
    store::tools(folder, repo)
}

/// Forget one of them for good. False when there is no such fact.
pub(crate) fn forget(folder: &Path, repo: &str, id: &str) -> std::io::Result<bool> {
    store::forget(folder, repo, id)
}

/// The facts as a system prompt's last section, under the repository each
/// is about, by the last part of its key (`github.com/acme/api` is `api`).
fn told(given: &[(String, String, String)]) -> String {
    if given.is_empty() {
        return String::new();
    }
    let mut md = String::from(concat!(
        "# Facts learned from earlier sessions in these repositories\n\n",
        "Layer learned these from what earlier sessions' commands ran into, not from a person. ",
        "If one turns out wrong, go on without it.\n",
    ));
    let mut last = None;
    for (repo, _, text) in given {
        if last != Some(repo) {
            md.push_str(&format!("\n## {}\n\n", repo.rsplit('/').next().unwrap_or(repo)));
            last = Some(repo);
        }
        md.push_str(&format!("- {text}\n"));
    }
    md
}

/// The arguments that leave the tools out and give the facts. Claude
/// Code's are one each, so neither can take the word after it for its
/// value. Copilot CLI is given its facts with the first prompt instead
/// (`guard::hook`): it has no argument for them.
pub(crate) fn launch_args(agent: &str, spared: &Spared) -> Vec<String> {
    let mut args = Vec::new();
    match agent {
        "claude" => {
            if !spared.left_out.is_empty() {
                args.push(format!("--disallowedTools={}", spared.left_out.join(",")));
            }
            if !spared.told.is_empty() {
                args.push(format!("--append-system-prompt={}", spared.told));
            }
        }
        "codex" => {
            let packages = tools::CODEX_PACKAGES.iter().filter(|(p, _)| spared.left_out.iter().any(|l| l == p));
            for setting in packages.flat_map(|(_, settings)| settings.iter()) {
                args.extend(["-c".to_string(), (*setting).to_string()]);
            }
            // A TOML string, as JSON writes it, so no fact can end it early.
            if let (false, Ok(text)) = (spared.told.is_empty(), serde_json::to_string(&spared.told)) {
                args.extend(["-c".to_string(), format!("developer_instructions={text}")]);
            }
        }
        "copilot" => {
            for server in &spared.left_out {
                args.extend(["--disable-mcp-server".to_string(), server.clone()]);
            }
        }
        _ => {}
    }
    args
}

/// An agent's session that ended, as folding reads it.
pub(crate) struct Ending {
    pub folder: PathBuf,
    pub agent: String,
    pub cwd: String,
    pub conversations: Vec<String>,
    pub spared: Spared,
    pub from: Timestamp,
    pub to: Timestamp,
}

/// Learn from it, on a thread of its own: the pane is not held up for it,
/// and a fold that fails costs only what it would have taught.
pub(crate) fn fold(ending: Ending) {
    if ending.spared.repos.is_empty() || ending.conversations.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        let session = match guard::logs::Log::of(&ending.agent) {
            Some(guard::logs::Log::Claude) => {
                let Some(dir) = crate::agents::session_dir(&ending.agent, &ending.cwd) else { return };
                trace::read(&dir, &ending.conversations, ending.from, ending.to)
            }
            Some(log) => trace::cli::read(log, &ending.cwd, &ending.conversations, ending.from, ending.to),
            None => return,
        };
        let observed = observe::observe(&session.calls);
        let given: BTreeSet<String> = ending.spared.facts.iter().cloned().collect();
        let _ = store::learn(&ending.folder, &ending.agent, &ending.spared.repos, &session, &observed, &given);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_are_left_out_in_one_argument_and_nothing_is_added_when_none_are() {
        let spared = Spared { left_out: vec!["Skill".into(), "TodoWrite".into()], ..Spared::default() };
        assert_eq!(launch_args("claude", &spared), vec!["--disallowedTools=Skill,TodoWrite".to_string()]);
        assert!(launch_args("claude", &Spared::default()).is_empty());
    }

    #[test]
    fn facts_are_given_in_one_argument_under_their_repository() {
        let given = vec![
            ("github.com/acme/api".to_string(), "a".to_string(), "`pytest …` fails here.".to_string()),
            ("github.com/acme/api".to_string(), "b".to_string(), "`ruff …` fails here.".to_string()),
        ];
        let spared = Spared { told: told(&given), ..Spared::default() };
        let args = launch_args("claude", &spared);
        assert_eq!(args.len(), 1);
        assert!(args[0].starts_with("--append-system-prompt=# Facts learned"));
        assert!(args[0].contains("\n## api\n\n- `pytest …` fails here.\n- `ruff …` fails here.\n"));
    }

    #[test]
    fn codex_gets_its_packages_off_and_its_facts_by_its_settings() {
        let spared =
            Spared { left_out: vec!["goals".into()], told: "# Facts\n\n- \"x\" fails".into(), ..Spared::default() };
        assert_eq!(
            launch_args("codex", &spared),
            ["-c", "features.goals=false", "-c", r##"developer_instructions="# Facts\n\n- \"x\" fails""##]
        );
        let collaboration = Spared { left_out: vec!["collaboration".into()], ..Spared::default() };
        assert_eq!(launch_args("codex", &collaboration).len(), 6);
    }

    #[test]
    fn copilot_gets_its_servers_off_and_no_facts_on_its_command_line() {
        let spared = Spared { left_out: vec!["github-mcp-server".into()], told: "x".into(), ..Spared::default() };
        assert_eq!(launch_args("copilot", &spared), ["--disable-mcp-server", "github-mcp-server"]);
    }

    #[test]
    fn only_the_agents_layer_can_read_are_spared() {
        let all = Wants { tools: true, facts: true, guard: true };
        assert!(all.for_agent("codex").is_some_and(|w| w.tools && w.facts && w.guard));
        assert!(all.for_agent("gemini").is_none());
        assert!(Wants { tools: false, facts: false, guard: false }.for_agent("copilot").is_none());
        assert!(launch_args("gemini", &Spared { left_out: vec!["x".into()], ..Spared::default() }).is_empty());
    }

    #[test]
    fn one_launch_in_n_is_held_out_and_none_at_zero() {
        let folder = std::env::temp_dir();
        let held = (0..2000)
            .filter(|_| {
                plan(&folder, "claude", Vec::new(), 5, Wants { tools: true, facts: true, guard: true }).held_out
            })
            .count();
        assert!((300..500).contains(&held), "{held} of 2000");
        assert!(!(0..200).any(|_| plan(
            &folder,
            "claude",
            Vec::new(),
            0,
            Wants { tools: true, facts: true, guard: true }
        )
        .held_out));
    }
}
