//! An agent's word on why it stopped, on its pane (HAND-1).

use std::collections::HashSet;

use crate::error::Result;
use crate::hand_back::HandBack;

use code_villain_time::Timestamp;

use super::{PaneInfo, PaneKind, PaneMeta, PtyManager};

impl PaneInfo {
    /// An agent in a task that has not said why it stopped, nor a loop for it.
    pub(crate) fn stopped_without_a_word(&self) -> bool {
        self.kind == PaneKind::Agent
            && self.task_id != crate::commands::CHAT_TASK_ID
            && self.hand_back.is_none()
            && self.loop_said.is_none()
    }
}

impl PaneMeta {
    /// Held from the moment it stops, until the attention pass has looked.
    /// Said again about the same turn, done changes nothing.
    pub(super) fn hold(&mut self, moved: bool, ended: bool) {
        if moved {
            self.info.held = ended && self.info.stopped_without_a_word();
        }
    }
}

impl PtyManager {
    /// Whether keys or a message went to it in this last while.
    pub fn sent_within(&self, id: &str, last: std::time::Duration) -> Result<bool> {
        Ok(self.get(id)?.meta.lock().last_input.elapsed() < last)
    }

    /// Whether it is on screen, or was after `at`.
    pub fn looked_at_since(&self, id: &str, at: Timestamp) -> Result<bool> {
        let pane = self.get(id)?;
        let seen = pane.meta.lock().seen_at;
        Ok(seen > at || pane.watched.load(std::sync::atomic::Ordering::Acquire))
    }

    pub fn set_hand_back(&self, id: &str, hand_back: Option<HandBack>) -> Result<()> {
        self.get(id)?.meta.lock().info.hand_back = hand_back;
        Ok(())
    }

    /// Hold exactly these agents (HAND-2). Returns those that changed.
    pub fn set_held(&self, held: &HashSet<String>) -> Vec<String> {
        let mut changed = Vec::new();
        for (id, pane) in self.panes.lock().iter() {
            let hold = held.contains(id);
            if std::mem::replace(&mut pane.meta.lock().info.held, hold) != hold {
                changed.push(id.clone());
            }
        }
        changed
    }

    /// Change the hand-back named `hand`, and give it back as it is then; None
    /// when the agent has moved on from it.
    pub fn change_hand_back(&self, id: &str, hand: &str, f: impl FnOnce(&mut HandBack)) -> Result<Option<HandBack>> {
        let pane = self.get(id)?;
        let mut meta = pane.meta.lock();
        let Some(back) = meta.info.hand_back.as_mut().filter(|h| h.id == hand) else { return Ok(None) };
        f(back);
        Ok(Some(back.clone()))
    }

    /// Take the hand-back named `hand`, so it is answered once; None when
    /// the agent has moved on from it.
    pub fn take_hand_back(&self, id: &str, hand: &str) -> Result<Option<HandBack>> {
        let pane = self.get(id)?;
        let mut meta = pane.meta.lock();
        let named = meta.info.hand_back.as_ref().is_some_and(|h| h.id == hand);
        Ok(if named { meta.info.hand_back.take() } else { None })
    }
}
