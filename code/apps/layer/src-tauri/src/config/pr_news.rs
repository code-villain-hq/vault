//! What Layer remembers of the pull request feedback it handed to agents
//! (PR-6, NEWS-*).

use std::collections::HashMap;

use code_villain_time::Timestamp;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrNews {
    /// Since when Layer sends by itself: what was said before stays in the
    /// picker (NEWS-2). None while the switch is off.
    pub since: Option<Timestamp>,
    pub tasks: HashMap<String, Handed>,
}

/// What was handed over in one task.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Handed {
    /// The keys of what was sent, by hand or by Layer, oldest first.
    pub sent: Vec<String>,
    /// Of what no agent ran to be sent, what the Henchman heard of (NEWS-7).
    pub told: Vec<String>,
    /// The commits on which Layer sent a check's failure, by checkout and
    /// name, since it last passed (NEWS-5).
    pub failing: HashMap<String, Vec<String>>,
    /// Checkouts whose open pull request was seen without a conflict, by
    /// number: one that starts out in conflict is not news.
    pub merged_cleanly: HashMap<String, u64>,
    /// The last thing sent for each checkout, for its card.
    pub last: HashMap<String, LastSent>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LastSent {
    /// Its pull request: another one on the branch starts afresh.
    pub number: u64,
    pub at: Timestamp,
    /// Who got it, by name.
    pub agent: String,
    /// "3 review threads and 1 failing check".
    pub what: String,
}

impl PrNews {
    pub fn of(&self, task_id: &str) -> Handed {
        self.tasks.get(task_id).cloned().unwrap_or_default()
    }
}
