//! What a turn did, one tool call at a time, after TokenEconomizer's
//! `loopguard/state.py`: edits per file, error outputs, checks run, and how
//! often a failure repeats one seen before. Only counts and a short log of
//! actions are kept: never a file's contents, an edit or an output (ECON-8).

use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::sync::LazyLock;

use regex::Regex;

use crate::economy::observe::re;

/// A tool call, by what it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Shell,
    Edit,
    /// Reads a file or searches: its output is content, so an `assert` in
    /// it is no failure.
    Content,
    Other,
}

impl Kind {
    pub(crate) fn of(tool: &str) -> Kind {
        match tool {
            "Bash" => Kind::Shell,
            "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => Kind::Edit,
            "Read" | "Grep" | "Glob" | "LS" => Kind::Content,
            _ => Kind::Other,
        }
    }
}

/// One finished tool call, as the guard folds it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Call {
    pub tool: String,
    /// A shell call's command.
    pub command: Option<String>,
    /// The files an edit changed, by name.
    pub files: Vec<String>,
    /// What a search looked for.
    pub pattern: Option<String>,
    pub output: String,
    /// What the agent said: true for a failed call, false for one that did
    /// not, None when it did not say.
    pub failed: Option<bool>,
}

/// An output that says something failed, in any ecosystem: TokenEconomizer's
/// `ERR_RE`, which also reads TAP, mocha, rspec, JUnit and Go.
static ERROR: LazyLock<Regex> = LazyLock::new(|| {
    re(concat!(
        r"(?im)(Traceback \(most recent call last\)|\b\w*Error\b|\bFAILED\b|\bassert\b|",
        r"Exception|errors during collection|",
        r"^# fail [1-9]|^not ok \d|\b[1-9]\d* (?:failing|failures?)\b|Failures: [1-9]|",
        r"^(?-i:--- FAIL: |FAIL\t|FAIL$))",
    ))
});

/// What makes two failures the same once taken out of a line: numbers,
/// addresses and paths.
static VARYING: LazyLock<Regex> = LazyLock::new(|| re(r"0x[0-9a-f]+|\d+|/\S+"));

/// Actions kept for the judge.
const RECENT: usize = 40;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Spiral {
    pub calls: u32,
    pub edits: BTreeMap<String, u32>,
    pub error_outputs: u32,
    pub checks: u32,
    pub fails: BTreeMap<String, u32>,
    pub repeated_fails: u32,
    pub recent: Vec<String>,
}

/// The counts a turn that ended green leaves, for what is usual here.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Snapshot {
    pub churn: u32,
    pub files: u32,
    pub error_outputs: u32,
    pub stagnation: f64,
}

/// A failing output, known by its first error line with what varies taken
/// out: two runs that fail the same way hash the same.
fn failure(output: &str) -> Option<String> {
    let line = output.lines().find(|l| ERROR.is_match(l))?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    VARYING.replace_all(line, "").trim().hash(&mut hasher);
    Some(format!("{:08x}", hasher.finish() as u32))
}

/// A command as the log shows it: one line, cut short.
fn short(command: &str) -> String {
    let one: String = command.split_whitespace().collect::<Vec<_>>().join(" ");
    one.chars().take(90).collect()
}

impl Spiral {
    /// The most edits any one file had.
    pub(crate) fn churn(&self) -> u32 {
        self.edits.values().copied().max().unwrap_or(0)
    }

    pub(crate) fn files(&self) -> u32 {
        u32::try_from(self.edits.len()).unwrap_or(u32::MAX)
    }

    /// The share of failures that repeat one seen before: the agent changed
    /// something and the same failure came back.
    pub(crate) fn stagnation(&self) -> f64 {
        let total: u32 = self.fails.values().sum();
        if total == 0 {
            0.0
        } else {
            f64::from(self.repeated_fails) / f64::from(total)
        }
    }

    pub(crate) fn snapshot(&self) -> Snapshot {
        Snapshot {
            churn: self.churn(),
            files: self.files(),
            error_outputs: self.error_outputs,
            stagnation: self.stagnation(),
        }
    }

