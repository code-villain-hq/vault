//! What Codex and Copilot CLI used, from the logs they write (RUN-4,
//! ECON-1), as `usage.rs` reads Claude Code's transcripts.
//!
//! Codex writes a `token_usage_record` for each response, with the model
//! it went to, priced from the table; OpenAI counts cached input and cache
//! writes inside input, and reasoning inside output. Copilot CLI writes a
//! `session.usage_record` for each request, with what it cost in AI
//! credits: GitHub bills one at a cent.
//!
//! Only the conversation's own log is read: Codex's automatic reviewer and
//! its subagents write rollouts of their own, and are not counted.

use std::io::{BufRead, BufReader};
use std::path::Path;

use code_villain_time::Timestamp;
use serde_json::Value;

use super::{Billed, Replies, Reply, Used};
use crate::economy::guard::logs::Log;

/// Dollars in one nano-credit (`totalNanoAiu`): a credit is a cent.
const DOLLARS_PER_NANO_CREDIT: f64 = 0.01 / 1e9;

pub(super) fn tokens(log: Log, cwd: &str, conversations: &[String], from: Timestamp, to: Timestamp) -> Option<Used> {
    let mut replies = Replies::default();
    for path in conversations.iter().filter_map(|id| log.path(cwd, id)) {
        read(log, &path, from, to, &mut replies);
    }
    replies.sum()
}

