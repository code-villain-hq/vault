//! `browser_batch` (BRW-25): several browser steps in one call. An agent
//! trying a page took one tool call per click, and a turn of its model after
//! each: filling a sign-in form was five round trips before the page could
//! be read. The driver was never the slow part.

use std::future::Future;
use std::pin::Pin;

use serde_json::{json, Value};
use tauri::{AppHandle, Runtime};

use crate::error::{Error, Result};
use crate::mcp::{str_prop, tool};

/// The tool, as `tools::list` lists it.
pub fn definition() -> Value {
    tool(
        "browser_batch",
        "Several browser steps in one call, run in order, each with the same checks as \
         when called alone; it stops at the first that fails and says which. Use it when \
         you know the next steps: open a page, click, type, press Enter, then read it. \
         Answers with a line per step, then the page after the last. Up to 20 steps; \
         not browser_request_site, browser_sign_in or browser_copy_session.",
        json!({
            "steps": {
                "type": "array",
                "description": "The steps, in order",
                "items": {
                    "type": "object",
                    "properties": {
                        "name": str_prop("The tool, e.g. browser_click"),
                        "input": { "type": "object", "description": "What you would call that tool with" }
                    },
                    "required": ["name"]
                }
            }
        }),
        vec!["steps"],
    )
}

/// The most steps one batch runs: enough for a form, not a script.
pub const MAX_STEPS: usize = 20;

/// The tools a step may be. Not `browser_request_site`, which waits on the
/// user, nor `browser_sign_in` and `browser_copy_session`, which move a
/// sign-in: each of those stays a call the agent makes on its own.
pub fn may_batch(name: &str) -> bool {
    matches!(
        name,
        "browser_navigate"
            | "browser_back"
            | "browser_snapshot"
            | "browser_click"
            | "browser_hover"
            | "browser_type"
            | "browser_press_key"
            | "browser_select"
            | "browser_scroll"
            | "browser_wait"
            | "browser_screenshot"
            | "browser_console"
            | "browser_evaluate"
            | "browser_dialog"
            | "browser_tabs"
            | "browser_new_tab"
            | "browser_switch_tab"
            | "browser_close_tab"
    )
}

/// One step: a tool's name and what it would be called with alone.
#[derive(Debug, PartialEq)]
pub struct Step {
    pub name: String,
    pub input: Value,
}

/// The steps, checked whole before any runs: a typo in the fifth must not
/// leave the first four done.
pub fn steps(args: &Value) -> Result<Vec<Step>> {
    let list = args
        .get("steps")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .ok_or_else(|| Error::Other("give `steps`: a list of {name, input}".into()))?;
    if list.len() > MAX_STEPS {
        return Err(Error::Other(format!("at most {MAX_STEPS} steps in one batch; this has {}", list.len())));
    }
    list.iter()
        .enumerate()
        .map(|(i, s)| {
            let name = s.get("name").and_then(Value::as_str).unwrap_or_default().trim().to_string();
            if !may_batch(&name) {
                return Err(Error::Other(format!(
                    "step {} is {}: a batch takes only the page's own tools, not \
                     browser_batch, browser_request_site, browser_sign_in or browser_copy_session",
                    i + 1,
                    if name.is_empty() { "unnamed".to_string() } else { name },
                )));
            }
            let input = s.get("input").cloned().unwrap_or_else(|| json!({}));
            if !input.is_object() {
                return Err(Error::Other(format!("step {}'s input must be an object", i + 1)));
            }
            Ok(Step { name, input })
        })
        .collect()
}

/// The first line a step answered with ("Clicked e12."), for the list of
/// what was done: the page it led to is only worth reading after the last.
fn said(content: &[Value]) -> String {
    content
        .iter()
        .find_map(|c| c.get("text").and_then(Value::as_str))
        .and_then(|t| t.lines().map(str::trim).find(|l| !l.is_empty()))
        .unwrap_or("done")
        .to_string()
}

type Call<'a> = dyn Fn(String, Value) -> Pin<Box<dyn Future<Output = Result<Vec<Value>>> + Send + 'a>> + Sync + 'a;

/// Runs `steps` in order through `call`, stopping at the first that fails.
/// Answers with a line per step, then all of the last step's answer, and
/// every image a step made on the way.
pub async fn run_steps(steps: Vec<Step>, call: &Call<'_>) -> Result<Vec<Value>> {
    let total = steps.len();
    let mut done: Vec<String> = Vec::new();
    let mut images: Vec<Value> = Vec::new();
    for (i, step) in steps.into_iter().enumerate() {
        let name = step.name.clone();
        match call(step.name, step.input).await {
            Ok(content) if i + 1 == total => {
                let mut lines = done;
                lines.push(format!("{}. {name}: {}", i + 1, said(&content)));
                let mut out = vec![json!({ "type": "text", "text": lines.join("\n") })];
                out.extend(images);
                out.extend(content);
                return Ok(out);
            }
            Ok(content) => {
                done.push(format!("{}. {name}: {}", i + 1, said(&content)));
                images.extend(content.into_iter().filter(|c| c.get("type").and_then(Value::as_str) == Some("image")));
            }
            Err(e) => {
                let before = if done.is_empty() { "Nothing before it ran.".to_string() } else { done.join("\n") };
                return Err(Error::Other(format!(
                    "Step {} of {total} ({name}) failed: {e}\nThe steps after it did not run.\n\n{before}",
                    i + 1
                )));
            }
        }
    }
    Ok(vec![])
}

