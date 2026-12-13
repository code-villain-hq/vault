//! Claude Code's structured `/usage` output (SDKUsageReport). A throwaway
//! SDK-mode process uses the user's normal sign-in without giving it to Layer.

use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::Command;

use serde_json::Value;

use super::{epoch_ms, now_ms, PlanLimits, UsageCredits, Window};
use crate::error::{Error, Result};

pub(super) async fn ask() -> Result<PlanLimits> {
    let exe = crate::commands::off_runtime(|| crate::shellenv::which("claude")).await?.ok_or_else(|| {
        Error::Other("Claude Code wasn't found. Install Claude Code and sign in to check usage.".into())
    })?;
    let mut child = Command::new(exe)
        .env_clear()
        .envs(crate::shellenv::user_env())
        .current_dir(std::env::temp_dir())
        .args([
            "--print",
            "--verbose",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--no-session-persistence",
            "--setting-sources",
            "",
            "--settings",
            r#"{"disableAllHooks":true}"#,
            "--tools",
            "",
            "--strict-mcp-config",
            "--mcp-config",
            r#"{"mcpServers":{}}"#,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| {
            Error::Other("Couldn't start Claude Code. Check that Claude Code runs in your terminal.".into())
        })?;
    let stdin = child.stdin.take().ok_or_else(unavailable)?;
    let stdout = child.stdout.take().ok_or_else(unavailable)?;
    let report = tokio::time::timeout(Duration::from_secs(15), read_report(stdin, stdout)).await;
    if let Some(group) = child.id() {
        // SAFETY: this is the group we just started with process_group(0).
        // Stop any helper the CLI started as well as the CLI itself.
        unsafe { libc::kill(-(group as i32), libc::SIGKILL) };
    }
    report.map_err(|_| Error::Other("Claude Code took too long to report usage. Try again shortly.".into()))?
}

fn unavailable() -> Error {
    Error::Other("Claude Code didn't return plan usage. Check /usage in Claude Code.".into())
}

async fn read_report(mut stdin: impl AsyncWrite + Unpin, stdout: impl AsyncRead + Unpin) -> Result<PlanLimits> {
    stdin
        .write_all(
            b"{\"type\":\"control_request\",\"request_id\":\"usage\",\"request\":{\"subtype\":\"initialize\"}}\n",
        )
        .await
        .map_err(|_| unavailable())?;
    let mut lines = BufReader::new(stdout).lines();
    let mut asked = false;
    while let Some(line) = lines.next_line().await.map_err(|_| unavailable())? {
        let Ok(event) = serde_json::from_str::<Value>(&line) else { continue };
        match event.get("type").and_then(Value::as_str) {
            Some("control_response")
                if !asked && event.pointer("/response/request_id").and_then(Value::as_str) == Some("usage") =>
            {
                let supported =
                    event.pointer("/response/response/commands").and_then(Value::as_array).is_some_and(|commands| {
                        let mut usage = commands.iter().filter(|command| {
                            command.get("name").and_then(Value::as_str) == Some("usage")
                                || command
                                    .get("aliases")
                                    .and_then(Value::as_array)
                                    .is_some_and(|aliases| aliases.iter().any(|alias| alias.as_str() == Some("usage")))
                        });
                        usage
                            .next()
                            .is_some_and(|command| command.get("builtin").and_then(Value::as_bool) == Some(true))
                            && usage.next().is_none()
                    });
                if !supported {
                    return Err(Error::Other(
                        "This Claude Code session doesn't offer /usage. Check your sign-in and Claude Code version."
                            .into(),
                    ));
                }
                // A positional `/usage` under --print, or a custom command
                // shadowing the built-in, can send a model prompt instead.
                stdin
                    .write_all(b"{\"type\":\"user\",\"session_id\":\"\",\"parent_tool_use_id\":null,\"message\":{\"role\":\"user\",\"content\":\"/usage\"}}\n")
                    .await
                    .map_err(|_| unavailable())?;
                asked = true;
            }
            Some("assistant") if asked => {
                return from_usage_report(&event, now_ms()).ok_or_else(unavailable);
            }
            Some("result") => break,
            _ => {}
        }
    }
    Err(unavailable())
}

