//! Keeping an agent in its task folder (PANE-27).
//!
//! macOS's own sandbox (Seatbelt, through `sandbox-exec`) around the whole
//! agent: the one Claude Code and Codex put around each command they run.
//! Not a virtual machine, so the agent keeps the Mac's tools, its sign-in and
//! its speed; a Linux VM would have had neither Xcode nor the keychain, and a
//! macOS one is gigabytes each and two to a Mac.
//!
//! The profile allows everything but writing, then gives writing back where an
//! agent's work and its own state go; in the home folder it takes reading away
//! too, and gives it back for settings, tools, the task and the repos. Every
//! folder of the app's comes from its config (`Folders`). A sandbox cannot
//! start inside another (`sandbox_apply: Operation not permitted`), which is
//! why Codex is started without its own (`agents::mode_args`).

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

/// What tools read in the home folder's ordinary folders, besides the
/// writable ones: the preferences `defaults` reads, and Xcode's.
const HOME_READABLE: &[&str] = &["Library/Preferences", "Library/Developer"];

/// Settings in those folders whose hooks run commands: written from inside,
/// they would run outside it, in the user's own sessions.
const HOME_LOCKED: &[&str] = &[".claude/settings.json", ".gemini/settings.json"];

/// Keys and tokens for other services. The app pushes, with the user's keys,
/// so an agent needs none of them.
const HOME_UNREADABLE: &[&str] = &[".ssh", ".aws", ".gnupg", ".kube", ".config/gh", ".netrc", ".git-credentials"];

/// What `ssh` reads to push with a key an SSH agent holds: where the agent
/// is, which key to ask it for and whom it trusts. A private key is none of
/// these.
const SSH_PUBLIC: &str = "/\\.ssh/(config|known_hosts|[^/]+\\.pub)$";

/// Where the AWS CLI and SDKs keep the tokens they renew, written only when
/// agents may use AWS. Never `config`: its `credential_process` is a command.
const AWS_CACHES: &[&str] = &[".aws/sso/cache", ".aws/cli/cache", ".aws/login/cache", ".aws/boto/cache"];

/// What leaves a command to run outside the sandbox later, as the user.
const NOT_RUN: &[&str] = &["/bin/launchctl", "/usr/bin/crontab"];

/// The app's folders, as its config records them (PANE-27), read again as
/// each agent starts: a repository added a minute ago is open to the next.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Folders {
    /// Every profile's task folder location: hidden folders, which the
    /// home folder's rule would otherwise open.
    pub(crate) roots: Vec<PathBuf>,
    /// This profile's tasks' folders.
    pub(crate) tasks: Vec<PathBuf>,
    /// The Repos tab's repositories: each one's clone, read only.
    pub(crate) clones: Vec<PathBuf>,
    /// The app's copy of each, which a task's commits write into (REPO-4).
    pub(crate) copies: Vec<PathBuf>,
    /// The profile's own folder, where the files the app hands an agent are.
    pub(crate) app: Option<PathBuf>,
    /// Agents may use AWS, from Settings.
    pub(crate) aws: bool,
    /// The user lets agents push: what `ssh` and `gh` read for it is open.
    pub(crate) push: bool,
}

impl Folders {
    /// From the config as it is now, and the other profiles' and builds'
    /// (§25), whose tasks are no business of this profile's agents.
    pub(crate) fn of(config: &crate::config::ConfigStore) -> Folders {
        let mut roots = vec![config.worktree_root()];
        let mut folders = config.with(|c| Folders {
            roots: Vec::new(),
            tasks: c.tasks.iter().map(|t| PathBuf::from(&t.root)).collect(),
            clones: c.projects.iter().map(|p| PathBuf::from(&p.path)).collect(),
            copies: c.projects.iter().filter_map(|p| p.store.as_deref()).map(PathBuf::from).collect(),
            app: Some(config.folder().to_path_buf()),
            aws: c.ui.agents_aws,
            push: c.ui.agents_push,
        });
        // A task stays where it was made when the location changes.
        let parent = |root: &Path| root.parent().map(Path::to_path_buf);
        roots.extend(folders.tasks.iter().filter_map(|t| parent(t)));
        for other in config.other_configs() {
            roots.extend(other["worktree_root"].as_str().map(PathBuf::from));
            let tasks = other["tasks"].as_array().into_iter().flatten();
            roots.extend(tasks.filter_map(|t| t["root"].as_str()).filter_map(|r| parent(Path::new(r))));
        }
        // A profile that never chose a location records none: its default
        // (PROF-5) is where its tasks are.
        let registry = crate::profiles::read(&crate::profiles::current().base);
        roots.extend(registry.profiles.iter().map(|p| crate::profiles::root_of(&p.id)));
        folders.roots = roots;
        folders
    }

