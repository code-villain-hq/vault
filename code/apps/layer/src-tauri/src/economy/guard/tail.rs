//! The tool calls a Claude Code transcript gained since it was last read.
//! The hook's own payload is thrown away in the shell (`agents::post_hook`):
//! a big read's output, on every call, was megabytes.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;

use serde_json::Value;

use super::spiral::{name, Call};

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
    at: u64,
    /// A line not yet written to its end.
    partial: Vec<u8>,
    /// Tool calls seen, by id, until their result comes.
    waiting: HashMap<String, (String, Value)>,
}

fn kept(text: &str) -> String {
    if text.len() <= 2 * OUTPUT_KEPT {
        return text.to_string();
    }
    let head = text.char_indices().nth(OUTPUT_KEPT).map_or(text.len(), |(i, _)| i);
    let tail = text.char_indices().rev().nth(OUTPUT_KEPT).map_or(0, |(i, _)| i);
    format!("{}\n…\n{}", &text[..head], &text[tail.max(head)..])
}

fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => kept(s),
        Value::Array(blocks) => {
            kept(&blocks.iter().filter_map(|b| b.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n"))
        }
        _ => String::new(),
    }
}

fn call(tool: String, input: &Value, output: String, failed: bool) -> Call {
    let str_of = |k: &str| input.get(k).and_then(Value::as_str).map(str::to_string);
    let files = ["file_path", "notebook_path", "path"]
        .iter()
        .find_map(|k| str_of(k))
        .map(|p| vec![name(&p)])
        .filter(|f| !f[0].is_empty())
        .unwrap_or_default();
    Call { command: str_of("command"), pattern: str_of("pattern"), files, output, failed: Some(failed), tool }
}

impl Tail {
    /// From the end of the file as it is now: what came before is an
    /// earlier turn's.
    pub(crate) fn at_end(path: PathBuf) -> Tail {
        let at = std::fs::metadata(&path).map_or(0, |m| m.len());
        Tail { path, at, partial: Vec::new(), waiting: HashMap::new() }
    }

    /// From the start, to replay a whole transcript.
    #[cfg(test)]
    pub(crate) fn at_start(path: PathBuf) -> Tail {
        Tail { path, at: 0, partial: Vec::new(), waiting: HashMap::new() }
    }

    pub(crate) fn path(&self) -> &std::path::Path {
        &self.path
    }

    /// Pass over everything so far.
    pub(crate) fn skip(&mut self) {
        *self = Tail::at_end(std::mem::take(&mut self.path));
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
            let blocks = line.pointer("/message/content").and_then(Value::as_array).cloned().unwrap_or_default();
            for block in blocks {
                match block.get("type").and_then(Value::as_str) {
                    Some("tool_use") => {
                        let (Some(id), Some(tool)) =
                            (block.get("id").and_then(Value::as_str), block.get("name").and_then(Value::as_str))
                        else {
                            continue;
                        };
                        if self.waiting.len() < WAITING {
                            let input = block.get("input").cloned().unwrap_or(Value::Null);
                            self.waiting.insert(id.to_string(), (tool.to_string(), input));
                        }
                    }
                    Some("tool_result") => {
                        let Some((tool, input)) =
                            block.get("tool_use_id").and_then(Value::as_str).and_then(|id| self.waiting.remove(id))
                        else {
                            continue;
                        };
                        let output = block.get("content").map(text_of).unwrap_or_default();
                        let failed = block.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                        calls.push(call(tool, &input, output, failed));
                    }
                    _ => {}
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
        let mut tail = Tail::at_end(path.clone());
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
