//! A time limit for git commands that talk to a remote.
//!
//! git waits on ssh, and ssh waits on the key agent, for as long as either
//! takes. A Secretive agent that hung after days of uptime left six fetches
//! waiting for 40 minutes, and Update from base said "Fetching and
//! updating…" until the app was quit. Nothing in git or ssh times out a key
//! agent that has stopped answering, so the app does.

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Command, Output, Stdio};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::error::Error;

/// Words every "stopped" error carries, so a caller can tell a remote that
/// did not answer from one that answered no.
const STOPPED: &str = "gave no answer within";

/// How long a git command may take, when it talks to a remote.
///
/// A fetch, push or ls-remote that has not finished in two minutes is not
/// going to: a slow first fetch of a big repo is a clone, which gets longer.
pub(super) fn limit(args: &[&str]) -> Option<Duration> {
    match args.first().copied()? {
        "fetch" | "push" | "ls-remote" | "pull" => Some(Duration::from_secs(120)),
        "clone" => Some(Duration::from_secs(20 * 60)),
        _ => None,
    }
}

/// Whether `e` is a command stopped by its time limit.
pub fn stopped(e: &Error) -> bool {
    matches!(e, Error::Git(msg) if msg.contains(STOPPED))
}

/// What to say when `args` was stopped after `limit`.
pub(super) fn message(args: &[&str], limit: Duration) -> String {
    let what = args.first().copied().unwrap_or("git");
    let mins = limit.as_secs().div_ceil(60);
    format!(
        "git {what} {STOPPED} {mins} minute{} and was stopped. If `ssh-add -l` in a terminal hangs too, \
         the SSH key agent is stuck: quit it and open it again.",
        if mins == 1 { "" } else { "s" }
    )
}

/// `cmd.output()`, or `None` when it ran past `limit` and was killed.
///
/// In its own process group, so the kill takes ssh with git: ssh is what
/// waits, and killing git alone would leave it running.
pub(super) fn output_within(mut cmd: Command, limit: Duration) -> std::io::Result<Option<Output>> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0).spawn()?;
    let out = child.stdout.take().map(drain);
    let err = child.stderr.take().map(drain);
    let deadline = Instant::now() + limit;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            // SAFETY: a negative pid is the process group, which is git's
            // own (process_group(0) above).
            unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
            let _ = child.wait();
            // The readers are left to end with the pipes: something outside
            // the group (an ssh ControlMaster) may still hold them open.
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let join = |h: Option<JoinHandle<Vec<u8>>>| h.and_then(|h| h.join().ok()).unwrap_or_default();
    Ok(Some(Output { status, stdout: join(out), stderr: join(err) }))
}

fn drain(mut from: impl Read + Send + 'static) -> JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut all = Vec::new();
        let _ = from.read_to_end(&mut all);
        all
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fetch_whose_ssh_never_answers_is_stopped_at_its_limit() {
        let root = std::env::temp_dir().join(format!("vl-test-{}", uuid::Uuid::new_v4()));
        let repo = root.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        super::super::run_for_tests(&repo, &["init", "-q", "-b", "main"]).unwrap();
        super::super::run_for_tests(&repo, &["remote", "add", "origin", "ssh://git@example.invalid/x.git"]).unwrap();
        // Stands in for ssh waiting on a key agent that never answers.
        let hang = root.join("hang.sh");
        std::fs::write(&hang, "#!/bin/sh\nexec sleep 60\n").unwrap();
        std::process::Command::new("chmod").arg("+x").arg(&hang).status().unwrap();

        let mut cmd = super::super::command(&repo, &["fetch", "--quiet", "origin"]);
        cmd.env("GIT_SSH", &hang).env_remove("GIT_SSH_COMMAND");
        let began = Instant::now();
        let out = output_within(cmd, Duration::from_secs(1)).unwrap();
        assert!(out.is_none(), "the fetch was not stopped: {out:?}");
        assert!(began.elapsed() < Duration::from_secs(10), "stopped only after {:?}", began.elapsed());

        let args = ["fetch", "--quiet", "origin"];
        assert!(stopped(&Error::Git(message(&args, limit(&args).unwrap()))));
        assert!(!stopped(&Error::Git("fatal: repository not found".into())));
        assert_eq!(limit(&["status"]), None, "only commands that talk to a remote have a limit");
        std::fs::remove_dir_all(&root).ok();
    }
}