    /// Every agent's sandbox from now on takes its folders from the config
    /// as it starts; before the restore and anything else that starts one.
    pub(crate) fn follow<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
        use tauri::Manager;
        let config = app.clone();
        let folders = move || Folders::of(&config.state::<crate::commands::AppState>().config);
        app.state::<crate::commands::AppState>().ptys.set_sandbox_folders(folders);
    }
}

/// Where one agent may write and read, beyond the fixed places in the profile.
#[derive(Debug, PartialEq)]
pub(crate) struct Sandbox {
    task: PathBuf,
    home: PathBuf,
    /// Codex's own folder (`CODEX_HOME`, PANE-26), which is not the user's.
    codex_home: Option<PathBuf>,
    /// The app's copies of the repos: written, and read.
    copies: Vec<PathBuf>,
    /// Where tools keep their state (`XDG_STATE_HOME`): written, and read.
    state: Vec<PathBuf>,
    /// Every profile's task folder location, closed but for the task.
    roots: Vec<PathBuf>,
    /// Read only, after the locations close: the clones and the app's files.
    reads: Vec<PathBuf>,
    /// Read only, with the settings: tools on the `PATH` and linked dotfiles.
    tools: Vec<PathBuf>,
    /// `~/.aws` is read, and its token caches written.
    aws: bool,
    /// [`SSH_PUBLIC`] and `~/.config/gh` are read.
    push: bool,
}

impl Sandbox {
    /// The sandbox of an agent started in `cwd` with `args` and `env` (the
    /// app's own variables), where `var` reads the whole environment it gets.
    /// None without a home folder to keep it out of.
    pub(crate) fn for_agent(
        cwd: &Path,
        env: &[(String, String)],
        args: &[String],
        folders: &Folders,
        var: &dyn Fn(&str) -> Option<String>,
    ) -> Option<Sandbox> {
        let home = real(&std::env::home_dir()?);
        let cwd = real(cwd);
        let task = folders
            .tasks
            .iter()
            .map(|t| real(t))
            .filter(|t| cwd.starts_with(t))
            .max_by_key(|t| t.components().count())
            .unwrap_or_else(|| cwd.clone());
        let codex_home = env.iter().find(|(k, _)| k == "CODEX_HOME").map(|(_, v)| real(Path::new(v)));
        // Never the home folder or one above it: that would open, or close,
        // all of it.
        let keep = |list: Vec<PathBuf>| {
            let mut list: Vec<PathBuf> = list.into_iter().filter(|p| !home.starts_with(p)).collect();
            list.sort();
            list.dedup();
            list
        };
        let app = folders.app.as_deref().map(real);
        let handed = args.iter().map(String::as_str).chain(env.iter().map(|(_, v)| v.as_str()));
        let handed = handed
            .map(|a| a.strip_prefix('@').unwrap_or(a))
            .filter(|a| a.starts_with('/'))
            .map(|a| real(Path::new(a)))
            .filter(|p| app.as_ref().is_some_and(|app| p.starts_with(app) && p != app));
        let reads = folders.clones.iter().map(|c| real(c)).chain(handed).collect();
        let tools =
            on_path(var("PATH").as_deref(), &home).into_iter().chain(linked_settings(&home)).chain(git_includes(&home));
        let tools = tools.map(|t| real(&t)).collect();
        // Locks shared between tasks: a dev server's, giving each task's
        // worktree its own ports, failed to be made in a sandboxed one.
        let state = var("XDG_STATE_HOME").filter(|s| s.starts_with('/')).map(PathBuf::from);
        let state = state.unwrap_or_else(|| home.join(".local/state"));
        Some(Sandbox {
            copies: keep(folders.copies.iter().map(|c| real(c)).collect()),
            state: keep(vec![real(&state)]),
            roots: keep(folders.roots.iter().map(|r| real(r)).collect()),
            reads: keep(reads),
            tools: keep(tools),
            aws: folders.aws,
            push: folders.push,
            task,
            home,
            codex_home,
        })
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
        if let Some(codex) = &self.codex_home {
            param("CODEX_HOME", codex);
        }
        for (prefix, list) in self.lists() {
            for (i, path) in list.iter().enumerate() {
                param(&format!("{prefix}{i}"), path);
            }
        }
        args
    }

