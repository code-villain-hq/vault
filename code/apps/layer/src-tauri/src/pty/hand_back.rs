//! An agent's word on why it stopped, on its pane (HAND-1).

use crate::error::Result;
use crate::hand_back::HandBack;

use super::PtyManager;

impl PtyManager {
    pub fn set_hand_back(&self, id: &str, hand_back: Option<HandBack>) -> Result<()> {
        self.get(id)?.meta.lock().info.hand_back = hand_back;
        Ok(())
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