fn from_usage_report(event: &Value, read_at: i64) -> Option<PlanLimits> {
    let report = event.pointer("/usage_report/rate_limits")?;
    let rows = report.get("limits").and_then(Value::as_array);
    let find_window = |kind| {
        rows?.iter().find_map(|row| {
            if row.get("kind").and_then(Value::as_str) != Some(kind) {
                return None;
            }
            let percent = row.get("percent").and_then(Value::as_f64)?;
            Some(Window { used_percent: percent.clamp(0.0, 100.0), resets_at: epoch_ms(row.get("resets_at")) })
        })
    };
    let session = find_window("session");
    let weekly = find_window("weekly_all");
    let credits = report.get("extra_usage").and_then(|row| {
        let amount = |key| row.get(key).and_then(Value::as_f64).filter(|n| *n >= 0.0);
        let spent = amount("used_credits");
        let utilization = row.get("utilization").and_then(Value::as_f64);
        (spent.is_some() || utilization.is_some()).then(|| UsageCredits {
            spent,
            cap: amount("monthly_limit"),
            utilization,
            currency: row.get("currency").and_then(Value::as_str).map(str::to_owned),
        })
    });
    (session.is_some() || weekly.is_some() || credits.is_some()).then(|| PlanLimits {
        provider: "claude".into(),
        session,
        weekly,
        credits,
        read_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_all_models_week_and_credit_spend_separately() {
        let event = json!({
            "type": "assistant",
            "usage_report": { "rate_limits": {
                "limits": [
                    {"kind": "weekly_scoped", "group": "weekly", "percent": 65, "is_active": true},
                    {"kind": "weekly_all", "group": "weekly", "percent": 100, "resets_at": "2026-12-12T11:00:00Z"},
                    {"kind": "session", "group": "session", "percent": 0, "resets_at": null}
                ],
                "extra_usage": {"is_enabled": true, "used_credits": 2375, "monthly_limit": 2000, "utilization": 100, "currency": "EUR"}
            }}
        });
        let read = from_usage_report(&event, 42).unwrap();
        let read = serde_json::to_value(read).unwrap();
        assert_eq!(read["read_at"], 42);
        assert_eq!(read["session"], json!({"used_percent": 0.0, "resets_at": null}));
        assert_eq!(read["weekly"], json!({"used_percent": 100.0, "resets_at": 1_797_073_200_000_i64}));
        assert_eq!(read["credits"], json!({"spent": 2375.0, "cap": 2000.0, "utilization": 100.0, "currency": "EUR"}));
    }

    #[test]
    fn missing_account_data_does_not_replace_a_reading() {
        for event in [
            json!({"type": "assistant"}),
            json!({"type": "assistant", "usage_report": {"rate_limits": null}}),
            json!({"type": "assistant", "usage_report": {"rate_limits": {"limits": [
                {"kind": "weekly_scoped", "group": "weekly", "percent": 100}
            ]}}}),
        ] {
            assert!(from_usage_report(&event, 42).is_none());
        }
    }

    #[test]
    fn keeps_credits_when_an_account_has_no_personal_cap() {
        let event = json!({"usage_report": {"rate_limits": {
            "limits": null,
            "extra_usage": {"used_credits": 840.5, "monthly_limit": null, "currency": "USD"}
        }}});
        let read = from_usage_report(&event, 42).unwrap();
        assert_eq!(read.weekly, None);
        assert_eq!(
            serde_json::to_value(read.credits).unwrap(),
            json!({"spent": 840.5, "cap": null, "utilization": null, "currency": "USD"})
        );
    }

    #[tokio::test]
    async fn a_custom_usage_command_is_never_sent_as_a_prompt() {
        let (reader, mut writer) = tokio::io::duplex(1024);
        let (mut requests, stdin) = tokio::io::duplex(1024);
        writer
            .write_all(br#"{"type":"control_response","response":{"request_id":"usage","response":{"commands":[{"name":"usage","builtin":false}]}}}"#)
            .await
            .unwrap();
        writer.write_all(b"\n").await.unwrap();
        drop(writer);
        let error = read_report(stdin, reader).await.unwrap_err();
        assert!(error.to_string().contains("doesn't offer /usage"));
        let mut sent = String::new();
        tokio::io::AsyncReadExt::read_to_string(&mut requests, &mut sent).await.unwrap();
        let messages: Vec<Value> = sent.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0]["request"]["subtype"], "initialize");
    }
}
