//! What a session's shell commands ran into (ECON-4), after
//! TokenEconomizer's `microskills/observe.py` with its `GENERIC`
//! vocabulary, which covers every ecosystem at once since one repository
//! may mix them.
//!
//! Each command is split into simple segments, and each segment that runs
//! an interpreter, the tests, a build or check, a package tool or a fetch
//! becomes an observation: what it meant to do (its intent), how it was
//! spelt (its form), and how it went, read from the output as an
//! environment error or as a sign that tests ran. Nothing here names a
//! repository, a path or a tool chain: the facts are learned from these.
//!
//! Left out of the port: Codex's `bash -lc` wrapper (only Claude Code's
//! sessions are read), the shell's directory carried from one call to the
//! next (a `cd` counts within its own command), and test labels and
//! version-control probes, which feed families not ported yet.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

mod words;
use words::*;

/// One call of the agent's shell tool, as its transcript has it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ShellCall {
    pub command: String,
    pub output: String,
    /// Claude Code said it did not fail (no `is_error`).
    pub ok: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Intent {
    RunInterpreter,
    RunTests,
    RunBuild,
    PackageTool,
    FetchRemote,
}

/// An error the environment produced, as opposed to the code under test.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Problem {
    ModuleMissing,
    CommandMissing,
    ScriptMissing,
    PermissionDenied,
    UsageError,
    ConnectionRefused,
    NameResolution,
    Unreachable,
}

impl Problem {
    /// The way the command was called fails here.
    fn is_form(self) -> bool {
        !self.is_network()
    }

    pub(crate) fn is_network(self) -> bool {
        matches!(self, Problem::ConnectionRefused | Problem::NameResolution | Problem::Unreachable)
    }

    /// As a fact says it.
    pub(crate) fn phrase(self) -> &'static str {
        match self {
            Problem::ModuleMissing => "a missing module",
            Problem::CommandMissing => "command not found",
            Problem::ScriptMissing => "a file-not-found error",
            Problem::PermissionDenied => "permission denied",
            Problem::UsageError => "a usage error",
            Problem::ConnectionRefused => "connection refused",
            Problem::NameResolution => "an unknown host",
            Problem::Unreachable => "an unreachable network",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// An `&&` chain may not have reached it.
    Unknown,
    Ran,
    Failed(Problem),
}

/// One classified command segment.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Observation {
    /// Which call of the session, in order.
    pub call: usize,
    pub intent: Intent,
    /// How it was spelt: its launcher and directory, its executable, and
    /// for some intents the subcommand (`cargo test`, `npm run lint`).
    pub form: String,
    head: String,
    pub hosts: Vec<String>,
    pub outcome: Outcome,
    /// Typed with `VAR=value` before it, which its form leaves out.
    pub env: bool,
    /// The "not found" line names this command, not one it started.
    pub not_found: bool,
    pub tests_ran: bool,
}

impl Observation {
    /// The way it was called fails here. A test runner that started and
    /// refused an option is a mistake in the arguments, not the form.
    pub(crate) fn failed(&self) -> bool {
        match self.outcome {
            // A usage error in a test run or a build is a wrong argument,
            // not a wrong way of starting it.
            Outcome::Failed(p) => {
                p.is_form() && !(matches!(self.intent, Intent::RunTests | Intent::RunBuild) && p == Problem::UsageError)
            }
            _ => false,
        }
    }

    /// It works. A test run must show tests running: one whose output was
    /// filtered away, or that stopped before any test, proves nothing.
    pub(crate) fn worked(&self) -> bool {
        self.outcome == Outcome::Ran && (self.intent != Intent::RunTests || self.tests_ran)
    }

    /// It worked exactly as typed: no `VAR=value` its form leaves out had
    /// to help.
    pub(crate) fn worked_as_typed(&self) -> bool {
        self.worked() && !self.env
    }
}

/// A form with no launcher, activation or explicit path.
pub(crate) fn is_bare(form: &str) -> bool {
    let head = form.split_whitespace().next().unwrap_or("");
    !head.contains('/')
        && !form.contains(" activate ")
        && !form.contains(" run ")
        && !form.contains(" exec ")
        && !["conda run", "poetry run", "pipenv run", "uv run", "npx ", "uvx ", "bunx "]
            .iter()
            .any(|p| form.starts_with(p))
}

/// The executable a form runs, by its last word: `ruff`, `npx ruff` and
/// `.venv/bin/ruff` all name `ruff`.
pub(crate) fn tool_of(form: &str) -> &str {
    form.split_whitespace().last().map(base).unwrap_or("")
}

