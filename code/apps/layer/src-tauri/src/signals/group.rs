//! Which Loki lines are one problem (SIG-4): the lines whose message is the
//! same once what changes from line to line is taken out.
//!
//! Plain scanning, no regex crate: what is taken out is a handful of shapes,
//! and each is easier to read as the loop that finds it.

use serde_json::Value;

/// What one error line says, ready to group.
#[derive(Debug, Clone, PartialEq)]
pub struct Grouped {
    /// The message with what changes taken out: equal for one problem.
    pub key: String,
    /// The first 200 characters of `key`, which name the problem.
    pub name: String,
    /// The longest piece of the message left as it was, to find the
    /// problem's lines again in Loki (`|= "…"`). None when nothing is left
    /// long enough to be worth asking for.
    pub needle: Option<String>,
}

const NAME_CHARS: usize = 200;
/// A needle shorter than this matches too much to count one problem.
const NEEDLE_MIN: usize = 6;

/// The words that make a line an error when it says nothing of its level.
const ERROR_WORDS: [&str; 4] = ["error", "exception", "panic", "fatal"];
/// The levels that are errors, as a level label or field says them.
const ERROR_LEVELS: [&str; 6] = ["error", "err", "fatal", "panic", "critical", "crit"];

/// Whether a line is an error, by the default filter (SIG-3): its level,
/// when its stream's labels or its own fields say one; otherwise its words.
pub fn is_error(line: &str, labels: &Value) -> bool {
    let level = ["level", "detected_level", "severity", "lvl"]
        .iter()
        .find_map(|k| labels.get(*k).and_then(Value::as_str).map(str::to_string))
        .or_else(|| field_level(line));
    match level {
        Some(l) => ERROR_LEVELS.contains(&l.to_ascii_lowercase().as_str()),
        None => {
            let lower = line.to_ascii_lowercase();
            ERROR_WORDS.iter().any(|w| has_word(&lower, w))
        }
    }
}

/// The level a JSON or logfmt line names for itself.
fn field_level(line: &str) -> Option<String> {
    if let Some(obj) = json_object(line) {
        return ["level", "lvl", "severity"]
            .iter()
            .find_map(|k| obj.get(*k).and_then(Value::as_str).map(str::to_string));
    }
    ["level=", "lvl=", "severity="].iter().find_map(|k| logfmt_value(line, k))
}

fn has_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

fn json_object(line: &str) -> Option<serde_json::Map<String, Value>> {
    let t = line.trim();
    if !t.starts_with('{') {
        return None;
    }
    match serde_json::from_str::<Value>(t) {
        Ok(Value::Object(m)) => Some(m),
        _ => None,
    }
}

/// `key="quoted value"` or `key=value` in a logfmt line.
fn logfmt_value(line: &str, key: &str) -> Option<String> {
    let at = line.match_indices(key).find(|(i, _)| *i == 0 || line[..*i].ends_with(' '))?.0;
    let rest = &line[at + key.len()..];
    if let Some(quoted) = rest.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = quoted.chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => out.extend(chars.next()),
                '"' => return Some(out),
                c => out.push(c),
            }
        }
        return Some(out);
    }
    Some(rest.split(' ').next().unwrap_or_default().to_string())
}

/// What a line says: the message field of a JSON or logfmt line (with its
/// error beside it, when it has one), or the whole line.
pub fn message(line: &str) -> String {
    if let Some(obj) = json_object(line) {
        let text = |k: &str| obj.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
        let msg = ["msg", "message"].iter().find_map(|k| text(k));
        let err = ["error", "err", "exception"].iter().find_map(|k| text(k));
        return match (msg, err) {
            (Some(m), Some(e)) => format!("{m}: {e}"),
            (Some(m), None) => m,
            (None, Some(e)) => e,
            (None, None) => line.trim().to_string(),
        };
    }
    match (logfmt_value(line, "msg="), logfmt_value(line, "error=").or_else(|| logfmt_value(line, "err="))) {
        (Some(m), Some(e)) => format!("{m}: {e}"),
        (Some(m), None) => m,
        _ => line.trim().to_string(),
    }
}

