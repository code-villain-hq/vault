//! Someone else's pull request as what a review reads (REV-15).

use super::{Inputs, COPYING, TICKET};
use crate::commands::review_prompts::Subject;

/// Someone else's pull request, read for you before you comment (REV-15).
pub(crate) struct Pull {
    pub number: u64,
    pub title: String,
    pub author: String,
    /// The ticket its requirements came from, to name the step.
    pub ticket_key: Option<String>,
}

/// The copying and ticket steps' names: a pull request's say what they read.
pub(super) fn step_names(pull: Option<&Pull>) -> (String, String) {
    match pull {
        None => (COPYING.to_string(), TICKET.to_string()),
        Some(p) => (
            "Copying the pull request".to_string(),
            p.ticket_key.as_ref().map_or("Reading the description".into(), |k| format!("{TICKET} {k}")),
        ),
    }
}

/// Whose change the reviewer is told it reads.
pub(super) fn subject(inputs: &Inputs) -> Subject<'_> {
    match &inputs.pull {
        None => Subject::Branch(&inputs.branch),
        Some(p) => Subject::Pull { branch: &inputs.branch, number: p.number, title: &p.title, author: &p.author },
    }
}
