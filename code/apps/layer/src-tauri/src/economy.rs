//! Spending less (§34): what a run cost, and, from what past runs did, what
//! the next one is spared. After Microsoft's TokenEconomizer, ported rather
//! than installed: it writes into the repository's own agent settings,
//! which Layer never touches, and keeps what it learns on one Mac.

pub(crate) mod pricing;
mod store;
pub(crate) mod tools;
mod trace;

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
    /// The repositories it learns for, by remote key.
    #[serde(skip)]
    pub repos: Vec<String>,
}

/// What a launch of Claude Code in these repositories is spared, with
/// tool pruning on and one launch in `holdout` held out (none at 0). The
/// draw comes first: a held-out launch gets every tool, which is also how
/// a tool left out here comes back once the work needs it.
pub(crate) fn plan(folder: &Path, agent: &str, repos: Vec<String>, holdout: u32) -> Spared {
    let held_out = holdout > 0 && uuid::Uuid::new_v4().as_u128().is_multiple_of(u128::from(holdout));
    let left_out = if held_out { Vec::new() } else { store::left_out(folder, agent, &repos) };
    Spared { held_out, left_out, repos }
}

/// The argument that leaves the tools out: one, so it cannot take a prompt
/// after it for another tool's name.
pub(crate) fn launch_args(spared: &Spared) -> Vec<String> {
    if spared.left_out.is_empty() {
        return Vec::new();
    }
    vec![format!("--disallowedTools={}", spared.left_out.join(","))]
}

/// A Claude Code session that ended, as folding reads it.
pub(crate) struct Ending {
    pub folder: PathBuf,
    pub agent: String,
    pub transcripts: PathBuf,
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
        let session = trace::read(&ending.transcripts, &ending.conversations, ending.from, ending.to);
        let _ = store::learn(&ending.folder, &ending.agent, &ending.spared.repos, &session);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_are_left_out_in_one_argument_and_nothing_is_added_when_none_are() {
        let spared = Spared { left_out: vec!["Skill".into(), "TodoWrite".into()], ..Spared::default() };
        assert_eq!(launch_args(&spared), vec!["--disallowedTools=Skill,TodoWrite".to_string()]);
        assert!(launch_args(&Spared::default()).is_empty());
    }

    #[test]
    fn one_launch_in_n_is_held_out_and_none_at_zero() {
        let folder = std::env::temp_dir();
        let held = (0..2000).filter(|_| plan(&folder, "claude", Vec::new(), 5).held_out).count();
        assert!((300..500).contains(&held), "{held} of 2000");
        assert!(!(0..200).any(|_| plan(&folder, "claude", Vec::new(), 0).held_out));
    }
}
