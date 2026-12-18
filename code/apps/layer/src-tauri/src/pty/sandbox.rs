//! Keeping an agent in its task folder (PANE-27).
//!
//! macOS's own sandbox (Seatbelt, through `sandbox-exec`) around the whole
//! agent: the one Claude Code and Codex put around each command they run.
//! Not a virtual machine, so the agent keeps the Mac's tools, its sign-in and
//! its speed; a Linux VM would have had neither Xcode nor the keychain, and a
//! macOS one is gigabytes each and two to a Mac.
//!
//! The profile allows everything but writing, then gives writing back where an
//! agent's work and its own state go. A sandbox cannot start inside another
//! (`sandbox_apply: Operation not permitted`), which is why Codex is started
//! without its own (`agents::mode_args`).

use std::path::{Path, PathBuf};

pub(crate) const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

/// In the home folder: where the agent CLIs keep their state, and where build
/// tools keep their caches. Each is written by an ordinary run; without one, a
/// CLI failed at its start or `bun install` failed in every new task.
const HOME_WRITABLE: &[&str] = &[
    ".claude",
    ".gemini",
    ".copilot",
    ".pi",
    ".omp",
    ".local/share/opencode",
    ".local/state/opencode",
    ".cache",
    "Library/Caches",
    ".npm",
    ".bun/install/cache",
    ".cargo/registry",
    ".cargo/git",
    "go/pkg/mod",
    "Library/Developer/Xcode/DerivedData",
    // Claude Code writes a refreshed sign-in to the keychain itself, and the
    // keychain's file is written in its process: without it, an agent was
    // signed out when its token ran out.
    "Library/Keychains",
];

/// Settings in those folders whose hooks run commands: written from inside,
/// they would run outside it, in the user's own sessions.
const HOME_LOCKED: &[&str] = &[".claude/settings.json", ".gemini/settings.json"];

/// Keys and tokens for other services. The app pushes, with the user's keys,
/// so an agent needs none of them.
const HOME_UNREADABLE: &[&str] = &[".ssh", ".aws", ".gnupg", ".kube", ".config/gh", ".netrc", ".git-credentials"];

/// What leaves a command to run outside the sandbox later, as the user.
const NOT_RUN: &[&str] = &["/bin/launchctl", "/usr/bin/crontab"];

/// Where one agent may write, beyond the fixed places in the profile.
#[derive(Debug, PartialEq)]
pub(crate) struct Sandbox {
    task: PathBuf,
    repos: Option<PathBuf>,
    home: PathBuf,
    /// Codex's own folder (`CODEX_HOME`, PANE-26), which is not the user's.
    codex_home: Option<PathBuf>,
}

impl Sandbox {
    /// The sandbox of an agent started in `cwd`, with `env` over the login
    /// shell's. None without a home folder to keep it out of.
    pub(crate) fn for_agent(cwd: &Path, env: &[(String, String)]) -> Option<Sandbox> {
        let home = real(&std::env::home_dir()?);
        let (task, repos) = task_folder(&real(cwd));
        let codex_home = env.iter().find(|(k, _)| k == "CODEX_HOME").map(|(_, v)| real(Path::new(v)));
        Some(Sandbox { task, repos, home, codex_home })
    }

    /// `sandbox-exec`'s arguments, to go before the agent's own command.
    /// Paths go in as parameters, never into the profile's text, so no folder
    /// name is ever read as part of it.
    pub(crate) fn args(&self) -> Vec<String> {
        let mut args = vec!["-p".to_string(), self.profile()];
        let mut param = |name: &str, path: &Path| {
            args.push("-D".into());
            args.push(format!("{name}={}", path.to_string_lossy()));
        };
        param("TASK", &self.task);
        param("HOME", &self.home);
        if let Some(repos) = &self.repos {
            param("REPOS", repos);
        }
        if let Some(codex) = &self.codex_home {
            param("CODEX_HOME", codex);
        }
        args
    }

