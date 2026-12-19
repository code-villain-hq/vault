//! What Layer has learned about each repository's sessions, kept on this
//! Mac in `economy.json` beside `config.json`, by repository as notes are
//! (MEM-7): where it fetches from, so every clone and worktree of it learns
//! together.
//!
//! Folds run on their own threads as agents end, so reading and writing
//! the file is one step under a lock. An unreadable file is kept aside and
//! learning starts again, rather than stopping it for good.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use super::facts::Facts;
use super::guard::{Snapshot, Usual};
use super::observe::Observation;
use super::tools::{Session, ToolEvidence};

const FILE: &str = "economy.json";

static LOCK: Mutex<()> = Mutex::new(());

#[derive(Default, Serialize, Deserialize)]
struct Evidence {
    #[serde(default)]
    repos: BTreeMap<String, RepoEvidence>,
}

#[derive(Default, Serialize, Deserialize)]
struct RepoEvidence {
    /// By agent: what one CLI's sessions need says nothing of another's.
    #[serde(default)]
    tools: BTreeMap<String, ToolEvidence>,
    /// About the repository's environment, whichever agent ran into it.
    #[serde(default)]
    facts: Facts,
    /// How Claude Code's turns go when they end green, for the loop guard
    /// (ECON-6). Kept under its first name, from before other agents had one.
    #[serde(default)]
    usual: Usual,
    /// The same for every other agent: one CLI's turns say nothing of how
    /// long another's take.
    #[serde(default)]
    usual_by: BTreeMap<String, Usual>,
}

fn load(folder: &Path) -> Evidence {
    let path = folder.join(FILE);
    let Ok(bytes) = std::fs::read(&path) else { return Evidence::default() };
    serde_json::from_slice(&bytes).unwrap_or_else(|_| {
        let aside = folder.join(format!("{FILE}.unreadable-{}", code_villain_time::Timestamp::now().as_second()));
        let _ = std::fs::rename(&path, aside);
        Evidence::default()
    })
}

fn save(folder: &Path, evidence: &Evidence) -> std::io::Result<()> {
    let bytes = serde_json::to_vec_pretty(evidence).map_err(std::io::Error::other)?;
    crate::agents::replace_file(&folder.join(FILE), &bytes, None)
}

/// The tools to leave out of an agent's launch in these repositories: only
/// those every one of them would leave out, since one agent works in all.
pub(crate) fn left_out(folder: &Path, agent: &str, repos: &[String]) -> Vec<String> {
    let offered = super::tools::candidates(agent);
    let _held = LOCK.lock();
    let evidence = load(folder);
    let mut each = repos.iter().map(|key| {
        evidence.repos.get(key).and_then(|r| r.tools.get(agent)).map(|t| t.left_out(&offered)).unwrap_or_default()
    });
    let Some(first) = each.next() else { return Vec::new() };
    each.fold(first, |all, one| all.intersection(&one).cloned().collect::<BTreeSet<_>>()).into_iter().collect()
}

/// The facts to give a launch in these repositories (ECON-4): by
/// repository, each fact's id and text.
pub(crate) fn given(folder: &Path, repos: &[String]) -> Vec<(String, String, String)> {
    let _held = LOCK.lock();
    let evidence = load(folder);
    repos
        .iter()
        .filter_map(|key| Some((key, evidence.repos.get(key)?)))
        .flat_map(|(key, r)| r.facts.given().into_iter().map(move |(id, text)| (key.clone(), id, text)))
        .collect()
}

/// A repository's facts, as Notes shows them.
pub(crate) fn facts(folder: &Path, repo: &str) -> Vec<super::facts::LearnedFact> {
    let _held = LOCK.lock();
    load(folder).repos.remove(repo).map(|r| r.facts.shown()).unwrap_or_default()
}

/// What each agent's launches here leave out (ECON-9), and how many of its
/// sessions that was learned from.
pub(crate) fn tools(folder: &Path, repo: &str) -> BTreeMap<String, super::LeftOut> {
    let _held = LOCK.lock();
    let Some(r) = load(folder).repos.remove(repo) else { return BTreeMap::new() };
    r.tools
        .into_iter()
        .map(|(agent, t)| {
            let tools = t.left_out(&super::tools::candidates(&agent)).into_iter().collect();
            (agent, super::LeftOut { sessions: t.sessions, tools })
        })
        .collect()
}

/// Forget one of a repository's facts for good (ECON-5). False when it has
/// no such fact.
pub(crate) fn forget(folder: &Path, repo: &str, id: &str) -> std::io::Result<bool> {
    let _held = LOCK.lock();
    let mut evidence = load(folder);
    let forgotten = evidence.repos.get_mut(repo).is_some_and(|r| r.facts.forget(id));
    if forgotten {
        save(folder, &evidence)?;
    }
    Ok(forgotten)
}