    fn lists(&self) -> [(&'static str, &[PathBuf]); 5] {
        [
            ("COPY", &self.copies),
            ("STATE", &self.state),
            ("ROOT", &self.roots),
            ("READ", &self.reads),
            ("TOOL", &self.tools),
        ]
    }

    fn profile(&self) -> String {
        let home = |rel: &str| format!("(subpath (string-append (param \"HOME\") \"/{rel}\"))");
        let each = |prefix: &str, list: &[PathBuf]| -> Vec<String> {
            (0..list.len()).map(|i| format!("(subpath (param \"{prefix}{i}\"))")).collect()
        };
        let task = "(subpath (param \"TASK\"))".to_string();
        let mut writable = vec![
            task.clone(),
            "(subpath \"/private/tmp\")".into(),
            "(subpath \"/private/var/folders\")".into(),
            "(subpath \"/dev\")".into(),
            // `~/.claude.json`, and the copies Claude Code writes beside it
            // and renames over it.
            "(regex (string-append \"^\" (regex-quote (param \"HOME\")) \"/\\\\.claude\\\\.json\"))".into(),
        ];
        writable.extend(HOME_WRITABLE.iter().map(|rel| home(rel)));
        writable.extend(each("COPY", &self.copies));
        writable.extend(each("STATE", &self.state));
        if self.aws {
            writable.extend(AWS_CACHES.iter().map(|rel| home(rel)));
        }
        let mut locked: Vec<String> =
            HOME_LOCKED.iter().map(|rel| format!("(literal (string-append (param \"HOME\") \"/{rel}\"))")).collect();
        // In the home folder: its hidden files and folders, which are the
        // settings and tools, the folders tools read, and where links lead.
        let mut settings = vec!["(regex (string-append \"^\" (regex-quote (param \"HOME\")) \"/\\\\.\"))".to_string()];
        settings.extend(HOME_READABLE.iter().chain(HOME_WRITABLE).map(|rel| home(rel)));
        settings.extend(each("TOOL", &self.tools));
        let mut own = vec![task];
        own.extend(each("COPY", &self.copies));
        own.extend(each("STATE", &self.state));
        own.extend(each("READ", &self.reads));
        if self.codex_home.is_some() {
            writable.push("(subpath (param \"CODEX_HOME\"))".into());
            own.push("(subpath (param \"CODEX_HOME\"))".into());
            for name in ["config.toml", "hooks.json"] {
                locked.push(format!("(literal (string-append (param \"CODEX_HOME\") \"/{name}\"))"));
            }
        }
        let opened = |rel: &str| (self.aws && rel == ".aws") || (self.push && rel == ".config/gh");
        let unreadable = HOME_UNREADABLE.iter().filter(|rel| !opened(rel));
        let unreadable: Vec<String> = unreadable.map(|rel| home(rel)).collect();
        // After the keys' rule, which it has to beat.
        let ssh = if self.push {
            format!(
                "(allow file-read-data file-read*\n  (regex (string-append \"^\" (regex-quote (param \"HOME\")) \"{}\"))\n)\n",
                SSH_PUBLIC.replace('\\', "\\\\")
            )
        } else {
            String::new()
        };
        let not_run: Vec<String> = NOT_RUN.iter().map(|p| format!("(literal \"{p}\")")).collect();
        // A rule with no paths in it would match everything.
        let closed = match each("ROOT", &self.roots) {
            roots if roots.is_empty() => String::new(),
            roots => format!("(deny file-read-data\n  {}\n)\n", roots.join("\n  ")),
        };
        // The last rule that matches decides: writing is taken away, given
        // back where the agent works, then taken from the settings again;
        // reading in the home folder is taken away, given back for settings
        // and tools, taken from the task folders, and given back for the
        // task and the repos. Seeing that a file is there stays open, which
        // `realpath` and git's search for a repository need. The keys' rule
        // names `file-read-data` too: a `file-read*` deny alone lost to the
        // settings' `file-read-data` allow, and `cat ~/.ssh/...` worked while
        // `ls ~/.ssh` failed.
        format!(
            "(version 1)\n(allow default)\n(deny file-write*)\n(allow file-write*\n  {}\n)\n\
             (deny file-write*\n  {}\n)\n(deny file-read-data (subpath (param \"HOME\")))\n\
             (allow file-read-data\n  {}\n)\n{closed}(allow file-read-data\n  {}\n)\n\
             (deny file-read-data file-read*\n  {}\n)\n{ssh}(deny process-exec\n  {}\n)\n",
            writable.join("\n  "),
            locked.join("\n  "),
            settings.join("\n  "),
            own.join("\n  "),
            unreadable.join("\n  "),
            not_run.join("\n  "),
        )
    }
}

/// The folders on the agent's `PATH` in the home folder, and for one named
/// `bin`, the folder it is in: `~/flutter/bin/flutter` reads `~/flutter`.
fn on_path(path: Option<&str>, home: &Path) -> Vec<PathBuf> {
    let dirs = path.into_iter().flat_map(|p| p.split(':')).filter(|d| d.starts_with('/'));
    dirs.map(|d| real(Path::new(d)))
        .filter(|d| d.starts_with(home))
        .map(|d| match d.parent() {
            Some(up) if d.file_name() == Some("bin".as_ref()) && up != home => up.to_path_buf(),
            _ => d,
        })
        .collect()
}

/// Where the links among the home folder's hidden files, and in
/// `~/.config`, lead: dotfiles kept in a repository of their own. A linked
/// file's folder with it, for what it loads from beside itself.
fn linked_settings(home: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for dir in [home.to_path_buf(), home.join(".config")] {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let hidden = entry.file_name().to_string_lossy().starts_with('.');
            if (dir == home && !hidden) || !entry.file_type().is_ok_and(|t| t.is_symlink()) {
                continue;
            }
            let Ok(target) = std::fs::canonicalize(entry.path()) else { continue };
            out.extend(if target.is_dir() { Some(target) } else { target.parent().map(Path::to_path_buf) });
        }
    }
    out
}

