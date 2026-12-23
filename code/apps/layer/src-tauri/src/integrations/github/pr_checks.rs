//! A bounded read of check runs, and commit statuses, for an exact GitHub
//! PR head, never a branch.

use std::collections::HashSet;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::time::{timeout_at, Instant};

use super::{CheckRun, GitHub, ReadState};

const PAGE_SIZE: u64 = 100;
const MAX_PAGES: u64 = 10;
const READ_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Default, Serialize)]
pub struct PrChecks {
    pub checks: Vec<CheckRun>,
    pub checks_state: ReadState,
}

impl GitHub {
    /// Check runs in the PR's base repository. Like the old reader, this
    /// asks for GitHub's default `latest` view, not all superseded attempts.
    pub async fn pr_checks(&self, owner: &str, repo: &str, head_sha: &str) -> PrChecks {
        let mut out = PrChecks::default();
        if head_sha.len() != 40 || !head_sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            return out;
        }
        if ![owner, repo].into_iter().all(|part| {
            !matches!(part, "" | "." | "..")
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        }) {
            return out;
        }

        let path = format!("/repos/{owner}/{repo}/commits/{head_sha}/check-runs");
        let deadline = Instant::now() + READ_TIMEOUT;
        let mut seen = HashSet::new();
        let mut expected_total = None;
        let mut consistent = true;

        for page in 1..=MAX_PAGES {
            let req = self.req(reqwest::Method::GET, &path).query(&[("per_page", PAGE_SIZE), ("page", page)]);
            let Ok(Ok(body)) = timeout_at(deadline, self.json(req)).await else { break };
            let Some(runs) = body["check_runs"].as_array() else { break };
            for raw in runs {
                match RestCheckRun::deserialize(raw).ok().and_then(|run| run.for_head(head_sha)) {
                    Some((id, mut run)) => {
                        // A repeated page or a moving offset can hide a run.
                        // Keep the rows themselves: a duplicate may now show a failure.
                        consistent &= seen.insert(id);
                        // A bad link makes the read incomplete, not the outcome unknown.
                        match raw.get("html_url") {
                            Some(Value::String(url)) => run.url = Some(url.clone()),
                            None | Some(Value::Null) => {}
                            _ => consistent = false,
                        }
                        out.checks.push(run);
                    }
                    None => consistent = false,
                }
            }
            if !out.checks.is_empty() {
                out.checks_state = ReadState::Incomplete;
            }

            let Some(total) = body["total_count"].as_u64() else { break };
            consistent &= expected_total.get_or_insert(total) == &total;
            let count = runs.len() as u64;
            let returned = (page - 1) * PAGE_SIZE + count;
            if consistent && count <= PAGE_SIZE && returned == total {
                out.checks_state = ReadState::Complete;
                break;
            }
            // Page two starts at row 101 even if page one came back short.
            // A gap or an overfull page cannot establish a complete read.
            if count != PAGE_SIZE || returned >= total {
                break;
            }
        }
        // Commit statuses are the other half of what GitHub shows as checks:
        // Layer's own review (REVW-16) and CI that reports the older way.
        // Read only as check runs, the PR tab never listed them.
        let statuses = timeout_at(
            deadline,
            self.json(self.req(reqwest::Method::GET, &status_path(&path)).query(&[("per_page", PAGE_SIZE)])),
        )
        .await
        .ok()
        .and_then(|r| r.ok())
        .and_then(|body| statuses(&body));
        match statuses {
            Some((runs, all)) => {
                if !all || (!runs.is_empty() && out.checks_state == ReadState::Unavailable) {
                    out.checks_state = ReadState::Incomplete;
                }
                out.checks.extend(runs);
            }
            None if out.checks_state == ReadState::Complete => out.checks_state = ReadState::Incomplete,
            None => {}
        }
        out
    }
}

/// `…/commits/<sha>/status`, beside `…/commits/<sha>/check-runs`.
fn status_path(check_runs: &str) -> String {
    format!("{}/status", check_runs.trim_end_matches("/check-runs"))
}

/// A combined status's statuses, latest per context, as check runs; and
/// whether that was all of them. None when the body is not one.
fn statuses(body: &Value) -> Option<(Vec<CheckRun>, bool)> {
    let list = body["statuses"].as_array()?;
    let runs: Vec<CheckRun> = list
        .iter()
        .filter_map(|s| {
            let name = s["context"].as_str().filter(|n| !n.trim().is_empty())?.to_string();
            let (status, conclusion) = match s["state"].as_str()? {
                "success" => ("completed", Some("success")),
                "failure" | "error" => ("completed", Some("failure")),
                "pending" => ("pending", None),
                _ => return None,
            };
            let at = s["updated_at"].as_str().map(str::to_string);
            let url = s["target_url"].as_str().filter(|u| !u.is_empty()).map(str::to_string);
            Some(CheckRun { name, status: status.into(), conclusion: conclusion.map(Into::into), url, at })
        })
        .collect();
    let all = body["total_count"].as_u64().is_none_or(|total| total <= list.len() as u64);
    Some((runs, all))
}

#[derive(Deserialize)]
struct RestCheckRun {
    id: u64,
    head_sha: String,
    name: String,
    status: String,
    conclusion: Option<String>,
    completed_at: Option<String>,
}

impl RestCheckRun {
    fn for_head(self, sha: &str) -> Option<(u64, CheckRun)> {
        if self.id == 0 || !self.head_sha.eq_ignore_ascii_case(sha) || self.name.trim().is_empty() {
            return None;
        }
        let valid_state = match self.status.as_str() {
            "completed" => matches!(
                self.conclusion.as_deref(),
                Some(
                    "action_required"
                        | "cancelled"
                        | "failure"
                        | "neutral"
                        | "skipped"
                        | "stale"
                        | "startup_failure"
                        | "success"
                        | "timed_out"
                )
            ),
            "in_progress" | "queued" | "pending" | "requested" | "waiting" => self.conclusion.is_none(),
            _ => false,
        };
        valid_state.then_some((
            self.id,
            CheckRun {
                name: self.name,
                status: self.status,
                conclusion: self.conclusion,
                url: None,
                at: self.completed_at,
            },
        ))
    }
}
