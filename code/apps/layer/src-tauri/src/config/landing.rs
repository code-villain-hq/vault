use serde::{Deserialize, Serialize};

/// What Layer remembers of a task on its way to being finished (TASK-23),
/// kept so that a merge while the app was closed still finishes it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Landing {
    /// Layer has read one of its pull requests as open, so it may finish the
    /// task once all have merged. Without it the task merged before Layer
    /// watched, and the person is asked (TASK-24).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub open_seen: bool,
    /// The person chose to keep it, merged as it is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep: bool,
    /// An agent was at work in it when it could have been finished.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub waited: bool,
    /// Why it was not finished, as last said in the message center, so each
    /// reason is said once and not at every read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<String>,
}