/// Group one line (SIG-4).
pub fn group(line: &str) -> Grouped {
    let parts = normalize(&message(line));
    let key: String = parts.iter().map(Part::text).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    let name = key.chars().take(NAME_CHARS).collect();
    let needle = parts
        .iter()
        .filter_map(|p| match p {
            Part::Kept(s) => Some(s),
            Part::Out(_) => None,
        })
        // A JSON or logfmt line's message and error are two fields, joined
        // here by ": " that the raw line does not have.
        .flat_map(|s| s.split(['"', '\\', '\n', '\t', '`', ':']))
        .map(str::trim)
        .filter(|s| s.chars().count() >= NEEDLE_MIN)
        .max_by_key(|s| s.chars().count())
        .map(str::to_string);
    Grouped { key, name, needle }
}

/// A run of the message: as it was, or a stand-in for what was taken out.
#[derive(Debug, PartialEq)]
enum Part {
    Kept(String),
    Out(&'static str),
}

impl Part {
    fn text(&self) -> &str {
        match self {
            Part::Kept(s) => s,
            Part::Out(s) => s,
        }
    }
}

/// Take out what changes from one line of a problem to the next: quoted
/// strings, URLs' query strings, e-mail addresses, UUIDs, hex of eight or
/// more characters, and numbers.
fn normalize(msg: &str) -> Vec<Part> {
    let chars: Vec<char> = msg.chars().collect();
    let mut out: Vec<Part> = Vec::new();
    let mut kept = String::new();
    let flush = |kept: &mut String, out: &mut Vec<Part>, stand_in: Option<&'static str>| {
        if !kept.is_empty() {
            out.push(Part::Kept(std::mem::take(kept)));
        }
        if let Some(s) = stand_in {
            out.push(Part::Out(s));
        }
    };
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        // A quote that opens a string: not an apostrophe inside a word.
        if matches!(c, '"' | '\'' | '`') && !(c == '\'' && i > 0 && chars[i - 1].is_alphanumeric()) {
            if let Some(end) = chars[i + 1..].iter().position(|&q| q == c) {
                flush(&mut kept, &mut out, Some("\"…\""));
                i += end + 2;
                continue;
            }
        }
        // A query string, up to the next space.
        if c == '?' && i + 1 < chars.len() && !chars[i + 1].is_whitespace() && i > 0 && !chars[i - 1].is_whitespace() {
            let end = chars[i..].iter().position(|c| c.is_whitespace()).map_or(chars.len(), |p| i + p);
            flush(&mut kept, &mut out, Some("?…"));
            i = end;
            continue;
        }
        if is_word_char(c) && (i == 0 || !is_word_char(chars[i - 1])) {
            let end = chars[i..].iter().position(|&c| !is_token_char(c)).map_or(chars.len(), |p| i + p);
            let token: String = chars[i..end].iter().collect();
            if let Some((len, stand_in)) = taken_out(&token) {
                flush(&mut kept, &mut out, Some(stand_in));
                i += len;
                continue;
            }
            // A word: keep it, with its digits taken out (`user42` is `user<n>`).
            let word_end = chars[i..].iter().position(|&c| !is_word_char(c)).map_or(chars.len(), |p| i + p);
            for &w in &chars[i..word_end] {
                if w.is_ascii_digit() {
                    if !matches!(out.last(), Some(Part::Out("<n>"))) || !kept.is_empty() {
                        flush(&mut kept, &mut out, Some("<n>"));
                    }
                } else {
                    kept.push(w);
                }
            }
            i = word_end;
            continue;
        }
        kept.push(c);
        i += 1;
    }
    flush(&mut kept, &mut out, None);
    out
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// What an e-mail address or an id can be made of.
fn is_token_char(c: char) -> bool {
    is_word_char(c) || matches!(c, '-' | '.' | '@' | '+')
}