    /// Fold one call. `check` says it ran tests or a build; `shell_edits`
    /// are files a shell command wrote.
    pub(crate) fn fold(&mut self, call: &Call, check: bool, shell_edits: &[String]) {
        self.calls += 1;
        let kind = Kind::of(&call.tool);
        let mut action = call.tool.clone();
        for file in call.files.iter().chain(if kind == Kind::Shell { shell_edits } else { &[] }) {
            *self.edits.entry(file.clone()).or_default() += 1;
        }
        match kind {
            Kind::Edit if !call.files.is_empty() => action = format!("edit {}", call.files.join(", ")),
            Kind::Shell => action = format!("$ {}", short(call.command.as_deref().unwrap_or(""))),
            Kind::Content => {
                if let Some(pattern) = &call.pattern {
                    action = format!("{} {}", call.tool, pattern.chars().take(40).collect::<String>());
                } else if let Some(file) = call.files.first() {
                    action = format!("{} {file}", call.tool);
                }
            }
            _ => {}
        }
        if check {
            self.checks += 1;
        }
        // A call known to have worked fails nothing; a read only when the
        // tool itself failed; otherwise the output's own words decide. A
        // shell command's status after a pipe or `;` is the last command's:
        // `python3 -m unittest 2>&1 | tail` failing read as having worked,
        // and a real loop of 27 calls counted no errors at all.
        let can_fail = match kind {
            Kind::Content => call.failed == Some(true),
            Kind::Shell if status_hidden(call.command.as_deref().unwrap_or("")) => true,
            _ => call.failed != Some(false),
        };
        let mut tag = String::new();
        if can_fail && ERROR.is_match(&call.output) {
            self.error_outputs += 1;
            if let Some(sig) = failure(&call.output) {
                let seen = self.fails.entry(sig.clone()).or_default();
                if *seen > 0 {
                    self.repeated_fails += 1;
                }
                *seen += 1;
                tag = format!("  [err#{sig}]");
            }
        }
        self.recent.push(format!("{:>3}: {action}{tag}", self.calls));
        if self.recent.len() > RECENT {
            self.recent.remove(0);
        }
    }

    /// What the judge reads: the counts, how long turns here usually run,
    /// and the last actions. Nothing else of the turn (ECON-8).
    pub(crate) fn digest(&self, usual: Option<f64>, checked: &str) -> String {
        let mut out = format!(
            "turns={} edit_churn={} distinct_edit_files={} error_outputs={} test_runs={} \
             repeated_identical_failures={} stagnation={:.2}",
            self.calls,
            self.churn(),
            self.files(),
            self.error_outputs,
            self.checks,
            self.repeated_fails,
            self.stagnation(),
        );
        if let Some(usual) = usual.filter(|u| *u > 0.0) {
            out.push_str(&format!(
                "\nrepo_context: turns here usually end well within ~{usual:.0} tool calls; this one is at {} = \
                 {:.1}x that. {checked} A turn far past the usual length with recurring failures is likely a \
                 dead-end loop, even if it touches many files.",
                self.calls,
                f64::from(self.calls) / usual,
            ));
        }
        let from = self.recent.len().saturating_sub(24);
        out + "\nRecent actions (oldest->newest):\n" + &self.recent[from..].join("\n")
    }

    /// The redirect when no judge wrote one: the agent's own actions told
    /// back to it, and never to stop.
    pub(crate) fn redirect(&self) -> String {
        let busiest = self.edits.iter().max_by_key(|(_, n)| **n).map_or("one file", |(f, _)| f.as_str());
        format!(
            "Process check (automated, from Layer): so far you've made {} edits across {} file(s) (most to `{busiest}`) \
             and run {} check(s), and the same failure has come back {} time(s). This looks like a repetitive loop. \
             Do not stop: step back and try a materially different hypothesis. Re-read what the failing check \
             expects, consider a different file or root cause than the ones you've been editing, and verify the new \
             hypothesis directly before editing again.",
            self.edits.values().sum::<u32>(),
            self.files(),
            self.checks,
            self.repeated_fails,
        )
    }
}

/// Whether a shell command's exit status is someone else's: the last
/// command of a pipe or a list.
pub(crate) fn status_hidden(command: &str) -> bool {
    command.contains(['|', ';', '\n'])
}