/// Learn from a session that ended, in each repository it worked in:
/// which tools it used, what its commands ran into, and which of the facts
/// it was given (`given`) it was about.
pub(crate) fn learn(
    folder: &Path,
    agent: &str,
    repos: &[String],
    session: &Session,
    observed: &[Observation],
    given: &BTreeSet<String>,
) -> std::io::Result<()> {
    let offered = super::tools::candidates(agent);
    let _held = LOCK.lock();
    let mut evidence = load(folder);
    let at = code_villain_time::Timestamp::now().as_millisecond();
    for key in repos {
        let repo = evidence.repos.entry(key.clone()).or_default();
        repo.tools.entry(agent.to_string()).or_default().after_session(session, &offered);
        repo.facts.after_session(observed, given, at);
    }
    save(folder, &evidence)
}

/// How turns go in these repositories when they end green, all together:
/// one agent works in all of them.
pub(crate) fn usual(folder: &Path, agent: &str, repos: &[String]) -> Usual {
    let _held = LOCK.lock();
    let evidence = load(folder);
    let mut all = Usual::default();
    for repo in repos.iter().filter_map(|key| evidence.repos.get(key)) {
        let theirs = if agent == "claude" { Some(&repo.usual) } else { repo.usual_by.get(agent) };
        if let Some(theirs) = theirs {
            all.merge(theirs);
        }
    }
    all
}

/// A turn in these repositories ended green after `calls` tool calls.
pub(crate) fn ended_green(
    folder: &Path,
    agent: &str,
    repos: &[String],
    calls: u32,
    snapshot: Snapshot,
) -> std::io::Result<()> {
    let _held = LOCK.lock();
    let mut evidence = load(folder);
    for key in repos {
        let repo = evidence.repos.entry(key.clone()).or_default();
        let usual =
            if agent == "claude" { &mut repo.usual } else { repo.usual_by.entry(agent.to_string()).or_default() };
        usual.ended_green(calls, snapshot);
    }
    save(folder, &evidence)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("layer-economy-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn quiet() -> Session {
        Session { prompts: 3, used: ["Bash".to_string()].into_iter().collect(), ..Session::default() }
    }

    #[test]
    fn a_tool_is_left_out_only_where_every_repository_of_the_launch_leaves_it_out() {
        let folder = temp_dir();
        let (api, web) = ("github.com/acme/api".to_string(), "github.com/acme/web".to_string());
        for _ in 0..5 {
            learn(&folder, "claude", std::slice::from_ref(&api), &quiet(), &[], &BTreeSet::new()).unwrap();
        }
        let used_skill =
            Session { prompts: 3, used: ["Skill".to_string()].into_iter().collect(), ..Session::default() };
        learn(&folder, "claude", std::slice::from_ref(&web), &used_skill, &[], &BTreeSet::new()).unwrap();
        for _ in 0..5 {
            learn(&folder, "claude", std::slice::from_ref(&web), &quiet(), &[], &BTreeSet::new()).unwrap();
        }
        assert!(left_out(&folder, "claude", std::slice::from_ref(&api)).contains(&"Skill".to_string()));
        let both = left_out(&folder, "claude", &[api.clone(), web.clone()]);
        assert!(!both.contains(&"Skill".to_string()));
        assert!(both.contains(&"TodoWrite".to_string()));
        assert!(left_out(&folder, "codex", &[api]).is_empty(), "another agent learns for itself");
        assert!(left_out(&folder, "claude", &[]).is_empty());
    }

    #[test]
    fn a_repository_shows_what_each_agent_leaves_out_and_how_many_sessions_taught_it() {
        let folder = temp_dir();
        let api = "github.com/acme/api".to_string();
        for _ in 0..5 {
            learn(&folder, "claude", std::slice::from_ref(&api), &quiet(), &[], &BTreeSet::new()).unwrap();
        }
        learn(&folder, "codex", std::slice::from_ref(&api), &quiet(), &[], &BTreeSet::new()).unwrap();
        let by_agent = tools(&folder, &api);
        assert_eq!(by_agent["claude"].sessions, 5);
        assert_eq!(by_agent["claude"].tools, left_out(&folder, "claude", std::slice::from_ref(&api)));
        assert_eq!(by_agent["codex"].sessions, 1);
        assert!(by_agent["codex"].tools.is_empty(), "one session is not enough");
        assert!(tools(&folder, "github.com/acme/web").is_empty());
    }

    #[test]
    fn an_unreadable_file_is_kept_aside_and_learning_starts_again() {
        let folder = temp_dir();
        std::fs::write(folder.join(FILE), "{ not json").unwrap();
        learn(&folder, "claude", &["r".to_string()], &quiet(), &[], &BTreeSet::new()).unwrap();
        let kept = std::fs::read_dir(&folder)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("economy.json.unreadable-"));
        assert_eq!(kept.count(), 1);
        assert!(std::fs::read_to_string(folder.join(FILE)).unwrap().contains("\"sessions\": 1"));
    }
}
