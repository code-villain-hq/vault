//! Claude Code as the reviewer's model.

use std::path::Path;

use crate::oneshot::{oneshot_watched, Oneshot};

use super::{run, Inputs, Model};
use crate::commands::review::{self, Action, Report, ReviewRecord};

/// `run` with Claude Code as the model, in a folder of its own that is
/// removed after. Returns the record and the brief.
pub(crate) fn with_claude(inputs: &Inputs, report: &dyn Report) -> (ReviewRecord, String) {
    let failed = |error: String| (ReviewRecord { error: Some(error), ..Default::default() }, String::new());
    let Some(program) = crate::shellenv::which("claude") else {
        return failed("claude is not on your PATH".into());
    };
    let work = std::env::temp_dir().join("villain-layer-review").join(uuid::Uuid::new_v4().to_string());
    if let Err(e) = std::fs::create_dir_all(&work) {
        return failed(format!("could not make a folder for the review: {e}"));
    }
    let runner = |cwd: &Path, model: Model, prompt: &str, said: &dyn Fn(Action)| {
        let how = Oneshot {
            model: if model == Model::Review { "opus" } else { "sonnet" },
            read: true,
            think: true,
            user_settings_only: true,
            also_read: &[],
        };
        let on_tool = |tool: &str, input: &serde_json::Value| said(review::action_of(tool, input, cwd));
        oneshot_watched(&program, cwd, how, prompt, |_| {}, on_tool)
    };
    let result = run(inputs, &work, &runner, report);
    let _ = std::fs::remove_dir_all(&work);
    result
}
