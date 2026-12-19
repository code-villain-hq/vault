//! The tool calls an agent's log gained since it was last read.
//! The hook's own payload is thrown away in the shell (`agents::post_hook`):
//! a big read's output, on every call, was megabytes.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;

use serde_json::Value;

use super::logs::{Log, Seen};
use super::spiral::Call;

/// More new transcript than this at once is skipped, not read: the guard
/// is behind, and a hook has 2 s.
const MOST: u64 = 32 * 1024 * 1024;
/// What is kept of a call's output: its start and its end.
const OUTPUT_KEPT: usize = 4_000;
/// Tool calls waiting for their result, at most.
const WAITING: usize = 256;

#[derive(Debug)]
pub(crate) struct Tail {
    path: PathBuf,
    log: Log,
    at: u64,
    /// A line not yet written to its end.
    partial: Vec<u8>,
    /// Tool calls seen, by id, until their result comes.
    waiting: HashMap<String, Call>,
}

fn kept(text: &str) -> String {
    if text.len() <= 2 * OUTPUT_KEPT {
        return text.to_string();
    }
    let head = text.char_indices().nth(OUTPUT_KEPT).map_or(text.len(), |(i, _)| i);
    let tail = text.char_indices().rev().nth(OUTPUT_KEPT).map_or(0, |(i, _)| i);
    format!("{}\n…\n{}", &text[..head], &text[tail.max(head)..])
}

impl Tail {
    /// From the end of the file as it is now: what came before is an
    /// earlier turn's.
    pub(crate) fn at_end(path: PathBuf, log: Log) -> Tail {
        let at = std::fs::metadata(&path).map_or(0, |m| m.len());
        Tail { path, log, at, partial: Vec::new(), waiting: HashMap::new() }
    }

    /// From the start, to replay a whole transcript.
    #[cfg(test)]
    pub(crate) fn at_start(path: PathBuf, log: Log) -> Tail {
        Tail { path, log, at: 0, partial: Vec::new(), waiting: HashMap::new() }
    }

    pub(crate) fn path(&self) -> &std::path::Path {
        &self.path
    }

    /// Pass over everything so far.
    pub(crate) fn skip(&mut self) {
        *self = Tail::at_end(std::mem::take(&mut self.path), self.log);
    }

    /// The calls finished since the last read.
    pub(crate) fn read(&mut self) -> Vec<Call> {
        let Ok(mut file) = std::fs::File::open(&self.path) else { return Vec::new() };
        let len = file.metadata().map_or(0, |m| m.len());
        if len < self.at || len - self.at > MOST {
            // Rewritten, or too far behind: start from here.
            self.skip();
            return Vec::new();
        }
        let mut bytes = std::mem::take(&mut self.partial);
        if file.seek(SeekFrom::Start(self.at)).is_err() || file.take(len - self.at).read_to_end(&mut bytes).is_err() {
            return Vec::new();
        }
        self.at = len;
        let end = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        self.partial = bytes.split_off(end);
        let mut calls = Vec::new();
        for line in bytes.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
            let Ok(line) = serde_json::from_slice::<Value>(line) else { continue };
            for seen in self.log.seen(&line) {
                match seen {
                    Seen::Asked { id, call } => {
                        if self.waiting.len() < WAITING {
                            self.waiting.insert(id, call);
                        }
                    }
                    Seen::Answered { id, output, failed } => {
                        if let Some(mut call) = self.waiting.remove(&id) {
                            (call.output, call.failed) = (kept(&output), Some(failed));
                            calls.push(call);
                        }
                    }
                    Seen::Whole(mut call) => {
                        call.output = kept(&call.output);
                        calls.push(call);
                    }
                }
            }
        }
        calls
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn temp_file() -> PathBuf {
        std::env::temp_dir().join(format!("layer-tail-{}.jsonl", uuid::Uuid::new_v4()))
    }

    fn append(path: &PathBuf, text: &str) {
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
        f.write_all(text.as_bytes()).unwrap();
    }

    #[test]
    fn a_call_is_read_once_its_result_is_written_and_never_again() {
        let path = temp_file();
        append(&path, "{\"type\":\"user\",\"message\":{\"content\":\"old prompt\"}}\n");
        let mut tail = Tail::at_end(path.clone(), Log::Claude);
        append(
            &path,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"pytest"}}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"Edit","input":{"file_path":"/r/src/mod.py"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","is_error":true,"content":[{"type":"text","text":"Exit code 1\nFAILED"}]}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t2","con"#,
        );
        let calls = tail.read();
        assert_eq!(calls.len(), 1);
        assert_eq!((calls[0].command.as_deref(), calls[0].failed), (Some("pytest"), Some(true)));
        assert!(calls[0].output.contains("FAILED"));
        append(&path, "tent\":\"ok\"}]}}\n");
        let calls = tail.read();
        assert_eq!((calls.len(), calls[0].files.clone()), (1, vec!["mod.py".to_string()]));
        assert!(tail.read().is_empty());
    }

    #[test]
    fn a_long_output_keeps_its_start_and_its_end() {
        let long = format!("start{}end", "x".repeat(20_000));
        let k = kept(&long);
        assert!(k.starts_with("start") && k.ends_with("end") && k.len() < 9_000);
    }
}
