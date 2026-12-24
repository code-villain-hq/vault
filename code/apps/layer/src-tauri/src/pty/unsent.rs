//! What someone has typed at an agent's prompt and not entered, as far as
//! the keys say: Layer sends nothing into the middle of it (NEWS-3).

use code_villain_time::{SignedDuration, Timestamp};

use crate::error::Result;

use super::PtyManager;

/// A CLI just started, or put back, takes no text yet.
const STARTED: SignedDuration = SignedDuration::from_secs(30);

#[derive(Default)]
pub(super) struct Unsent {
    text: String,
    /// How far back in its history: an earlier prompt stands there.
    back: u32,
    /// The last key was Esc: a second one clears the prompt.
    esc: bool,
}

impl Unsent {
    pub(super) fn typed(&mut self, data: &str) {
        // A paste comes between two marks, and its line breaks enter nothing.
        if let Some(rest) = data.strip_prefix("\u{1b}[200~") {
            self.text.push_str(rest.trim_end_matches("\u{1b}[201~"));
            return;
        }
        match data {
            // ⌥⌫ takes a word; the other sequences move, scroll or report.
            "\u{1b}\u{7f}" => return self.word(),
            "\u{1b}" if self.esc => return *self = Self::default(),
            "\u{1b}" => return self.esc = true,
            "\u{1b}[A" | "\u{1b}OA" => return self.back += 1,
            "\u{1b}[B" | "\u{1b}OB" => return self.back = self.back.saturating_sub(1),
            d if d.starts_with('\u{1b}') => return,
            _ => self.esc = false,
        }
        for c in data.chars() {
            match c {
                '\r' | '\n' | '\u{3}' | '\u{15}' => *self = Self::default(),
                '\u{17}' => self.word(),
                '\u{7f}' | '\u{8}' => {
                    self.text.pop();
                }
                c if c.is_control() => {}
                c => self.text.push(c),
            }
        }
    }

    pub(super) fn stands(&self) -> bool {
        self.back > 0 || !self.text.trim().is_empty()
    }

    /// Whether `data`, typed now, sends the agent words of the user's: not an
    /// Enter on an empty prompt, one after a \ (a line break), nor a command
    /// to the CLI itself.
    fn sends(&self, data: &str) -> bool {
        let text = self.text.trim();
        let words = !text.is_empty() && !text.starts_with('/') && !text.ends_with('\\');
        data == "\r" && (words || self.back > 0)
    }

    fn word(&mut self) {
        let kept = self.text.trim_end();
        let at = kept.rfind(char::is_whitespace).map_or(0, |i| i + 1);
        self.text.truncate(at);
    }
}

impl PtyManager {
    /// Whether something stands typed at its prompt and not entered.
    pub fn typed_at(&self, id: &str) -> Result<bool> {
        Ok(self.get(id)?.meta.lock().unsent.stands())
    }

    /// Whether these keys, not yet written, send the agent a message of the
    /// user's. At its own question an Enter only picks an option.
    pub fn sends(&self, id: &str, data: &str) -> Result<bool> {
        let pane = self.get(id)?;
        let watched = pane.watched.load(std::sync::atomic::Ordering::Acquire);
        let meta = pane.meta.lock();
        Ok(meta.unsent.sends(data) && meta.activity(watched, Timestamp::now()) != super::Activity::Asking)
    }

    /// Whether a line typed into it now would be its own: its process has had
    /// a moment to start, which one put back needs too, and nothing stands
    /// typed at its prompt. That never holds back a conversation: its box is
    /// the window's, and a message sent to it leaves the box as it is.
    pub fn takes_a_line(&self, id: &str) -> Result<bool> {
        let pane = self.get(id)?;
        let meta = pane.meta.lock();
        Ok(Timestamp::now() - meta.born >= STARTED && !meta.unsent.stands())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn left(keys: &[&str]) -> String {
        let mut u = Unsent::default();
        for k in keys {
            u.typed(k);
        }
        u.text
    }

    #[test]
    fn what_is_typed_stands_until_it_is_entered_or_cleared() {
        assert_eq!(left(&["f", "ix"]), "fix");
        for clears in ["\r", "\u{3}", "\u{15}"] {
            assert_eq!(left(&["fix it", clears]), "");
        }
    }

    #[test]
    fn taken_back_letter_by_letter_or_word_by_word_nothing_stands() {
        assert_eq!(left(&["ab", "\u{7f}", "\u{7f}", "\u{7f}"]), "");
        assert_eq!(left(&["fix the", "\u{17}"]), "fix ");
        assert_eq!(left(&["fix the ", "\u{1b}\u{7f}", "\u{17}"]), "");
    }

    #[test]
    fn a_prompt_called_back_with_the_arrows_stands_as_typed_text_does() {
        let stands = |keys: &[&str]| {
            let mut u = Unsent::default();
            keys.iter().for_each(|k| u.typed(k));
            u.stands()
        };
        assert!(stands(&["\u{1b}[A"]) && stands(&["\u{1b}OA"]));
        assert!(!stands(&["\u{1b}[A", "\u{1b}[B"]) && !stands(&["\u{1b}[A", "\r"]));
    }

    #[test]
    fn only_words_entered_are_a_message() {
        let sends = |keys: &[&str], last: &str| {
            let mut u = Unsent::default();
            keys.iter().for_each(|k| u.typed(k));
            u.sends(last)
        };
        assert!(sends(&["yes"], "\r") && sends(&["\u{1b}[A"], "\r"));
        assert!(!sends(&[], "\r") && !sends(&["/clear"], "\r") && !sends(&["one \\"], "\r"));
        assert!(!sends(&["yes"], "s") && !sends(&["yes", "\r"], "\r"));
    }

    #[test]
    fn esc_twice_clears_and_once_does_not() {
        assert_eq!(left(&["fix", "\u{1b}"]), "fix");
        assert_eq!(left(&["fix", "\u{1b}", "\u{1b}"]), "");
    }

    #[test]
    fn focus_types_nothing_and_a_paste_does() {
        assert_eq!(left(&["\u{1b}[I", "\u{1b}"]), "");
        assert_eq!(left(&["\u{1b}[200~two\rlines\u{1b}[201~"]), "two\rlines");
    }
}