fn read(log: Log, path: &Path, from: Timestamp, to: Timestamp, replies: &mut Replies) {
    let mark = match log {
        Log::Codex => "\"token_usage_record\"",
        Log::Copilot => "\"session.usage_record\"",
        Log::Claude => return,
    };
    let Ok(file) = std::fs::File::open(path) else { return };
    for (i, line) in BufReader::new(file).lines().enumerate() {
        let Ok(line) = line else { break };
        // A long session's log is mostly tool output: parse only these.
        if !line.contains(mark) {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        let at = v.get("timestamp").and_then(Value::as_str).and_then(|t| t.parse::<Timestamp>().ok());
        if !at.is_some_and(|at| from <= at && at <= to) {
            continue;
        }
        let read = if log == Log::Codex { codex(&v["payload"]) } else { copilot(&v["data"]["usage"]) };
        let Some((id, reply)) = read else { continue };
        replies.0.insert(id.unwrap_or_else(|| format!("{}:{i}", path.display())), reply);
    }
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

fn codex(record: &Value) -> Option<(Option<String>, Reply)> {
    let usage = record.get("usage").filter(|u| u.is_object())?;
    let n = |key: &str| usage[key].as_u64().unwrap_or(0);
    let (cached, written) = (n("cached_input_tokens"), n("cache_write_input_tokens"));
    let billed = Billed {
        input: n("input_tokens").saturating_sub(cached).saturating_sub(written),
        output: n("output_tokens"),
        cache_read: cached,
        cache_write: written,
        cache_write_1h: 0,
    };
    let reply = Reply { billed, model: text(&record["model"]), fast: false, dollars: None };
    Some((text(&record["response_id"]), reply))
}

fn copilot(usage: &Value) -> Option<(Option<String>, Reply)> {
    let priced = &usage["copilotUsage"];
    let mut billed = Billed::default();
    for detail in priced["tokenDetails"].as_array()? {
        let count = detail["tokenCount"].as_u64().unwrap_or(0);
        match detail["tokenType"].as_str() {
            Some("input") => billed.input += count,
            Some("output") => billed.output += count,
            Some("cache_read") => billed.cache_read += count,
            Some("cache_write") => billed.cache_write += count,
            _ => {}
        }
    }
    let dollars = priced["totalNanoAiu"].as_f64().map(|nano| nano * DOLLARS_PER_NANO_CREDIT);
    let reply = Reply { billed, model: text(&usage["model"]), fast: false, dollars };
    Some((text(&usage["serviceRequestId"]), reply))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn at(minute: i64) -> Timestamp {
        Timestamp::from_second(1_797_000_000 + minute * 60).unwrap()
    }

    fn file(lines: &[Value]) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("vl-cli-usage-{}.jsonl", uuid::Uuid::new_v4()));
        let body: Vec<String> = lines.iter().map(Value::to_string).collect();
        std::fs::write(&path, body.join("\n")).unwrap();
        path
    }

    fn sum(log: Log, lines: &[Value]) -> Option<Used> {
        let path = file(lines);
        let mut replies = Replies::default();
        read(log, &path, at(0), at(10), &mut replies);
        let _ = std::fs::remove_file(path);
        replies.sum()
    }

    fn codex_record(minute: i64, id: &str, model: &str, input: u64, cached: u64, output: u64) -> Value {
        json!({ "timestamp": at(minute).to_string(), "type": "token_usage_record", "payload": {
            "response_id": id, "model": model,
            "usage": { "input_tokens": input, "cached_input_tokens": cached, "cache_write_input_tokens": 0,
                       "output_tokens": output, "reasoning_output_tokens": 0 },
        }})
    }

    /// What a real log cost.
    #[test]
    #[ignore = "reads a log: LAYER_TRACE_AGENT=codex|copilot LAYER_TRACE_LOG=<file.jsonl> cargo test --lib what_a_real_log_cost -- --ignored --nocapture"]
    fn what_a_real_log_cost() {
        let (Ok(agent), Ok(path)) = (std::env::var("LAYER_TRACE_AGENT"), std::env::var("LAYER_TRACE_LOG")) else {
            return;
        };
        let mut replies = Replies::default();
        read(
            Log::of(&agent).unwrap(),
            path.as_ref(),
            Timestamp::from_second(0).unwrap(),
            Timestamp::now(),
            &mut replies,
        );
        println!("{} requests: {:?}", replies.0.len(), replies.sum());
    }

    #[test]
    fn a_codex_run_is_priced_by_its_responses_with_cached_input_taken_out_of_input() {
        let used = sum(
            Log::Codex,
            &[
                codex_record(1, "r1", "gpt-6.2-sol", 14_613, 11_264, 48),
                codex_record(1, "r1", "gpt-6.2-sol", 14_613, 11_264, 48),
                codex_record(20, "r2", "gpt-6.2-sol", 1_000_000, 0, 0),
                json!({ "timestamp": at(2).to_string(), "type": "event_msg", "payload": { "type": "token_count" } }),
            ],
        )
        .unwrap();
        assert_eq!((used.tokens.input, used.tokens.cached_read, used.tokens.output), (3_349, 11_264, 48));
        let dollars = (3_349.0 * 2.0 + 11_264.0 * 0.10 + 48.0 * 10.0) / 1e6;
        assert!((used.cost.unwrap() - dollars).abs() < 1e-12);
    }

    #[test]
    fn a_codex_run_with_a_model_the_table_does_not_know_has_no_cost() {
        let used = sum(Log::Codex, &[codex_record(1, "r1", "gpt-9-nova", 10, 0, 1)]).unwrap();
        assert_eq!((used.tokens.input, used.cost), (10, None));
    }

    #[test]
    fn a_copilot_run_costs_what_its_log_says_in_credits() {
        let record = |id: &str, nano: u64| {
            json!({ "timestamp": at(3).to_string(), "type": "session.usage_record", "data": { "usage": {
                "model": "mai-code-2-flash", "serviceRequestId": id,
                "copilotUsage": { "totalNanoAiu": nano, "tokenDetails": [
                    { "tokenType": "input", "tokenCount": 10_580 },
                    { "tokenType": "cache_read", "tokenCount": 6_656 },
                    { "tokenType": "output", "tokenCount": 74 },
                ]},
            }}})
        };
        let used = sum(Log::Copilot, &[record("a", 40_654_600), record("b", 8_181_600)]).unwrap();
        assert_eq!((used.tokens.input, used.tokens.cached_read, used.tokens.output), (21_160, 13_312, 148));
        assert!((used.cost.unwrap() - 0.000_488_362).abs() < 1e-12);
    }
}