/// The files a shell command writes, by name: `sed -i`, `perl -i`, a
/// redirect, `tee`. TokenEconomizer's `shell_edits.py` reads more (inline
/// Python, here-documents); these are the common ones.
pub(crate) fn shell_edits(command: &str) -> Vec<String> {
    let mut out = Vec::new();
    for segment in command.split(['\n', ';', '|', '&']) {
        let words: Vec<&str> = segment.split_whitespace().collect();
        let Some(head) = words.first() else { continue };
        let in_place = matches!(*head, "sed" | "perl" | "gsed")
            && words.iter().any(|w| {
                w.starts_with("-i")
                    || (w.starts_with("-") && !w.starts_with("--") && w.contains('i') && *head == "perl")
            });
        if in_place {
            if let Some(file) =
                words.iter().skip(1).rev().find(|w| !w.starts_with('-') && !w.starts_with('\'') && !w.starts_with('"'))
            {
                out.push(name(file));
            }
        }
        if *head == "tee" {
            out.extend(words.iter().skip(1).filter(|w| !w.starts_with('-')).map(|w| name(w)));
        }
        for (i, word) in words.iter().enumerate() {
            let target = match *word {
                ">" | ">>" | ">|" => words.get(i + 1).copied(),
                w if (w.starts_with(">>") || w.starts_with('>')) && !w.starts_with(">&") => {
                    Some(w.trim_start_matches(['>', '|']))
                }
                _ => None,
            };
            if let Some(t) = target.filter(|t| !t.is_empty() && !t.starts_with("/dev/") && !t.starts_with('&')) {
                out.push(name(t));
            }
        }
    }
    out.retain(|f| !f.is_empty());
    out.dedup();
    out
}

/// A path's last part, in either separator.
pub(crate) fn name(path: &str) -> String {
    path.trim_matches(['\'', '"']).replace('\\', "/").trim_end_matches('/').rsplit('/').next().unwrap_or("").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(command: &str, output: &str, failed: bool) -> Call {
        Call {
            tool: "Bash".into(),
            command: Some(command.into()),
            output: output.into(),
            failed: Some(failed),
            ..Call::default()
        }
    }

    #[test]
    fn a_repeated_failure_is_counted_once_per_repeat() {
        let mut s = Spiral::default();
        let fail = "FAILED tests/test_a.py::test_x - AssertionError: 3 != 4";
        s.fold(&shell("pytest", fail, true), true, &[]);
        s.fold(&shell("pytest", &fail.replace("3 != 4", "5 != 6"), true), true, &[]);
        s.fold(&shell("pytest", "ImportError: no module named x", true), true, &[]);
        assert_eq!((s.error_outputs, s.repeated_fails, s.checks), (3, 1, 3));
        assert!((s.stagnation() - 1.0 / 3.0).abs() < 1e-9);
    }

    #[test]
    fn a_failing_check_behind_a_pipe_is_a_failure_though_the_pipe_worked() {
        let mut s = Spiral::default();
        let out = "Traceback (most recent call last):\nAssertionError: 'a' != 'b'\nFAILED (failures=1)";
        s.fold(&shell("python3 -m unittest -q 2>&1 | tail -6", out, false), true, &[]);
        s.fold(&shell("python3 -m unittest -q 2>&1 | tail -6", out, false), true, &[]);
        assert_eq!((s.error_outputs, s.repeated_fails), (2, 1));
    }

    #[test]
    fn a_call_that_worked_or_a_file_read_is_no_failure() {
        let mut s = Spiral::default();
        s.fold(&shell("cat log", "TypeError somewhere", false), false, &[]);
        let read =
            Call { tool: "Read".into(), files: vec!["test_a.py".into()], output: "assert x".into(), ..Call::default() };
        s.fold(&read, false, &[]);
        assert_eq!(s.error_outputs, 0);
    }

    #[test]
    fn edits_count_per_file_whether_a_tool_or_the_shell_made_them() {
        let mut s = Spiral::default();
        let edit = Call { tool: "Edit".into(), files: vec!["mod.py".into()], ..Call::default() };
        s.fold(&edit, false, &[]);
        s.fold(&edit, false, &[]);
        s.fold(&shell("sed -i 's/a/b/' src/mod.py", "", false), false, &shell_edits("sed -i 's/a/b/' src/mod.py"));
        assert_eq!((s.churn(), s.files()), (3, 1));
    }

    #[test]
    fn the_shell_writes_with_sed_redirects_and_tee_but_not_to_dev_null() {
        assert_eq!(shell_edits("sed -i '' 's/x/y/' a/b.rs"), vec!["b.rs"]);
        assert_eq!(shell_edits("echo hi > out.txt && cat x 2>/dev/null"), vec!["out.txt"]);
        assert_eq!(shell_edits("make | tee build.log"), vec!["build.log"]);
        assert!(shell_edits("cargo test 2>&1").is_empty());
    }

    #[test]
    fn the_digest_names_actions_and_failures_never_what_they_printed() {
        let mut s = Spiral::default();
        s.fold(&shell("pytest -x", "SECRET_VALUE\nAssertionError: boom", true), true, &[]);
        let d = s.digest(Some(10.0), "The last check failed.");
        assert!(d.contains("$ pytest -x") && d.contains("[err#") && d.contains("10"));
        assert!(!d.contains("SECRET_VALUE") && !d.contains("boom"));
    }
}