/// The leading run of `token` that is an e-mail address, a UUID or hex of
/// eight or more, with its stand-in.
fn taken_out(token: &str) -> Option<(usize, &'static str)> {
    let token = token.trim_end_matches(['.', '-']);
    if let Some(at) = token.find('@') {
        let domain = &token[at + 1..];
        if at > 0 && domain.contains('.') && !domain.starts_with('.') {
            return Some((token.chars().count(), "<email>"));
        }
    }
    if is_uuid(token.get(..36).unwrap_or_default()) {
        return Some((36, "<id>"));
    }
    let hex = token.chars().take_while(char::is_ascii_hexdigit).count();
    let ends_there = token.chars().nth(hex).is_none_or(|c| !is_word_char(c));
    // A run of hex letters alone is a word ("deadline" is not, "facade" is
    // short): an id has digits in it.
    if hex >= 8 && ends_there && token.chars().take(hex).any(|c| c.is_ascii_digit()) {
        return Some((hex, "<id>"));
    }
    None
}

fn is_uuid(s: &str) -> bool {
    s.len() == 36
        && s.char_indices().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { c == '-' } else { c.is_ascii_hexdigit() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lines_that_differ_only_in_numbers_and_ids_are_one_problem() {
        let a = group("payment 4412 failed for order 550e8400-e29b-41d4-a716-446655440000 after 153ms");
        let b = group("payment 9 failed for order 123e4567-e89b-12d3-a456-426614174000 after 2041ms");
        assert_eq!(a.key, b.key);
        assert_eq!(a.key, "payment <n> failed for order <id> after <n>ms");
    }

    #[test]
    fn quoted_strings_emails_hex_and_query_strings_are_taken_out() {
        let g = group(
            "user ada@example.com: cannot open \"/tmp/x 1\" at https://api.acme.dev/v1/pay?token=abc&n=2 commit 9f8e7d6c5b",
        );
        assert_eq!(g.key, "user <email>: cannot open \"…\" at https://api.acme.dev/v<n>/pay?… commit <id>");
    }

    #[test]
    fn a_word_made_only_of_hex_letters_is_kept() {
        assert_eq!(group("deadbeefcafe facade").key, "deadbeefcafe facade");
    }

    #[test]
    fn an_apostrophe_inside_a_word_does_not_open_a_quote() {
        assert_eq!(group("can't reach 'db-2' now").key, "can't reach \"…\" now");
    }

    #[test]
    fn a_json_line_is_grouped_by_its_message_and_error() {
        let line =
            r#"{"level":"error","msg":"charge failed","error":"card 4242 declined","ts":"2026-11-29T10:00:00Z"}"#;
        assert_eq!(group(line).key, "charge failed: card <n> declined");
    }

    #[test]
    fn a_logfmt_line_is_grouped_by_its_msg() {
        let line = r#"ts=2026-11-29T10:00:00Z level=error msg="queue full" size=1000"#;
        assert_eq!(group(line).key, "queue full");
    }

    #[test]
    fn the_name_is_the_first_200_characters() {
        let g = group(&"x".repeat(500));
        assert_eq!(g.name.chars().count(), 200);
    }

    #[test]
    fn the_needle_is_the_longest_piece_left_as_it_was() {
        let g = group("payment 4412 failed for order 550e8400-e29b-41d4-a716-446655440000");
        assert_eq!(g.needle.as_deref(), Some("failed for order"));
        assert_eq!(group("42 17").needle, None, "nothing long enough is left");
    }

    #[test]
    fn a_level_says_whether_a_line_is_an_error_before_its_words_do() {
        assert!(is_error(r#"{"level":"error","msg":"x"}"#, &json!({})));
        assert!(!is_error(r#"{"level":"info","msg":"0 errors"}"#, &json!({})));
        assert!(!is_error("level=warn msg=\"retrying after error\"", &json!({})));
        assert!(!is_error("panic: oh no", &json!({ "level": "info" })), "the stream's label is its level");
    }

    #[test]
    fn without_a_level_the_words_decide() {
        assert!(is_error("thread main panicked: Exception in handler", &json!({})));
        assert!(is_error("ERROR db timeout", &json!({})));
        assert!(!is_error("errors_total=3 terror", &json!({})), "only the whole word");
    }
}
