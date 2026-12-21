//! What someone has typed at an agent's prompt and not entered, as far as
//! the keys say: Layer sends nothing into the middle of it (NEWS-3).

use crate::error::Result;

use super::PtyManager;

#[derive(Default)]
pub(super) struct Unsent(String);

impl Unsent {
    pub(super) fn typed(&mut self, data: &str) {
        // A paste comes between two marks, and its line breaks enter nothing.
        if let Some(rest) = data.strip_prefix("\u{1b}[200~") {
            self.0.push_str(rest.trim_end_matches("\u{1b}[201~"));
            return;
        }
        match data {
            // ⌥⌫ takes a word; the other sequences move, scroll or report.
            "\u{1b}\u{7f}" => return self.word(),
            d if d.starts_with('\u{1b}') => return,
            _ => {}
        }
        for c in data.chars() {
            match c {
                '\r' | '\n' | '\u{3}' | '\u{15}' => self.0.clear(),
                '\u{17}' => self.word(),
                '\u{7f}' | '\u{8}' => {
                    self.0.pop();
                }
                c if c.is_control() => {}
                c => self.0.push(c),
            }
        }
    }

    pub(super) fn text(&self) -> &str {
        self.0.trim()
    }

    fn word(&mut self) {
        let kept = self.0.trim_end();
        let at = kept.rfind(char::is_whitespace).map_or(0, |i| i + 1);
        self.0.truncate(at);
    }
}

impl PtyManager {
    /// Whether text stands typed at its prompt, not yet entered. Never for a
    /// conversation: its box is the window's, and a message sent to it
    /// leaves the box as it is.
    pub fn half_typed(&self, id: &str) -> Result<bool> {
        Ok(!self.get(id)?.meta.lock().unsent.text().is_empty())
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
        u.0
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
    fn arrows_and_focus_type_nothing_and_a_paste_does() {
        assert_eq!(left(&["\u{1b}[A", "\u{1b}[I", "\u{1b}"]), "");
        assert_eq!(left(&["\u{1b}[200~two\rlines\u{1b}[201~"]), "two\rlines");
    }
}
