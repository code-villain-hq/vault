use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

use crate::model::{Validate, ValidationError, invalid, text};

/// The most lessons a repository keeps (LESN-8): past it, Work on lessons
/// is overdue, not the list.
pub const LESSONS_PER_REPO: usize = 100;
/// In characters (LESN-1): what went wrong and what would prevent it.
pub const LESSON_MAX: usize = 500;
const EVIDENCE_MAX: usize = 120;

/// What working on a repository taught (LESN-1). Unlike a note, no task
/// reads it: it waits until Work on lessons turns it into a change in the
/// repository (LESN-6).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Lesson {
    pub id: Uuid,
    pub workspace_id: Uuid,
    /// The repository, by its remote key, as a note's.
    pub repo: String,
    pub text: String,
    /// What it rests on: "PR #93, 4 review comments".
    pub evidence: String,
    /// Where it came from: "Claude Code in DT-21532 …", "reviews" or "you".
    pub source: String,
    pub written_at: DateTime<Utc>,
    /// The Lessons task working on it (LESN-7), by its id on that Mac.
    pub taken_by: Option<String>,
    /// That task's name, for everyone else's Mac.
    pub taken_name: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export, optional_fields)]
pub struct LessonCreate {
    pub repo: String,
    pub text: String,
    pub evidence: Option<String>,
    pub source: Option<String>,
    /// Now when left out; the desktop app sends it for lessons it moves in.
    pub written_at: Option<DateTime<Utc>>,
    pub taken_by: Option<String>,
    pub taken_name: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export, optional_fields)]
pub struct LessonPatch {
    pub text: Option<String>,
    pub evidence: Option<String>,
    /// `null` makes it open again (LESN-7).
    pub taken_by: Option<Option<String>>,
    pub taken_name: Option<Option<String>>,
}

impl Validate for LessonCreate {
    fn validate(&self) -> Result<(), ValidationError> {
        text(&self.repo, "A lesson's repository", 300)?;
        lesson_text(&self.text)?;
        evidence(&self.evidence)?;
        short(&self.source, "A lesson's source")?;
        short(&self.taken_by, "A lesson's task")?;
        short(&self.taken_name, "A lesson's task name")
    }
}

impl Validate for LessonPatch {
    fn validate(&self) -> Result<(), ValidationError> {
        self.text.as_deref().map(lesson_text).transpose()?;
        evidence(&self.evidence)?;
        short(&self.taken_by.clone().flatten(), "A lesson's task")?;
        short(&self.taken_name.clone().flatten(), "A lesson's task name")
    }
}

fn lesson_text(value: &str) -> Result<(), ValidationError> {
    if value.trim().is_empty() {
        return invalid("A lesson needs some text.");
    }
    let n = value.chars().count();
    if n > LESSON_MAX {
        return invalid(format!(
            "A lesson is at most {LESSON_MAX} characters and this one is {n}; say what went wrong \
             and what would prevent it."
        ));
    }
    Ok(())
}

fn evidence(value: &Option<String>) -> Result<(), ValidationError> {
    match value {
        Some(e) if e.chars().count() > EVIDENCE_MAX => invalid(format!(
            "What a lesson rests on is at most {EVIDENCE_MAX} characters."
        )),
        _ => Ok(()),
    }
}

fn short(value: &Option<String>, what: &str) -> Result<(), ValidationError> {
    match value {
        Some(v) if v.chars().count() > 200 => invalid(format!("{what} is at most 200 characters.")),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lesson_says_something_in_a_few_sentences() {
        assert!(lesson_text("After a bulk replace, check git diff.").is_ok());
        assert!(lesson_text(" ").is_err());
        assert!(lesson_text(&"x".repeat(LESSON_MAX + 1)).is_err());
    }

    #[test]
    fn a_patch_can_make_a_lesson_open_again() {
        let patch: LessonPatch =
            serde_json::from_str(r#"{"taken_by": null, "taken_name": null}"#).expect("reads");
        assert!(patch.validate().is_ok());
    }
}