fn base(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub(super) fn re(pattern: &str) -> Regex {
    // guard: allow panic — the patterns are literals in this file, and `every_pattern_compiles` builds each one.
    Regex::new(pattern).expect("a literal pattern")
}

/// In order: the first that matches names the problem.
static PROBLEMS: LazyLock<Vec<(Problem, Regex)>> = LazyLock::new(|| {
    vec![
        (
            Problem::ModuleMissing,
            re(r"(?i)ModuleNotFoundError|No module named|Cannot find module|ERR_MODULE_NOT_FOUND"),
        ),
        (Problem::CommandMissing, re(r"(?i)command not found|: not found\b|is not recognized")),
        // The interpreter started, but the script is not where it looked.
        (Problem::ScriptMissing, re(r"(?i)can't open file .*No such file or directory")),
        (Problem::PermissionDenied, re(r"(?i)Permission denied|EACCES")),
        (Problem::UsageError, re(r"(?im)^usage:|unrecognized arguments|no such option|error: argument|unknown option")),
        (
            Problem::ConnectionRefused,
            re(r"(?i)Connection refused|Failed to connect to|couldn't connect to|Could not connect|ECONNREFUSED"),
        ),
        (
            Problem::NameResolution,
            re(
                r"(?i)Could not resolve host|Temporary failure in name resolution|Name or service not known|getaddrinfo|nodename nor servname|ENOTFOUND",
            ),
        ),
        (
            Problem::Unreachable,
            re(
                r"(?i)Network is unreachable|No route to host|Connection timed out|Operation timed out|timed out after|ETIMEDOUT",
            ),
        ),
    ]
});

/// A runner's summary: tests were loaded and ran, passing or not.
static TESTS_RAN: LazyLock<Regex> = LazyLock::new(|| {
    re(concat!(
        r"(?m)\bRan [1-9]\d* tests?\b|\b[1-9]\d* (?:passed|failed|passing|failing)\b|\bcollected [1-9]\d* items?\b|",
        r"^ok\s+\S+\s+(?:[\d.]+s\b|\(cached\))|^--- (?:PASS|FAIL)\b|\btest result: (?:ok|FAILED)\b|",
        r"^OK \([1-9]\d* tests?, |^Tests: [1-9]\d*, Assertions: |",
        r"^\d+% tests passed(?:, \d+ tests failed)? out of [1-9]\d*|\b[1-9]\d* examples?, \d+ failures?\b|",
        r"^[1-9]\d* (?:runs|tests), \d+ assertions\b|\b(?:Passed|Failed)!\s+-|\bTests run: [1-9]\d*|",
        r"\bTests\s+[1-9]\d* (?:passed|failed)",
    ))
});

/// The command a "not found" line names, as bash and sh write it
/// (`bash: ruff: command not found`). zsh's is read before this, in
/// `missing_name`: this would find `zsh` in `zsh: command not found: ruff`.
static NOT_FOUND_NAME: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)([^\s:'\x22]+):\s+(?:command\s+)?not found\b|'([^']+)' is not recognized"));
static CD_FAILED: LazyLock<Regex> =
    LazyLock::new(|| re(r"\bcd: [^\n]*: (?:No such file or directory|Not a directory)"));
static URL_HOST: LazyLock<Regex> = LazyLock::new(|| re(r"https?://([^/\s'\x22`:]+)"));
static ENV_ASSIGN: LazyLock<Regex> = LazyLock::new(|| re(r#"^(?:[A-Za-z_][A-Za-z0-9_]*=(?:"[^"]*"|'[^']*'|\S+)\s+)+"#));
static ASSIGN_TOKEN: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-Za-z_][A-Za-z0-9_]*="));
static CD: LazyLock<Regex> = LazyLock::new(|| re(r#"^cd\s+(?:"([^"]+)"|'([^']+)'|([^\s;&|'"]+))\s*$"#));
static ACTIVATE: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(?:(?:source|\.)\s+\S*activate|(?:conda|mamba)\s+activate)\s+([\w.-]+)\s*$"));
static INTERP_VERSIONED: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:python|node)\d(?:\.\d+)?$"));

/// A heredoc's body, which is text and never a command.
fn without_heredocs(cmd: &str) -> String {
    let mut out = String::new();
    let mut lines = cmd.split('\n');
    while let Some(line) = lines.next() {
        out.push_str(line);
        out.push('\n');
        let Some(at) = line.find("<<").filter(|&at| !line[at..].starts_with("<<<")) else { continue };
        let rest = line[at + 2..].trim_start_matches('-').trim_start();
        let word: String =
            rest.trim_start_matches(['\'', '"']).chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
        if word.is_empty() {
            continue;
        }
        for body in lines.by_ref() {
            if body.trim() == word {
                break;
            }
        }
    }
    out
}

/// A command split into simple segments on `&&`, `||`, `;`, `|` and new
/// lines, outside quotes.
fn segments(cmd: &str) -> Vec<String> {
    let cmd = without_heredocs(cmd);
    let chars: Vec<char> = cmd.chars().collect();
    let (mut out, mut buf, mut quote) = (Vec::new(), String::new(), None);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            buf.push(c);
            if c == q {
                quote = None;
            } else if c == '\\' && i + 1 < chars.len() {
                buf.push(chars[i + 1]);
                i += 1;
            }
        } else if c == '"' || c == '\'' {
            quote = Some(c);
            buf.push(c);
        } else if c == '\n' || c == ';' || c == '|' || (c == '&' && chars.get(i + 1) == Some(&'&')) {
            out.push(std::mem::take(&mut buf));
            if (c == '&' || c == '|') && chars.get(i + 1) == Some(&c) {
                i += 1;
            }
        } else {
            buf.push(c);
        }
        i += 1;
    }
    out.push(buf);
    out.into_iter().map(|s| s.trim().trim_matches(['(', ')']).trim().to_string()).filter(|s| !s.is_empty()).collect()
}

/// The words after a wrapper such as `sudo` or `timeout`.
fn past_prefix<'a>(toks: &'a [&'a str], takes_value: &[&str]) -> &'a [&'a str] {
    let mut i = 1;
    while i < toks.len() && toks[i].starts_with('-') {
        let t = toks[i];
        i += 1;
        if t == "--" {
            break;
        }
        if t.starts_with("--") {
            if takes_value.contains(&t) {
                i += 1;
            }
            continue;
        }
        for (n, letter) in t.char_indices().skip(1) {
            if takes_value.contains(&format!("-{letter}").as_str()) {
                if n + letter.len_utf8() == t.len() {
                    i += 1;
                }
                break;
            }
        }
    }
    if toks[0] == "timeout" {
        i += 1;
    }
    &toks[i.min(toks.len())..]
}

/// The observations of one call. A `cd` or an activation earlier in the
/// command is part of how the rest of it runs, so it is carried into the
/// forms after it.
fn classify_command(cmd: &str, call: usize) -> Vec<Observation> {
    let mut obs = Vec::new();
    let (mut cd, mut activated) = (String::new(), String::new());
    for typed in segments(cmd) {
        let seg = ENV_ASSIGN.replace(&typed, "").trim().to_string();
        let mut env = seg != typed.trim();
        if seg.is_empty() {
            continue;
        }
        if let Some(m) = CD.captures(&seg) {
            let to = m.get(1).or(m.get(2)).or(m.get(3)).map(|m| m.as_str()).unwrap_or("");
            cd = format!("cd {to} &&");
            continue;
        }
        if let Some(m) = ACTIVATE.captures(&seg) {
            let how = if seg.starts_with("conda") || seg.starts_with("mamba") { "conda" } else { "source" };
            activated = format!("{how} activate {} &&", &m[1]);
            continue;
        }
        let mut prefix: Vec<String> = [cd.clone(), activated.clone()].into_iter().filter(|s| !s.is_empty()).collect();
        let words: Vec<&str> = seg.split_whitespace().collect();
        let mut toks: &[&str] = &words;
        // Launchers: `uv run --extra test pytest`, `npx -y eslint`, `bunx tsc`.
        if toks.len() > 2 && TOOL_RUNNERS.contains(&toks[0]) && (toks[1] == "run" || toks[1] == "exec") {
            let mut launcher = vec![toks[0], toks[1]];
            let mut i = 2;
            if ["poetry", "pipenv", "uv", "pdm", "hatch", "rye"].contains(&toks[0]) {
                while i < toks.len() && toks[i].starts_with('-') {
                    if toks[i] == "--" {
                        i += 1;
                        break;
                    }
                    launcher.push(toks[i]);
                    let valued =
                        ["--with", "--extra", "--group", "--python", "-p", "--package", "--project", "--directory"];
                    if valued.contains(&toks[i]) && i + 1 < toks.len() {
                        launcher.push(toks[i + 1]);
                        i += 1;
                    }
                    i += 1;
                }
            }
            prefix.push(launcher.join(" "));
            toks = &toks[i.min(toks.len())..];
        } else if toks.first() == Some(&"npx") || toks.first() == Some(&"bunx") {
            prefix.push(toks[0].to_string());
            let mut i = 1;
            while i < toks.len() && ["--yes", "-y", "--no-install", "--no", "--bun"].contains(&toks[i]) {
                i += 1;
            }
            toks = &toks[i.min(toks.len())..];
        } else if toks.len() > 1 && (toks[0] == "uvx" || (toks[0] == "pipx" && toks[1] == "run")) {
            let skip = if toks[0] == "uvx" { 1 } else { 2 };
            prefix.push(if toks[0] == "uvx" { "uvx".into() } else { "pipx run".into() });
            toks = &toks[skip..];
        }
        while let Some(first) = toks.first() {
            if ASSIGN_TOKEN.is_match(first) {
                env = true;
                toks = &toks[1..];
            } else if let Some((_, takes)) = PREFIX_HEADS.iter().find(|(h, _)| h == first) {
                if *first == "env" && toks[1..].iter().take_while(|t| t.starts_with('-')).next().is_some() {
                    env = true;
                }
                toks = past_prefix(toks, takes);
            } else {
                break;
            }
        }
        let Some(head) = toks.first() else { continue };
        let prefix = prefix.join(" ");
        if let Some(mut o) = classify(head, &toks[1..], &seg, &prefix, call) {
            o.env = env;
            obs.push(o);
        }
    }
    obs
}

fn classify(head: &str, rest: &[&str], seg: &str, prefix: &str, call: usize) -> Option<Observation> {
    let base = base(head);
    let form = |expr: String| if prefix.is_empty() { expr } else { format!("{prefix} {expr}") };
    let make = |intent: Intent, f: String| Observation {
        call,
        intent,
        form: form(f),
        head: head.to_string(),
        hosts: Vec::new(),
        outcome: Outcome::Unknown,
        env: false,
        not_found: false,
        tests_ran: false,
    };
    let first = rest.first().copied().unwrap_or("");
    let hosts = || URL_HOST.captures_iter(seg).map(|c| c[1].to_string()).collect::<Vec<_>>();

    if INTERPRETERS.contains(&base) || INTERP_VERSIONED.is_match(base) {
        if !rest.is_empty() && rest.iter().all(|t| ["--version", "-V", "-VV", "-v"].contains(t)) {
            return None;
        }
        if let Some(at) = rest.iter().position(|t| *t == "-m") {
            let module = rest.get(at + 1).copied().unwrap_or("");
            if RUNNER_MODULES.contains(&module) {
                return Some(make(Intent::RunTests, format!("{head} -m {module}")));
            }
            if BUILD_HEADS.contains(&module) {
                return Some(make(Intent::RunBuild, format!("{head} -m {module}")));
            }
        }
        // `bun test`, `deno test`, `bun run lint`, as their task tools.
        if !(base == "bun" || base == "deno") || !(first == "test" || first == "run") {
            return Some(make(Intent::RunInterpreter, head.to_string()));
        }
    }
    if RUNNER_HEADS.contains(&base) {
        return Some(make(Intent::RunTests, head.to_string()));
    }
    if (TASK_HEADS.contains(&base) || base == "deno") && first == "test" {
        return Some(make(Intent::RunTests, format!("{base} test")));
    }
    if base == "cargo" && first == "nextest" {
        return Some(make(Intent::RunTests, "cargo nextest run".into()));
    }
    if RUN_SCRIPT_HEADS.contains(&base) && first == "run" && rest.len() > 1 {
        let script = rest[1];
        let kind = script.split(':').next().unwrap_or("");
        if kind == "test" {
            return Some(make(Intent::RunTests, format!("{base} run {script}")));
        }
        if BUILD_SUBS.contains(&kind) {
            return Some(make(Intent::RunBuild, format!("{base} run {script}")));
        }
    }
    if TASK_HEADS.contains(&base) && BUILD_SUBS.contains(&first) {
        return Some(make(Intent::RunBuild, format!("{base} {first}")));
    }
    if BUILD_HEADS.contains(&base) {
        return Some(make(Intent::RunBuild, base.to_string()));
    }
    if FETCH_HEADS.contains(&base) {
        return Some(Observation { hosts: hosts(), ..make(Intent::FetchRemote, base.to_string()) });
    }
    if base == "git" {
        return GIT_FETCH_SUBS
            .contains(&first)
            .then(|| Observation { hosts: hosts(), ..make(Intent::FetchRemote, format!("git {first}")) });
    }
    if PACKAGE_TOOLS.contains(&base) {
        let installs = ["pip", "pip3", "npm", "yarn", "pnpm"].contains(&base)
            && ["install", "download", "add", "ci"].contains(&first);
        if installs {
            return Some(Observation { hosts: hosts(), ..make(Intent::FetchRemote, format!("{base} {first}")) });
        }
        return Some(make(Intent::PackageTool, base.to_string()));
    }
    None
}

fn problem_of(output: &str) -> Option<(Problem, &str)> {
    PROBLEMS.iter().find_map(|(p, rx)| {
        let m = rx.find(output)?;
        let start = output[..m.start()].rfind('\n').map_or(0, |n| n + 1);
        let end = output[m.end()..].find('\n').map_or(output.len(), |n| m.end() + n);
        Some((*p, &output[start..end]))
    })
}

fn missing_name(line: &str) -> Option<&str> {
    if let Some((_, after)) = line.split_once("command not found: ") {
        return after.split_whitespace().next().map(base);
    }
    let c = NOT_FOUND_NAME.captures(line)?;
    (1..=2).find_map(|i| c.get(i)).map(|m| base(m.as_str()))
}

/// Claude Code starts a failed command's output with its exit code.
fn exit_code(output: &str) -> Option<i32> {
    output.strip_prefix("Exit code ")?.split_whitespace().next()?.parse().ok()
}

/// Every observation of a session, with its outcome. Attribution inside a
/// compound command is conservative: an environment error goes to the
/// segment whose executable it names, else to the last one; a call that
/// succeeded ran every segment; a failed call with no environment error ran
/// only its first segment that does something, and says nothing of the rest.
pub(crate) fn observe(calls: &[ShellCall]) -> Vec<Observation> {
    let mut all = Vec::new();
    for (idx, call) in calls.iter().enumerate() {
        let out = call.output.as_str();
        if CD_FAILED.is_match(out) {
            continue; // stopped at its `cd`: nothing after it ran
        }
        let mut obs = classify_command(&call.command, idx);
        if obs.is_empty() {
            continue;
        }
        let ran_tests = TESTS_RAN.is_match(out);
        for o in &mut obs {
            o.tests_ran = o.intent == Intent::RunTests && ran_tests;
        }
        let doing = segments(&call.command)
            .iter()
            .filter(|s| !PASSTHROUGH.contains(&base(s.split_whitespace().next().unwrap_or(""))))
            .count();
        let homogeneous = doing == obs.len() && obs.iter().all(|o| o.intent == obs[0].intent);
        let success = exit_code(out).map_or(call.ok, |c| c == 0);
        let problem = problem_of(out);
        match problem {
            Some((p, line)) => {
                let named: Vec<usize> = if p.is_network() {
                    let fetches: Vec<usize> =
                        (0..obs.len()).filter(|&i| obs[i].intent == Intent::FetchRemote).collect();
                    let hit: Vec<usize> = fetches
                        .iter()
                        .copied()
                        .filter(|&i| obs[i].hosts.is_empty() || obs[i].hosts.iter().any(|h| out.contains(h.as_str())))
                        .collect();
                    if hit.is_empty() {
                        fetches
                    } else {
                        hit
                    }
                } else if let Some(m) = (p == Problem::CommandMissing).then(|| missing_name(line)).flatten() {
                    // Only the segment it names. A command a script runs
                    // that is missing (`bun run check` printing `zsh:
                    // command not found: biome`) says nothing of how the
                    // script was started.
                    (0..obs.len()).filter(|&i| base(&obs[i].head) == m).collect()
                } else {
                    (0..obs.len())
                        .filter(|&i| {
                            let h = base(&obs[i].head);
                            out.contains(obs[i].head.as_str()) || (!h.is_empty() && line.contains(h))
                        })
                        .collect()
                };
                let chosen = if !named.is_empty() {
                    named
                } else if !success {
                    vec![obs.len() - 1]
                } else {
                    Vec::new()
                };
                let missing = (p == Problem::CommandMissing).then(|| missing_name(line)).flatten();
                for &i in &chosen {
                    obs[i].outcome = Outcome::Failed(p);
                    obs[i].not_found = missing.is_some_and(|m| base(&obs[i].head) == m);
                }
                if success {
                    for o in obs.iter_mut().filter(|o| o.outcome == Outcome::Unknown) {
                        o.outcome = Outcome::Ran;
                    }
                }
            }
            None if success => obs.iter_mut().for_each(|o| o.outcome = Outcome::Ran),
            None => {
                if let Some(o) = obs.first_mut() {
                    o.outcome = Outcome::Ran;
                }
            }
        }
        for o in &mut obs {
            // Reachability needs a call that was only the fetch, exited 0
            // with real output and no network error.
            if o.intent == Intent::FetchRemote
                && o.outcome == Outcome::Ran
                && (!homogeneous || !success || out.trim().is_empty() || problem.is_some_and(|(p, _)| p.is_network()))
            {
                o.outcome = Outcome::Unknown;
            }
        }
        all.extend(obs);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(command: &str, output: &str, ok: bool) -> ShellCall {
        ShellCall { command: command.into(), output: output.into(), ok }
    }

    fn forms(cmd: &str) -> Vec<(Intent, String)> {
        classify_command(cmd, 0).into_iter().map(|o| (o.intent, o.form)).collect()
    }

    #[test]
    fn every_pattern_compiles() {
        assert_eq!(PROBLEMS.len(), 8);
        for rx in [
            &TESTS_RAN,
            &NOT_FOUND_NAME,
            &CD_FAILED,
            &URL_HOST,
            &ENV_ASSIGN,
            &ASSIGN_TOKEN,
            &CD,
            &ACTIVATE,
            &INTERP_VERSIONED,
        ] {
            LazyLock::force(rx);
        }
    }

    #[test]
    fn a_command_is_read_as_what_it_means_to_do_and_how_it_was_spelt() {
        assert_eq!(forms("cargo test --lib"), vec![(Intent::RunTests, "cargo test".into())]);
        assert_eq!(forms("cd web && npm run lint:fix"), vec![(Intent::RunBuild, "cd web && npm run lint:fix".into())]);
        assert_eq!(
            forms("uv run --extra test pytest -q"),
            vec![(Intent::RunTests, "uv run --extra test pytest".into())]
        );
        assert_eq!(forms("FOO=1 sudo -u bob python3 x.py"), vec![(Intent::RunInterpreter, "python3".into())]);
        assert_eq!(forms("npx -y tsc --noEmit"), vec![(Intent::RunBuild, "npx tsc".into())]);
        assert_eq!(forms("bun test scripts/a.test.ts"), vec![(Intent::RunTests, "bun test".into())]);
        assert_eq!(forms("git fetch origin"), vec![(Intent::FetchRemote, "git fetch".into())]);
        assert!(forms("git status && ls -la | head").is_empty());
    }

    #[test]
    fn a_heredoc_is_text_and_never_a_command() {
        let cmd = "cat > x.md <<'EOF'\npytest is how\nEOF\nruff check .";
        assert_eq!(forms(cmd), vec![(Intent::RunBuild, "ruff".into())]);
    }

    #[test]
    fn a_missing_command_is_put_on_the_segment_it_names() {
        let obs =
            observe(&[call("cd api && ruff check . && pytest", "Exit code 127\nzsh: command not found: ruff", false)]);
        assert_eq!(obs[0].outcome, Outcome::Failed(Problem::CommandMissing));
        assert!(obs[0].not_found && obs[0].failed());
        let bash = observe(&[call("ruff check .", "Exit code 127\nbash: ruff: command not found", false)]);
        assert!(bash[0].not_found);
        assert_eq!(obs[1].outcome, Outcome::Unknown);
    }

    #[test]
    fn a_test_run_works_only_when_tests_are_seen_running() {
        let ran = observe(&[call("pytest -q", "3 passed in 0.2s", true)]);
        assert!(ran[0].worked());
        let filtered = observe(&[call("pytest -q | grep FAILED", "", true)]);
        assert!(!filtered[0].worked());
        let typed_with_env = observe(&[call("PYTHONPATH=. pytest", "3 passed", true)]);
        assert!(typed_with_env[0].worked() && !typed_with_env[0].worked_as_typed());
    }

    #[test]
    fn a_refused_connection_is_put_on_the_fetch() {
        let obs = observe(&[call(
            "curl -s https://pypi.org/simple/x",
            "Exit code 7\ncurl: (7) Failed to connect to pypi.org port 443",
            false,
        )]);
        assert_eq!(obs[0].hosts, vec!["pypi.org".to_string()]);
        assert_eq!(obs[0].outcome, Outcome::Failed(Problem::ConnectionRefused));
    }
}
