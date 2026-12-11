//! The models a review runs on (REVW-31), chosen in Settings → Code.

use super::Model;
use crate::commands::AppState;

/// The models a review runs on, as `claude --model` takes them (REVW-31).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Models {
    pub review: String,
    pub verify: String,
}

impl Models {
    /// The ones chosen in Settings → Code, each checked again as it is read:
    /// a hand-edited config reaches `claude`'s command line too.
    pub(crate) fn chosen(state: &AppState) -> Self {
        use crate::config::{model_or, REVIEW_MODEL, VERIFY_MODEL};
        state.config.with(|c| Models {
            review: model_or(&c.ui.review_model, REVIEW_MODEL),
            verify: model_or(&c.ui.verify_model, VERIFY_MODEL),
        })
    }

    pub(crate) fn of(&self, model: Model) -> &str {
        match model {
            Model::Review => &self.review,
            Model::Verify => &self.verify,
        }
    }
}
