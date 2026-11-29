//! Which finding is which across reviews: ids kept from the review before,
//! and the agent's disputes that go with them (REVW-11, REVW-23).

use std::collections::HashSet;

use super::super::review::{self, ReviewFinding, ReviewRecord};
use super::super::review_prompts::Found;

/// Ids for what a review found: the earlier one's for the same problem,
/// else the next free `R<n>` (REVW-11).
pub(super) fn assign_ids(found: Vec<Found>, earlier: Option<&ReviewRecord>) -> Vec<ReviewFinding> {
    let known: Vec<&str> = earlier.map(|r| r.findings.iter().map(|f| f.id.as_str()).collect()).unwrap_or_default();
    let mut next = known.iter().filter_map(|id| id.strip_prefix('R')?.parse::<u32>().ok()).max().unwrap_or(0) + 1;
    let mut used = HashSet::new();
    found
        .into_iter()
        .map(|Found { same_as, mut finding }| {
            match same_as.filter(|id| known.contains(&id.as_str()) && !used.contains(id)) {
                Some(id) => finding.id = id,
                None => {
                    finding.id = format!("R{next}");
                    finding.new = earlier.is_some();
                    next += 1;
                }
            }
            used.insert(finding.id.clone());
            finding
        })
        .collect()
}

/// An agent's dispute of a finding in the review before goes with the same
/// finding into this one, for its verifier to weigh (REVW-23).
pub(super) fn carry_disputes(findings: &mut [ReviewFinding], earlier: Option<&ReviewRecord>) {
    let Some(earlier) = earlier else { return };
    for f in findings {
        f.disputed_before = earlier
            .findings
            .iter()
            .find(|old| old.id == f.id)
            .and_then(|old| old.answer.clone())
            .filter(|a| a.answer == review::Answer::Disputes);
    }
}