    fn profile(&self) -> String {
        let home = |rel: &str| format!("(string-append (param \"HOME\") \"/{rel}\")");
        let mut writable = vec![
            "(subpath (param \"TASK\"))".to_string(),
            "(subpath \"/private/tmp\")".into(),
            "(subpath \"/private/var/folders\")".into(),
            "(subpath \"/dev\")".into(),
            // `~/.claude.json`, and the copies Claude Code writes beside it
            // and renames over it.
            "(regex (string-append \"^\" (regex-quote (param \"HOME\")) \"/\\\\.claude\\\\.json\"))".into(),
        ];
        writable.extend(HOME_WRITABLE.iter().map(|rel| format!("(subpath {})", home(rel))));
        let mut locked: Vec<String> = HOME_LOCKED.iter().map(|rel| format!("(literal {})", home(rel))).collect();
        if self.repos.is_some() {
            writable.push("(subpath (param \"REPOS\"))".into());
        }
        if self.codex_home.is_some() {
            writable.push("(subpath (param \"CODEX_HOME\"))".into());
            for name in ["config.toml", "hooks.json"] {
                locked.push(format!("(literal (string-append (param \"CODEX_HOME\") \"/{name}\"))"));
            }
        }
        let unreadable: Vec<String> = HOME_UNREADABLE.iter().map(|rel| format!("(subpath {})", home(rel))).collect();
        let not_run: Vec<String> = NOT_RUN.iter().map(|p| format!("(literal \"{p}\")")).collect();
        // The last rule that matches decides: writing is taken away, given
        // back where the agent works, then taken from the settings again.
        format!(
            "(version 1)\n(allow default)\n(deny file-write*)\n(allow file-write*\n  {}\n)\n\
             (deny file-write*\n  {}\n)\n(deny file-read*\n  {}\n)\n(deny process-exec\n  {}\n)\n",
            writable.join("\n  "),
            locked.join("\n  "),
            unreadable.join("\n  "),
            not_run.join("\n  "),
        )
    }
}

/// The task folder of an agent started in `cwd`, and the app's copies of the
/// repos beside it (REPO-4): the folder just under the one that holds
/// `.repos`. Found from the folder, not the setting: a task stays where it was
/// made when the task folder location changes. Started anywhere else, only
/// `cwd` is its own.
fn task_folder(cwd: &Path) -> (PathBuf, Option<PathBuf>) {
    for root in cwd.ancestors().skip(1) {
        let repos = root.join(".repos");
        if repos.is_dir() {
            let task = cwd.strip_prefix(root).ok().and_then(|rest| rest.components().next()).map(|c| root.join(c));
            return (task.unwrap_or_else(|| cwd.to_path_buf()), Some(repos));
        }
    }
    (cwd.to_path_buf(), None)
}

