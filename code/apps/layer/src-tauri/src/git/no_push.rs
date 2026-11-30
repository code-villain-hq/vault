//! Git configuration, given to a process in its environment, under which
//! every push it makes fails (EPIC-1).
//!
//! An epic's chat was told never to push, and once committed a fix in the
//! epic's worktree, pushed its branch and opened a pull request anyway: with
//! git and gh from its own shell, which none of Layer's own refusals see. A
//! hook could not stop it: the app's copies are bare and shared by every
//! task's worktree, and husky's `core.hooksPath` there takes the hooks from
//! the worktree itself. `GIT_CONFIG_*` reaches every git the agent runs,
//! whatever CLI it is, whichever `git` its PATH finds first, and `gh pr
//! create`, which pushes through git; `--no-verify` does not skip it, and
//! fetching still works.

/// Where a push goes instead: no repository, so git fails naming it, and
/// what it is named says why to whoever reads the error. No `:`, or git
/// would take it for a host.
fn refusal(why: &str) -> String {
    let why: String = why.chars().filter(|c| c.is_alphanumeric() || " -_.".contains(*c)).collect();
    format!("{} - Layer never pushes from here -- ", why.trim())
}

/// The starts of the push URLs rewritten, for a push to a URL or a remote
/// other than `origin`. git ignores these for a remote with a push URL of its
/// own, so `origin`'s is set as well.
const URLS: [&str; 7] = ["/", "https://", "http://", "ssh://", "git://", "git@", "file://"];

/// The environment that refuses every push, saying `why`. `theirs` is the
/// `GIT_CONFIG_COUNT` the process would have had otherwise: its entries are
/// kept, and these follow them.
pub fn refusing_pushes(why: &str, theirs: Option<&str>) -> Vec<(String, String)> {
    let to = refusal(why);
    let mut config = vec![("remote.origin.pushurl".to_string(), to.clone())];
    config.extend(URLS.iter().map(|from| (format!("url.{to}.pushInsteadOf"), from.to_string())));
    let first: usize = theirs.and_then(|n| n.trim().parse().ok()).unwrap_or(0);
    let mut env = vec![("GIT_CONFIG_COUNT".to_string(), (first + config.len()).to_string())];
    for (i, (key, value)) in config.into_iter().enumerate() {
        env.push((format!("GIT_CONFIG_KEY_{}", first + i), key));
        env.push((format!("GIT_CONFIG_VALUE_{}", first + i), value));
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// git as the agent runs it: `command` already gives the tests one
    /// entry of their own, as a user's environment may.
    fn git(dir: &Path, args: &[&str], env: &[(String, String)]) -> std::process::Output {
        super::super::command(dir, args).envs(env.iter().map(|(k, v)| (k, v))).output().unwrap()
    }

    #[test]
    fn under_it_no_push_reaches_any_remote_and_fetching_still_works() {
        let root = std::env::temp_dir().join(format!("vl-no-push-{}", uuid::Uuid::new_v4()));
        let origin = root.join("origin.git");
        std::fs::create_dir_all(&origin).unwrap();
        let none = Vec::new();
        assert!(git(&origin, &["init", "-q", "--bare", "-b", "main"], &none).status.success());
        let wt = root.join("wt");
        git(&root, &["clone", "-q", origin.to_str().unwrap(), wt.to_str().unwrap()], &none);
        let who = ["-c", "user.email=test@villain.local", "-c", "user.name=Test"];
        git(&wt, &[&who[..], &["commit", "-q", "--allow-empty", "-m", "spec"]].concat(), &none);

        let env = refusing_pushes("ACME-7 is an epic", Some("1"));
        let url = format!("file://{}", origin.display());
        for push in [
            vec!["push", "-u", "origin", "HEAD:refs/heads/ACME-7"],
            vec!["push", "--no-verify", "origin", "HEAD:refs/heads/ACME-7"],
            vec!["push", origin.to_str().unwrap(), "HEAD:refs/heads/ACME-7"],
            vec!["push", &url, "HEAD:refs/heads/ACME-7"],
        ] {
            let out = git(&wt, &push, &env);
            let said = String::from_utf8_lossy(&out.stderr);
            assert!(!out.status.success(), "{push:?} went through");
            assert!(said.contains("ACME-7 is an epic - Layer never pushes from here"), "{push:?}: {said}");
        }
        assert!(git(&wt, &["fetch", "-q", "origin"], &env).status.success());
        let branches = git(&origin, &["branch", "--list"], &none);
        assert!(branches.stdout.is_empty(), "nothing reached origin");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn what_the_process_had_in_its_git_config_is_kept_before_it() {
        let env = refusing_pushes("ACME-7: an epic", Some("2"));
        assert_eq!(env[0], ("GIT_CONFIG_COUNT".to_string(), "10".to_string()));
        assert_eq!(env[1].0, "GIT_CONFIG_KEY_2");
        assert!(!env[2].1.contains(':'), "a colon makes git look for a host: {}", env[2].1);
        assert_eq!(refusing_pushes("x", None)[1].0, "GIT_CONFIG_KEY_0");
    }
}