/// The files git's settings include, and those they include. Git stops
/// at one it may not read ("unable to access … Operation not permitted"):
/// a `~/.gitconfig` taking the commit identity for every task from a file
/// in an ordinary folder stopped every git command in every task.
fn git_includes(home: &Path) -> Vec<PathBuf> {
    let mut todo = vec![home.join(".gitconfig"), home.join(".config/git/config")];
    let mut out: Vec<PathBuf> = Vec::new();
    while let Some(file) = todo.pop() {
        let Ok(text) = std::fs::read_to_string(&file) else { continue };
        let mut including = false;
        for line in text.lines().map(str::trim) {
            if let Some(section) = line.strip_prefix('[') {
                including = section.to_ascii_lowercase().starts_with("include");
                continue;
            }
            let Some((key, value)) = line.split_once('=') else { continue };
            if !including || !key.trim().eq_ignore_ascii_case("path") || out.len() >= 32 {
                continue;
            }
            let value = value.split(['#', ';']).next().unwrap_or("").trim().trim_matches('"');
            let path = match value.strip_prefix("~/") {
                Some(rest) => home.join(rest),
                None => file.parent().unwrap_or(home).join(value),
            };
            if !value.is_empty() && !out.contains(&path) {
                out.push(path.clone());
                todo.push(path);
            }
        }
    }
    out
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

    /// A task folder location with two tasks, each with a checkout, the
    /// app's copy of their repository, and a clone of it elsewhere; and the
    /// config's folders for them.
    fn location(name: &str) -> (PathBuf, Folders) {
        let root = scratch(name);
        for dir in [".repos/api.git", "ACME-1/api/src", "ACME-2/api", "clones/api", "_chat/room"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        let folders = Folders {
            roots: vec![root.clone()],
            tasks: vec![root.join("ACME-1"), root.join("ACME-2")],
            clones: vec![root.join("clones/api")],
            copies: vec![root.join(".repos/api.git")],
            app: None,
            aws: false,
            push: false,
        };
        (root, folders)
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

    /// Run `script` in the sandbox of an agent started in `cwd` with `args`,
    /// as a pane would start it.
    fn run(sandbox: &Sandbox, cwd: &Path, script: &str) -> std::process::Output {
        let mut command = Command::new(SANDBOX_EXEC);
        command.args(sandbox.args()).args(["/bin/sh", "-c", script]).current_dir(cwd);
        command.output().unwrap()
    }

    fn sandboxed(cwd: &Path, folders: &Folders, script: &str) -> std::process::Output {
        run(&Sandbox::for_agent(cwd, &[], &[], folders, &|_| None).unwrap(), cwd, script)
    }

    /// Files made in the home folder for a test, removed however it ends.
    struct InHome(Vec<PathBuf>);

    impl Drop for InHome {
        fn drop(&mut self) {
            for path in &self.0 {
                std::fs::remove_file(path).ok();
            }
        }
    }

    #[test]
    fn an_agent_in_a_checkout_has_the_whole_task_the_config_records() {
        let (root, folders) = location("find");
        let task = |cwd: &Path| Sandbox::for_agent(cwd, &[], &[], &folders, &|_| None).unwrap().task;
        assert_eq!(task(&root.join("ACME-1/api/src")), root.join("ACME-1"));
        // No task holds a chat's room: it is its own.
        assert_eq!(task(&root.join("_chat/room")), root.join("_chat/room"));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_home_folder_and_folders_above_it_are_never_opened_or_closed_whole() {
        let home = real(&std::env::home_dir().unwrap());
        let folders = Folders { roots: vec![home.clone(), PathBuf::from("/")], ..Folders::default() };
        let sandbox = Sandbox::for_agent(&home, &[], &[], &folders, &|_| Some("/usr/bin:/bin".into())).unwrap();
        assert!(sandbox.roots.is_empty() && !sandbox.tools.iter().any(|t| home.starts_with(t)));
        assert!(!sandbox.profile().contains("ROOT"), "a rule with no paths would close everything");
    }

    #[test]
    fn tools_on_the_path_open_their_folder_and_a_home_bin_only_itself() {
        let home = real(&std::env::home_dir().unwrap());
        let path = format!("{h}/flutter/bin:{h}/bin:{h}/Library/pnpm:/usr/bin", h = home.display());
        assert_eq!(on_path(Some(&path), &home), [home.join("flutter"), home.join("bin"), home.join("Library/pnpm")]);
    }

    #[test]
    fn only_the_files_the_app_hands_an_agent_are_opened_in_its_folder() {
        let (root, mut folders) = location("handed");
        let app = root.join("app");
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(app.join(".mcp.json"), "{}").unwrap();
        folders.app = Some(app.clone());
        let args = ["--mcp-config".to_string(), app.join(".mcp.json").to_string_lossy().into(), "/etc/hosts".into()];
        let env = [("APP".to_string(), app.to_string_lossy().to_string())];
        let sandbox = Sandbox::for_agent(&root.join("ACME-1"), &env, &args, &folders, &|_| None).unwrap();
        assert_eq!(sandbox.reads, [app.join(".mcp.json"), root.join("clones/api")]);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_sandboxed_agent_cannot_read_a_key_it_knows_the_name_of() {
        if !can_sandbox() {
            return;
        }
        let (root, folders) = location("named-key");
        // A home of the test's own, so nobody's real keys are touched.
        let home = scratch("key-home");
        let files = [".ssh/id", ".aws/credentials", ".gnupg/key", ".kube/config", ".config/gh/hosts.yml", ".netrc"];
        for file in files {
            std::fs::create_dir_all(home.join(file).parent().unwrap()).unwrap();
            std::fs::write(home.join(file), "secret").unwrap();
        }
        let script: Vec<String> =
            files.iter().map(|f| format!("cat '{}' 2>/dev/null", home.join(f).display())).collect();
        let task = root.join("ACME-1/api");
        let mut sandbox = Sandbox::for_agent(&task, &[], &[], &folders, &|_| None).unwrap();
        sandbox.home = home.clone();
        let out = run(&sandbox, &task, &script.join("; "));
        assert_eq!(String::from_utf8_lossy(&out.stdout), "");
        std::fs::remove_dir_all(&root).ok();
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn aws_is_closed_until_allowed_and_then_only_its_caches_are_written() {
        if !can_sandbox() {
            return;
        }
        let (root, mut folders) = location("aws");
        // A home of the test's own, so nobody's real profiles are touched.
        let home = scratch("aws-home");
        std::fs::create_dir_all(home.join(".aws/sso/cache")).unwrap();
        std::fs::write(home.join(".aws/config"), "x").unwrap();
        let script = format!(
            "if cat '{aws}/config' >/dev/null 2>&1; then echo read; else echo no; fi; \
             if touch '{aws}/sso/cache/token' 2>/dev/null; then echo renewed; else echo no; fi; \
             if echo y 2>/dev/null >> '{aws}/config'; then echo changed; else echo no; fi",
            aws = home.join(".aws").display(),
        );
        let task = root.join("ACME-1/api");
        for (allowed, expected) in [(false, ["no", "no", "no"]), (true, ["read", "renewed", "no"])] {
            folders.aws = allowed;
            let mut sandbox = Sandbox::for_agent(&task, &[], &[], &folders, &|_| None).unwrap();
            sandbox.home = home.clone();
            let out = run(&sandbox, &task, &script);
            let seen: Vec<String> = String::from_utf8_lossy(&out.stdout).lines().map(String::from).collect();
            assert_eq!(seen, expected, "{}", String::from_utf8_lossy(&out.stderr));
        }
        std::fs::remove_dir_all(&root).ok();
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn pushing_opens_what_ssh_and_gh_read_and_never_a_private_key() {
        if !can_sandbox() {
            return;
        }
        let (root, mut folders) = location("push");
        // A home of the test's own, so nobody's real keys are touched.
        let home = scratch("push-home");
        let files = [".ssh/config", ".ssh/known_hosts", ".ssh/key.pub", ".config/gh/hosts.yml", ".ssh/id_ed25519"];
        for file in files {
            std::fs::create_dir_all(home.join(file).parent().unwrap()).unwrap();
            std::fs::write(home.join(file), "x").unwrap();
        }
        let script: Vec<String> = files
            .iter()
            .map(|f| format!("if cat '{}' >/dev/null 2>&1; then echo read; else echo no; fi", home.join(f).display()))
            .collect();
        let task = root.join("ACME-1/api");
        for (allowed, expected) in [(false, ["no"; 5]), (true, ["read", "read", "read", "read", "no"])] {
            folders.push = allowed;
            let mut sandbox = Sandbox::for_agent(&task, &[], &[], &folders, &|_| None).unwrap();
            sandbox.home = home.clone();
            let out = run(&sandbox, &task, &script.join("; "));
            let seen: Vec<String> = String::from_utf8_lossy(&out.stdout).lines().map(String::from).collect();
            assert_eq!(seen, expected, "{}", String::from_utf8_lossy(&out.stderr));
        }
        std::fs::remove_dir_all(&root).ok();
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_sandboxed_agent_writes_its_task_but_not_another_task_or_home() {
        if !can_sandbox() {
            return;
        }
        let (root, folders) = location("write");
        let out = sandboxed(
            &root.join("ACME-1/api"),
            &folders,
            &format!(
                "touch '{task}/made' && touch '{repos}/made' && \
                 if touch '{other}/made' 2>/dev/null; then echo other; fi; \
                 if touch '{clone}/made' 2>/dev/null; then echo clone; fi; \
                 if touch \"$HOME/.vl-sandbox-escape\" 2>/dev/null; then echo home; fi",
                task = root.join("ACME-1/api").display(),
                repos = root.join(".repos/api.git").display(),
                other = root.join("ACME-2/api").display(),
                clone = root.join("clones/api").display(),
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
    fn a_sandboxed_agent_reads_its_task_the_repos_and_settings_but_not_another_task_or_home() {
        if !can_sandbox() {
            return;
        }
        let (root, folders) = location("read");
        for file in ["ACME-1/api/mine", "ACME-2/api/theirs", "clones/api/README", ".repos/api.git/HEAD"] {
            std::fs::write(root.join(file), "x").unwrap();
        }
        let home = std::env::home_dir().unwrap();
        let id = uuid::Uuid::new_v4();
        let (setting, document) = (home.join(format!(".vl-sandbox-{id}")), home.join(format!("vl-sandbox-{id}")));
        let _made = InHome(vec![setting.clone(), document.clone()]);
        std::fs::write(&setting, "x").unwrap();
        std::fs::write(&document, "x").unwrap();
        let read =
            |path: &Path| format!("if cat '{}' >/dev/null 2>&1; then echo read; else echo no; fi", path.display());
        let script = [
            read(&root.join("ACME-1/api/mine")),
            read(&root.join("clones/api/README")),
            read(&root.join(".repos/api.git/HEAD")),
            read(&setting),
            read(&root.join("ACME-2/api/theirs")),
            read(&document),
            "if ls \"$HOME\" >/dev/null 2>&1; then echo read; else echo no; fi".into(),
        ];
        let out = sandboxed(&root.join("ACME-1/api"), &folders, &script.join("; "));
        let seen: Vec<String> = String::from_utf8_lossy(&out.stdout).lines().map(String::from).collect();
        assert_eq!(
            seen,
            ["read", "read", "read", "read", "no", "no", "no"],
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_sandboxed_agent_reads_no_keys_and_leaves_nothing_for_launchd() {
        if !can_sandbox() {
            return;
        }
        let (root, folders) = location("keys");
        let out = sandboxed(
            &root.join("ACME-1"),
            &folders,
            "if ls \"$HOME/.ssh\" >/dev/null 2>&1; then echo ssh; fi; \
             if /bin/launchctl list >/dev/null 2>&1; then echo launchctl; fi; \
             ls \"$HOME/.claude\" >/dev/null 2>&1 || test ! -e \"$HOME/.claude\" && echo settings-readable",
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "settings-readable");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn tools_keep_their_state_where_the_agents_environment_says_shared_by_every_task() {
        let home = real(&std::env::home_dir().unwrap());
        let (root, folders) = location("state");
        let state = |var: &dyn Fn(&str) -> Option<String>| {
            Sandbox::for_agent(&root.join("ACME-1"), &[], &[], &folders, var).unwrap().state
        };
        assert_eq!(state(&|_| None), [home.join(".local/state")]);
        let elsewhere = root.join("state");
        let var = |name: &str| (name == "XDG_STATE_HOME").then(|| elsewhere.to_string_lossy().to_string());
        assert_eq!(state(&var), std::slice::from_ref(&elsewhere));
        if can_sandbox() {
            std::fs::create_dir_all(&elsewhere).unwrap();
            for task in ["ACME-1", "ACME-2"] {
                let sandbox = Sandbox::for_agent(&root.join(task), &[], &[], &folders, &var).unwrap();
                let script =
                    format!("mkdir -p '{s}/portal' && echo {task} >> '{s}/portal/ports'", s = elsewhere.display());
                let out = run(&sandbox, &root.join(task), &script);
                assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            }
            assert_eq!(std::fs::read_to_string(elsewhere.join("portal/ports")).unwrap(), "ACME-1\nACME-2\n");
        }
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_folder_name_with_quotes_stays_a_name() {
        if !can_sandbox() {
            return;
        }
        let (root, folders) = location("quote");
        let odd = root.join("ACME-1/a\") (allow file-write* (subpath \"");
        std::fs::create_dir_all(&odd).unwrap();
        let out = sandboxed(&odd, &folders, "touch made && echo ok");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "ok", "{}", String::from_utf8_lossy(&out.stderr));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn codex_writes_its_own_folder_but_not_its_settings() {
        if !can_sandbox() {
            return;
        }
        let (root, folders) = location("codex");
        let codex = root.join("codex-home");
        std::fs::create_dir_all(&codex).unwrap();
        let env = [("CODEX_HOME".to_string(), codex.to_string_lossy().to_string())];
        let sandbox = Sandbox::for_agent(&root.join("ACME-1"), &env, &[], &folders, &|_| None).unwrap();
        let script = format!(
            "touch '{c}/sessions'; for f in config.toml hooks.json; do touch '{c}/'$f 2>/dev/null && echo $f; done; true",
            c = codex.display()
        );
        let out = run(&sandbox, &root.join("ACME-1"), &script);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(String::from_utf8_lossy(&out.stdout), "");
        assert!(
            codex.join("sessions").exists()
                && !codex.join("config.toml").exists()
                && !codex.join("hooks.json").exists()
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_files_gits_settings_include_are_opened_and_nothing_else_it_names() {
        let home = scratch("git");
        std::fs::create_dir_all(home.join("work")).unwrap();
        let settings =
            "[user]\n  path = not-an-include\n[includeIf \"gitdir:~/tasks/\"]\n  path = ~/work/.gitconfig ; work\n\
                        [include]\n\tpath = \"other.inc\"\n";
        std::fs::write(home.join(".gitconfig"), settings).unwrap();
        std::fs::write(home.join("work/.gitconfig"), "[include]\npath = nested.inc\n").unwrap();
        let opened = git_includes(&home);
        std::fs::remove_dir_all(&home).ok();
        assert_eq!(opened, [home.join("work/.gitconfig"), home.join("other.inc"), home.join("work/nested.inc")]);
    }
}