/// The path the sandbox sees: it judges the file a link leads to, so a task
/// folder location reached through a link would otherwise be read-only.
fn real(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// A folder outside the temporary ones, which every sandbox may write:
    /// beside the test binary, in Cargo's `target`.
    fn scratch(name: &str) -> PathBuf {
        let exe = std::env::current_exe().unwrap();
        real(exe.parent().unwrap()).join(format!("vl-sandbox-{name}-{}", uuid::Uuid::new_v4()))
    }

    /// A task folder location with `.repos`, a task with a checkout in it,
    /// and a folder beside them that is no task's.
    fn location(name: &str) -> PathBuf {
        let root = scratch(name);
        std::fs::create_dir_all(root.join(".repos/api.git")).unwrap();
        std::fs::create_dir_all(root.join("ACME-1/api/src")).unwrap();
        std::fs::create_dir_all(root.join("ACME-2/api")).unwrap();
        root
    }

    /// Whether a sandbox can start here: not inside another, as when an
    /// agent in the app's sandbox runs these tests.
    fn can_sandbox() -> bool {
        let ok = Command::new(SANDBOX_EXEC).args(["-p", "(version 1)(allow default)", "/usr/bin/true"]).status();
        let ok = ok.is_ok_and(|s| s.success());
        if !ok {
            eprintln!("skipped: no sandbox can start inside this one");
        }
        ok
    }

    /// Run `script` in the sandbox of an agent started in `cwd`, as a pane
    /// would start it.
    fn sandboxed(cwd: &Path, script: &str) -> std::process::Output {
        let sandbox = Sandbox::for_agent(cwd, &[]).unwrap();
        Command::new(SANDBOX_EXEC)
            .args(sandbox.args())
            .args(["/bin/sh", "-c", script])
            .current_dir(cwd)
            .output()
            .unwrap()
    }

    #[test]
    fn an_agent_in_a_checkout_writes_to_its_whole_task_and_the_repo_copies() {
        let root = location("find");
        let (task, repos) = task_folder(&root.join("ACME-1/api/src"));
        assert_eq!(task, root.join("ACME-1"));
        assert_eq!(repos, Some(root.join(".repos")));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn an_agent_started_outside_the_task_folders_writes_only_where_it_started() {
        let dir = scratch("alone");
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(task_folder(&dir), (dir.clone(), None));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_sandboxed_agent_writes_its_task_but_not_another_task_or_home() {
        if !can_sandbox() {
            return;
        }
        let root = location("write");
        let out = sandboxed(
            &root.join("ACME-1/api"),
            &format!(
                "touch '{task}/made' && touch '{repos}/made' && \
                 if touch '{other}/made' 2>/dev/null; then echo other; fi; \
                 if touch \"$HOME/.vl-sandbox-escape\" 2>/dev/null; then echo home; fi",
                task = root.join("ACME-1/api").display(),
                repos = root.join(".repos/api.git").display(),
                other = root.join("ACME-2/api").display(),
            ),
        );
        let home = std::env::home_dir().unwrap().join(".vl-sandbox-escape");
        let escaped = home.exists();
        std::fs::remove_file(&home).ok();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert!(root.join("ACME-1/api/made").exists() && root.join(".repos/api.git/made").exists());
        assert_eq!(String::from_utf8_lossy(&out.stdout), "", "wrote where it should not");
        assert!(!escaped && !root.join("ACME-2/api/made").exists());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_sandboxed_agent_reads_no_keys_and_leaves_nothing_for_launchd() {
        if !can_sandbox() {
            return;
        }
        let root = location("keys");
        let out = sandboxed(
            &root.join("ACME-1"),
            "if ls \"$HOME/.ssh\" >/dev/null 2>&1; then echo ssh; fi; \
             if /bin/launchctl list >/dev/null 2>&1; then echo launchctl; fi; \
             ls \"$HOME\" >/dev/null && echo home-readable",
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "home-readable");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_folder_name_with_quotes_stays_a_name() {
        if !can_sandbox() {
            return;
        }
        let root = location("quote");
        let odd = root.join("ACME-1/a\") (allow file-write* (subpath \"");
        std::fs::create_dir_all(&odd).unwrap();
        let out = sandboxed(&odd, "touch made && echo ok");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "ok", "{}", String::from_utf8_lossy(&out.stderr));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn codex_writes_its_own_folder_but_not_its_settings() {
        if !can_sandbox() {
            return;
        }
        let root = location("codex");
        let codex = root.join("codex-home");
        std::fs::create_dir_all(&codex).unwrap();
        let env = [("CODEX_HOME".to_string(), codex.to_string_lossy().to_string())];
        let sandbox = Sandbox::for_agent(&root.join("ACME-1"), &env).unwrap();
        let out = Command::new(SANDBOX_EXEC)
            .args(sandbox.args())
            .args(["/bin/sh", "-c", "touch \"$0/sessions\"; for f in config.toml hooks.json; do touch \"$0/$f\" 2>/dev/null && echo $f; done; true"])
            .arg(&codex)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(String::from_utf8_lossy(&out.stdout), "");
        assert!(
            codex.join("sessions").exists()
                && !codex.join("config.toml").exists()
                && !codex.join("hooks.json").exists()
        );
        std::fs::remove_dir_all(&root).ok();
    }
}