/// `browser_batch`: each step goes through `tools::call_one` as if the agent
/// had called it alone, with every check that call makes.
pub async fn batch<R: Runtime>(app: &AppHandle<R>, args: &Value, caller: Option<&str>) -> Result<Vec<Value>> {
    let steps = steps(args)?;
    let call = |name: String, input: Value| -> Pin<Box<dyn Future<Output = Result<Vec<Value>>> + Send + '_>> {
        Box::pin(async move { super::tools::call_one(app, &name, input, caller).await })
    };
    run_steps(steps, &call).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn args(steps: Value) -> Value {
        json!({ "steps": steps })
    }

    #[test]
    fn a_batch_with_a_step_it_may_not_take_runs_nothing() {
        for name in
            ["browser_sign_in", "browser_copy_session", "browser_request_site", "browser_batch", "jira_search", ""]
        {
            let a = args(json!([{ "name": "browser_click", "input": { "ref": "e1" } }, { "name": name }]));
            let e = steps(&a).unwrap_err().to_string();
            assert!(e.starts_with("step 2 is"), "{name}: {e}");
        }
    }

    #[test]
    fn a_batch_has_steps_and_not_too_many() {
        assert!(steps(&json!({})).is_err());
        assert!(steps(&args(json!([]))).is_err());
        let many: Vec<Value> = (0..=MAX_STEPS).map(|_| json!({ "name": "browser_snapshot" })).collect();
        assert!(steps(&args(json!(many))).unwrap_err().to_string().contains("at most 20"));
    }

    #[test]
    fn a_step_with_no_input_is_called_with_none() {
        let s = steps(&args(json!([{ "name": "browser_back" }]))).unwrap();
        assert_eq!(s, vec![Step { name: "browser_back".into(), input: json!({}) }]);
        assert!(steps(&args(json!([{ "name": "browser_back", "input": "e1" }]))).is_err());
    }

    fn page(t: &str) -> Vec<Value> {
        vec![json!({ "type": "text", "text": t })]
    }

    #[tokio::test]
    async fn a_batch_answers_with_each_step_then_the_page_after_the_last() {
        let called = Mutex::new(Vec::new());
        let call = |name: String, input: Value| -> Pin<Box<dyn Future<Output = Result<Vec<Value>>> + Send + '_>> {
            called.lock().unwrap().push((name.clone(), input));
            Box::pin(async move {
                Ok(match name.as_str() {
                    "browser_screenshot" => vec![json!({ "type": "image", "data": "x" })],
                    "browser_click" => page("Clicked e3.\n\nPage: Sign in\n[ref=e4] Password"),
                    _ => page("Typed into e4.\n\nPage: Welcome\nHello, Ada"),
                })
            })
        };
        let s = steps(&args(json!([
            { "name": "browser_click", "input": { "ref": "e3" } },
            { "name": "browser_screenshot" },
            { "name": "browser_type", "input": { "ref": "e4", "text": "x", "submit": true } },
        ])))
        .unwrap();
        let out = run_steps(s, &call).await.unwrap();
        assert_eq!(called.lock().unwrap().len(), 3);
        assert_eq!(
            out[0]["text"],
            "1. browser_click: Clicked e3.\n2. browser_screenshot: done\n3. browser_type: Typed into e4."
        );
        assert_eq!(out[1]["type"], "image");
        assert!(out[2]["text"].as_str().unwrap().contains("Hello, Ada"));
        assert!(!out.iter().any(|c| c["text"].as_str().is_some_and(|t| t.contains("[ref=e4] Password"))));
    }

    #[tokio::test]
    async fn a_batch_stops_at_the_first_step_that_fails_and_says_what_was_done() {
        let called = Mutex::new(0);
        let call = |name: String, _input: Value| -> Pin<Box<dyn Future<Output = Result<Vec<Value>>> + Send + '_>> {
            *called.lock().unwrap() += 1;
            Box::pin(async move {
                if name == "browser_click" {
                    Err(Error::Other("no element e9".into()))
                } else {
                    Ok(page("Opened localhost:3000."))
                }
            })
        };
        let s = steps(&args(json!([
            { "name": "browser_navigate", "input": { "url": "localhost:3000" } },
            { "name": "browser_click", "input": { "ref": "e9" } },
            { "name": "browser_snapshot" },
        ])))
        .unwrap();
        let e = run_steps(s, &call).await.unwrap_err().to_string();
        assert_eq!(*called.lock().unwrap(), 2);
        assert!(e.starts_with("Step 2 of 3 (browser_click) failed: no element e9"), "{e}");
        assert!(e.contains("1. browser_navigate: Opened localhost:3000."), "{e}");
    }
}
