//! A Model Context Protocol server, hosted by the app itself.
//!
//! Agents launched from Layer are pointed here for the launch, so they
//! reach Jira, GitHub and Slack through the credentials the app already holds —
//! no second login, and no copy of those credentials anywhere the agent can
//! read. What an agent holds is this server's own token for the run: in a 0600
//! file for the CLIs that read one, in the environment for those that expand a
//! variable in their config.
//! Because the server talks to the *running* app, the tools also see live state
//! (tasks, worktrees, panes) and can drive it.
//!
//! Transport is Streamable HTTP with JSON responses, bound to loopback and
//! gated on a bearer token minted fresh each run.

use std::net::SocketAddr;
use std::sync::OnceLock;

use axum::extract::{ConnectInfo, Path, State as AxumState};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::commands::{self, AppState};
use crate::error::Result;

mod details;

const PROTOCOL_VERSION: &str = "2025-06-18";

/// Where the server ended up listening, and the tokens that admit callers.
#[derive(Clone, Debug)]
pub struct Endpoint {
    pub url: String,
    pub token: String,
    /// Admits hook posts and nothing else. A hook is a shell command, and the
    /// shell puts the header on curl's command line, where any process on the
    /// machine can read it: with the tools' token there, reading `ps` was
    /// enough to open PRs and post to Slack. This one can only set a dot.
    pub hook_token: String,
}

static ENDPOINT: OnceLock<Endpoint> = OnceLock::new();

pub fn endpoint() -> Option<&'static Endpoint> {
    ENDPOINT.get()
}

/// What the server is called in every config that names it. Claude Code's
/// approval of it is recorded under this name, so it must not change.
pub const SERVER_NAME: &str = "villain-layer";

/// Where an agent's hooks report what it is doing: `<this>/<pane id>`.
pub fn hook_url() -> Option<String> {
    endpoint().map(|e| format!("{}/hook", e.url.trim_end_matches("/mcp")))
}

/// The `.mcp.json` an agent reads from its working directory.
pub fn mcp_json() -> Option<Value> {
    let e = endpoint()?;
    Some(json!({
        "mcpServers": {
            SERVER_NAME: {
                "type": "http",
                "url": e.url,
                // Claude Code and Copilot both expand this. `:-` makes it
                // empty, not the variable's own text, for a CLI run by hand.
                "headers": {
                    "Authorization": format!("Bearer {}", e.token),
                    "X-Villain-Pane": "${VILLAIN_PANE:-}"
                }
            }
        }
    }))
}

#[derive(Clone)]
struct Ctx {
    app: AppHandle,
    /// The port the server listens on, which the callers' sockets name as
    /// their foreign end.
    port: u16,
    token: String,
    hook_token: String,
}

/// Bind to an ephemeral loopback port and serve until the app exits.
pub async fn serve(app: AppHandle) -> Result<Endpoint> {
    let mint = || format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
    let (token, hook_token) = (mint(), mint());

    let listener = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .map_err(|e| crate::error::Error::Other(format!("mcp bind: {e}")))?;
    let addr = listener.local_addr().map_err(|e| crate::error::Error::Other(format!("mcp addr: {e}")))?;

    let endpoint = Endpoint {
        url: format!("http://127.0.0.1:{}/mcp", addr.port()),
        token: token.clone(),
        hook_token: hook_token.clone(),
    };
    let _ = ENDPOINT.set(endpoint.clone());

    let ctx = Ctx { app, port: addr.port(), token, hook_token };
    let router = Router::new()
        .route("/mcp", post(handle))
        .route("/hook/{pane}", post(hook))
        .route("/limits/claude", post(claude_limits))
        .with_state(ctx);

    tauri::async_runtime::spawn(async move {
        let service = router.into_make_service_with_connect_info::<SocketAddr>();
        if let Err(e) = axum::serve(listener, service).await {
            eprintln!("villain-layer mcp server stopped: {e}");
        }
    });

    Ok(endpoint)
}

async fn handle(
    AxumState(ctx): AxumState<Ctx>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Json<Value>,
) -> impl IntoResponse {
    // Loopback is not authorisation on a shared machine; the token is.
    if !bearer_ok(&headers, &ctx.token) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "bad token" }))).into_response();
    }

    let req = body.0;
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(|m| m.as_str()).unwrap_or_default();
    let params = req.get("params").cloned().unwrap_or(Value::Null);

    // A notification carries no id and expects no body.
    if id.is_none() {
        return StatusCode::ACCEPTED.into_response();
    }

    let hint = headers.get(PANE_HEADER).and_then(|v| v.to_str().ok()).filter(|v| !v.is_empty()).map(str::to_string);
    let caller = calling_pane(&ctx, peer, hint).await;
    let result = dispatch(&ctx.app, method, params, caller.as_deref()).await;
    let response = match result {
        Ok(value) => json!({ "jsonrpc": "2.0", "id": id, "result": value }),
        Err(e) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32000, "message": e.to_string() }
        }),
    };
    (StatusCode::OK, Json(response)).into_response()
}

/// One of an agent's hooks, saying what it is doing.
///
/// Answers 204 whatever it made of the event: the hook has nothing to do with
/// the answer, and anything else is printed into the agent's own transcript.
async fn hook(
    AxumState(ctx): AxumState<Ctx>,
    Path(pane): Path<String>,
    headers: HeaderMap,
    body: Json<Value>,
) -> axum::response::Response {
    if !bearer_ok(&headers, &ctx.hook_token) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if take_hook(&ctx.app.state::<AppState>().ptys, &pane, &body.0) {
        use tauri::Emitter;
        let _ = ctx.app.emit("pty:activity", &pane);
    }
    // The loop guard reads the agent's log, and may answer with a redirect.
    let event = body.0.get("hook_event_name").and_then(Value::as_str).unwrap_or("").to_string();
    let app = ctx.app.clone();
    let said = commands::off_runtime(move || crate::economy::guard::hook(&app, &pane, &event)).await;
    match said.ok().flatten() {
        Some(answer) => Json(answer).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    }
}

/// Claude Code's status line, saying how much of its plan is used
/// (LIMIT-2). The hook token admits it: it is a hook in all but name.
async fn claude_limits(AxumState(ctx): AxumState<Ctx>, headers: HeaderMap, body: Json<Value>) -> StatusCode {
    if !bearer_ok(&headers, &ctx.hook_token) {
        return StatusCode::UNAUTHORIZED;
    }
    crate::limits::take_status_line(&ctx.app, &body.0);
    StatusCode::NO_CONTENT
}

/// Read one hook post into its pane. True when the pane now reads
/// differently.
///
/// Each CLI posts in its own shape; which one this is follows from what the
/// pane is running, not from anything in the post.
pub(crate) fn take_hook(ptys: &crate::pty::PtyManager, pane: &str, payload: &Value) -> bool {
    let Some(def) = ptys.info(pane).ok().and_then(|p| p.agent_id).and_then(|id| crate::agents::find(&id)) else {
        return false;
    };
    if let Some(session) = crate::agents::hook_session(payload) {
        let _ = ptys.note_session(pane, session);
    }
    ptys.report_with(pane, crate::agents::hook_tool(payload), |now| {
        crate::agents::hook_activity(def.integration, payload, now)
    })
    .unwrap_or(false)
}

/// Which pane says it is calling. Each CLI fills it in from `VILLAIN_PANE`,
/// set for every pane the app starts. It is only a hint, which saves looking
/// through the other panes: an agent could name any pane, so the caller is
/// the pane whose processes own the connection (`peer.rs`, MCP-9), and a
/// request that no pane owns has no caller.
const PANE_HEADER: &str = "x-villain-pane";

/// The pane that owns the connection `peer`, or None for a client that is no
/// pane's (a CLI run by hand). Off the async runtime: it reads the kernel's
/// process and socket tables.
async fn calling_pane(ctx: &Ctx, peer: SocketAddr, hint: Option<String>) -> Option<String> {
    let panes: Vec<(String, u32)> =
        ctx.app.state::<AppState>().ptys.running_pids().into_iter().map(|(p, pid)| (p.id, pid)).collect();
    let port = ctx.port;
    commands::off_runtime(move || crate::peer::pane_of(&panes, hint.as_deref(), peer.port(), port)).await.ok().flatten()
}

/// The room folder of the chat whose agent is calling, if it is a chat's
/// (CHAT-3). The folder rather than the pane, which gets a new id at every
/// launch while the room stays.
pub(crate) fn caller_chat(ptys: &crate::pty::PtyManager, pane: Option<&str>) -> Option<String> {
    let info = ptys.info(pane?).ok()?;
    (info.task_id == commands::CHAT_TASK_ID).then_some(info.cwd)
}

fn bearer_ok(headers: &HeaderMap, token: &str) -> bool {
    headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|t| same_secret(t, token))
}

/// Equal, in time that does not depend on where they first differ.
fn same_secret(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut diff = a.len() ^ b.len();
    for (i, x) in a.iter().enumerate() {
        diff |= usize::from(x ^ b.get(i).copied().unwrap_or(0));
    }
    diff == 0
}

async fn dispatch(app: &AppHandle, method: &str, params: Value, caller: Option<&str>) -> Result<Value> {
    match method {
        "initialize" => Ok(json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": { "name": "villain-layer", "version": env!("CARGO_PKG_VERSION") }
        })),
        "ping" => Ok(json!({})),
        "tools/list" => {
            let uses = app.state::<AppState>().config.read().tracker_in_use();
            let mut all = tools();
            all.extend(spec_tools());
            all.extend(
                crate::browser::tools::list()
                    .into_iter()
                    .chain(commands::grafana_tools())
                    .chain(commands::slack_read_tools())
                    .chain(commands::posthog_tools())
                    .chain(commands::locize_tools())
                    .chain(commands::signals_tools())
                    .chain(commands::s3_logs_tools())
                    .chain(commands::spec_tools())
                    .chain(commands::pr_images_tools())
                    .chain(commands::finish_tools())
                    .chain(commands::base_tools())
                    .chain(commands::task_tools())
                    .chain(commands::review_tools())
                    .chain(commands::lesson_tools())
                    .chain(commands::flow_tools())
                    .chain(details::tools())
                    .chain(commands::epic_tools())
                    .chain(commands::henchman_tools(app, caller))
                    .chain(commands::routine_tools(app, caller))
                    .chain(commands::chat_tell_tools(app, caller))
                    .chain(commands::hand_back_tools(app, caller))
                    .chain(commands::tracker_tools(uses)),
            );
            Ok(json!({ "tools": all }))
        }
        "tools/call" => {
            let name = params.get("name").and_then(|n| n.as_str()).unwrap_or_default().to_string();
            let args = params.get("arguments").cloned().unwrap_or(json!({}));

            // A tool failure is reported to the model, not as a protocol error,
            // so it can read the message and try something else.
            // The browser's tools answer in content blocks of their own: a
            // screenshot is an image, not text.
            let answer = if crate::browser::tools::owns(&name) {
                crate::browser::tools::call(app, &name, args, caller).await
            } else {
                // What the Henchman does is listed for the user (HEN-14).
                let logged = commands::henchman_logs(&name, &args).then(|| args.clone());
                let answer = call(app, &name, args, caller).await;
                if let (Ok(value), Some(args)) = (&answer, logged) {
                    commands::henchman_did(app, caller, &name, &args, value);
                }
                answer.map(|value| vec![json!({ "type": "text", "text": to_text(&value) })])
            };
            match answer {
                Ok(content) => Ok(json!({ "content": content, "isError": false })),
                Err(e) => Ok(json!({
                    "content": [{ "type": "text", "text": e.to_string() }],
                    "isError": true
                })),
            }
        }
        other => Err(crate::error::Error::Other(format!("unknown method {other}"))),
    }
}

fn to_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => serde_json::to_string_pretty(other).unwrap_or_else(|_| other.to_string()),
    }
}

fn listed_panes(state: &AppState, args: &Value) -> Result<Value> {
    // Desktop projections include local details; the existing agent payload must not.
    Ok(serde_json::to_value(state.ptys.list(arg(args, "task_id")))?)
}

pub(crate) fn arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(|v| v.as_str()).filter(|s| !s.is_empty())
}

pub(crate) fn required<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    arg(args, key).ok_or_else(|| crate::error::Error::Other(format!("{key} is required")))
}

pub(crate) fn tool(name: &str, description: &str, properties: Value, required: Vec<&str>) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": properties,
            "required": required
        }
    })
}

pub(crate) fn str_prop(desc: &str) -> Value {
    json!({ "type": "string", "description": desc })
}

pub(crate) fn bool_prop(desc: &str) -> Value {
    json!({ "type": "boolean", "description": desc })
}

/// Writes that change what Layer remembers, or what this Mac keeps. They
/// need an explicit second call with `confirm: true` after the user agrees.
/// What changes Jira, GitHub or Slack, or pushes, is the person's to answer
/// for instead, not the agent's word (MCP-10, `commands/approvals.rs`).
const DANGER: &[&str] = &[
    "forget_repo",
    "task_link_ticket",
    "remember",
    "forget_note",
    "add_lesson",
    "spec_commit",
    "delete_routine",
    "locize_update",
    "locize_publish",
];

pub(crate) fn confirm_prop() -> Value {
    bool_prop(
        "Set true only after the user agrees. Calls without it are refused — \
         this tool changes state that is hard to undo.",
    )
}

/// For a tool the person answers for (MCP-10): still accepted, so an agent
/// that passes it is not refused for that, but it no longer stands for
/// anything.
pub(crate) fn asked_prop() -> Value {
    bool_prop(
        "Optional, and not enough on its own: Layer asks the person itself, once per \
         task, before this runs.",
    )
}

fn require_confirm(args: &Value, tool: &str) -> Result<()> {
    if args.get("confirm").and_then(Value::as_bool) == Some(true) {
        return Ok(());
    }
    Err(crate::error::Error::Other(format!("{tool} needs confirm: true after the user agrees; nothing was changed")))
}

fn tool_needs_confirm(name: &str, _args: &Value) -> bool {
    DANGER.contains(&name)
}

fn tools() -> Vec<Value> {
    vec![
        tool(
            "list_tasks",
            "Tasks currently in flight in Layer: branch, Jira key, and the \
             repositories each one has a worktree in, with uncommitted-change counts.",
            json!({}),
            vec![],
        ),
        tool("list_repos", "Repositories registered in Layer, with their group and path.", json!({}), vec![]),
        tool(
            "task_diff",
            "Every file changed against the base branch across all of a task's \
             repositories.",
            json!({ "task_id": str_prop("Task id from list_tasks") }),
            vec!["task_id"],
        ),
        tool(
            "slack_post",
            "Post a message to the Slack channel configured in the app. Layer asks the \
             person the first time in a task.",
            json!({
                "text": str_prop("Message body; Slack mrkdwn is supported"),
                "context": str_prop("Optional smaller context line underneath")
            }),
            vec!["text"],
        ),
        tool(
            "slack_cleanup",
            "Delete messages this app posted to its Slack channel. Only a bot can \
             delete a bot's messages, so this is the only way to clear them. \
             Layer asks the person before deleting; dry_run does not.",
            json!({
                "dry_run": { "type": "boolean", "description": "Count without deleting" },
                "confirm": asked_prop()
            }),
            vec![],
        ),
        tool(
            "slack_delete",
            "Delete specific messages this app posted, by Slack permalink. Works \
             with only chat:write, unlike slack_cleanup which has to search. \
             Layer asks the person first.",
            json!({
                "links": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Slack permalinks (Copy link on the message)"
                },
                "confirm": asked_prop()
            }),
            vec!["links"],
        ),
        tool(
            "slack_diagnose",
            "What the app's Slack token can see and do: bot id, granted scopes, \
             configured channel.",
            json!({}),
            vec![],
        ),
        tool(
            "handoff_prompt",
            "Everything another agent needs to take over a pane's work: the \
             ticket, the diff so far, and the outgoing agent's terminal tail. \
             There is no portable session format between CLIs, so this is what \
             travels.",
            json!({ "pane_id": str_prop("Pane id from list_panes") }),
            vec!["pane_id"],
        ),
        tool(
            "list_panes",
            "Panes running in the app, with which task they belong to and \
             whether the agent has reported hitting a usage limit.",
            json!({ "task_id": str_prop("Only this task's panes; omit for all") }),
            vec![],
        ),
        tool(
            "pane_output",
            "What a terminal in Layer has printed, with the escape codes \
             stripped: a dev server's log, a test run, or another agent's session. \
             Read it rather than starting a second copy of something already \
             running. list_panes gives the ids. Off unless the user has turned it \
             on, since a shell's scrollback is a record of everything typed in it.",
            json!({
                "pane_id": str_prop("Pane id from list_panes"),
                "lines": { "type": "integer", "description": "How many lines from the end (default 200, max 2000)" }
            }),
            vec!["pane_id"],
        ),
        tool(
            "task_prs",
            "Pull request state for every repository in a task: the open PR if \
             there is one, its check runs, and how many files have changed.",
            json!({ "task_id": str_prop("Task id from list_tasks") }),
            vec!["task_id"],
        ),
        tool(
            "add_repo",
            "Add a repository to a task you are already working in, when the work \
             turns out to need code that is not in front of you. A worktree on the \
             task's branch is created beside the ones already there, and the path \
             comes back. Prefer this to reading the original clone: that one is on \
             its own branch and is not yours to change.",
            json!({
                "task_id": str_prop("Task id from list_tasks; match it by the directory you are working in"),
                "repo": str_prop("Repository name from list_repos")
            }),
            vec!["task_id", "repo"],
        ),
        tool(
            "forget_repo",
            "Remove a repository from Layer's list. The clone and any \
             worktrees stay on disk untouched; only the app forgets it. Needs \
             confirm: true after the user agrees.",
            json!({
                "repo": str_prop("Repository name, or its exact path when two share a name"),
                "confirm": confirm_prop()
            }),
            vec!["repo"],
        ),
        tool(
            "open_prs",
            "Push every repository in a task that has changes and open a pull \
             request for each, then post the links back to the Jira ticket. Layer asks \
             the person first (once per task).",
            json!({
                "task_id": str_prop("Task id from list_tasks"),
                "title": str_prop("Pull request title"),
                "body": str_prop("Pull request description"),
                "draft": { "type": "boolean", "description": "Open as draft, default true" },
                "confirm": asked_prop()
            }),
            vec!["task_id", "title"],
        ),
        tool(
            "repo_notes",
            "What earlier agents learned about a repository and the user agreed to \
             keep: how to build and test it, setup traps, where things live. Each note \
             says when it was last checked and, when it names paths, which files under \
             them changed since. A note can be out of date: check it against the code \
             before relying on it, then call check_note, or ask the user to forget it.",
            json!({ "repo": str_prop("Repository name, as list_repos gives it") }),
            vec!["repo"],
        ),
        tool(
            "remember",
            "Keep one lasting fact about a repository for every later task on it: a \
             build or test command, a setup trap, where something lives, a convention \
             its code keeps. Not progress on this task, and not what the repository's \
             own AGENTS.md or CLAUDE.md already says. First ask the user whether it is \
             worth remembering, quoting the note; confirm: true only once they agree. \
             Name the files or folders it is about in paths, so a change to them marks \
             it as possibly out of date.",
            json!({
                "repo": str_prop("Repository name, as list_repos gives it"),
                "note": str_prop("The fact, in at most 500 characters"),
                "paths": { "type": "array", "items": { "type": "string" },
                           "description": "Files or folders it is about, relative to the repository's root" },
                "task_id": str_prop("Your task's id, from list_tasks, to say where it came from"),
                "agent": str_prop("Your name, e.g. Claude Code, to say where it came from"),
                "confirm": confirm_prop()
            }),
            vec!["repo", "note"],
        ),
        tool(
            "check_note",
            "Say a repository note from repo_notes still holds, having checked it \
             against the code. Its age and changed files count from now.",
            json!({ "id": str_prop("Note id from repo_notes") }),
            vec!["id"],
        ),
        tool(
            "forget_note",
            "Remove a repository note that no longer holds, saying why. Ask the user \
             first; confirm: true only once they agree. To correct a note, forget it \
             and remember the corrected one.",
            json!({
                "id": str_prop("Note id from repo_notes"),
                "reason": str_prop("What made it wrong, for the user's message center"),
                "confirm": confirm_prop()
            }),
            vec!["id", "reason"],
        ),
    ]
}

/// The task's spec, as files: the working copy at the task root (§19).
pub(crate) fn spec_tools() -> Vec<Value> {
    let task = || str_prop("The task's id; may be left out when you run in the task's own pane");
    vec![
        tool(
            "spec_read",
            "Read the task's spec. Without `path`, lists its files, each with how many of its \
             steps are ticked; with one, returns that file's text.",
            json!({ "task_id": task(), "path": str_prop("A file from the list, relative to the spec folder") }),
            Vec::new(),
        ),
        tool(
            "spec_write",
            "Write one file of the task's spec: its whole new text, folders made as needed. Only \
             the files the task's toolset keeps in a spec are accepted.",
            json!({
                "task_id": task(),
                "path": str_prop("Relative to the spec folder, e.g. requirements.md"),
                "text": str_prop("The file's whole text")
            }),
            vec!["path", "text"],
        ),
        tool(
            "spec_task",
            "Tick a step of the spec as soon as you have finished it, before starting the next, \
             or untick it. The user follows the work by these ticks. Returns the step.",
            json!({
                "task_id": task(),
                "file": str_prop("The file of steps; may be left out when the spec has one"),
                "step": { "type": "integer", "description": "The step's position in the file: 1 for the first checkbox, counting every one" },
                "done": bool_prop("Default true; false unticks it")
            }),
            vec!["step"],
        ),
        tool(
            "spec_commit",
            "Commit the spec into the task's repositories, as each one's settings say: what the \
             user does with Commit spec. Returns a row per repository.",
            json!({
                "task_id": task(),
                "repos": { "type": "array", "items": { "type": "string" }, "description": "Only these repositories, by folder; default all" },
                "confirm": confirm_prop()
            }),
            Vec::new(),
        ),
    ]
}

/// Agents think in repository names, not ids.
pub(crate) fn resolve_repos(state: &tauri::State<'_, AppState>, args: &Value) -> Result<Vec<String>> {
    let wanted: Vec<String> = args
        .get("repos")
        .and_then(|r| r.as_array())
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    if wanted.is_empty() {
        return Err(crate::error::Error::Other("repos must not be empty".into()));
    }

    let projects = state.config.read().projects;
    wanted
        .iter()
        .map(|name| {
            projects.iter().find(|p| p.name.eq_ignore_ascii_case(name)).map(|p| p.id.clone()).ok_or_else(|| {
                crate::error::Error::NotFound(format!(
                    "no repository named {name}; known: {}",
                    projects.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ")
                ))
            })
        })
        .collect()
}

async fn call(app: &AppHandle, name: &str, args: Value, caller: Option<&str>) -> Result<Value> {
    let (args, standing) = commands::routine_hold(app, name, args, caller)?; // a routine's run, within its limits (ROUT-18)
    let state = app.state::<AppState>();
    // The Henchman carrying out a standing order the user gave (HEN-7).
    let standing = match standing {
        commands::Standing::Person if commands::on_order(&state, caller, &args)? => commands::Standing::Order,
        other => other,
    };

    if tool_needs_confirm(name, &args) {
        require_confirm(&args, name)?;
    }
    // What changes shared state waits for the person, not for a word the
    // agent types itself (MCP-10). Listing transitions and a dry run are reads.
    if let Some(kind) = commands::approvals::kind_of(name, &args) {
        commands::approvals::gate(app, kind, name, &args, caller, &standing).await?;
    }

    match name {
        // The `*_inner` forms, handed to the blocking pool here. This handler
        // is off the main thread already, but it is on the async runtime, and
        // a git status of every worktree there holds up this server and the
        // Jira and GitHub clients that share its workers.
        "list_tasks" => Ok(serde_json::to_value(
            commands::blocking(app.clone(), |s| Ok(commands::list_tasks_inner(s, None))).await?,
        )?),

        "list_repos" => Ok(serde_json::to_value(commands::list_projects(state))?),

        "task_diff" => {
            let id = required(&args, "task_id")?.to_string();
            // An agent asking what a task changed means the branch, not what
            // happens to be uncommitted at this second.
            Ok(serde_json::to_value(
                commands::blocking(app.clone(), move |s| {
                    commands::diff_files_inner(s, id, Some(crate::git::Scope::Branch), None, None)
                })
                .await?,
            )?)
        }

        "slack_post" => {
            let text = required(&args, "text")?.to_string();
            let context = arg(&args, "context").map(str::to_string);
            let sent = commands::slack_notify(state, text, context, Some("agent_tool".to_string())).await?;
            if !sent {
                return Err(crate::error::Error::Other(
                    "Slack posting from agents is switched off in the app's settings; \
                     nothing was sent."
                        .into(),
                ));
            }
            Ok(json!({ "ok": true }))
        }

        "add_repo" => {
            let task_id = required(&args, "task_id")?.to_string();
            let wanted = required(&args, "repo")?;
            let project =
                state.config.read().projects.into_iter().find(|p| p.name.eq_ignore_ascii_case(wanted)).ok_or_else(
                    || crate::error::Error::NotFound(format!("no repository named {wanted}; see list_repos")),
                )?;

            let project_id = project.id.clone();
            let added = commands::blocking(app.clone(), move |s| commands::add_repo(s, &task_id, &project_id)).await?;
            Ok(json!({
                "repo": project.name,
                "path": added.checkout.path,
                "base": added.checkout.base,
            }))
        }

        "pane_output" => {
            let pane_id = required(&args, "pane_id")?.to_string();
            let lines = args.get("lines").and_then(Value::as_u64).unwrap_or(200) as usize;
            Ok(Value::String(commands::pane_output(&state, &pane_id, lines)?))
        }

        "forget_repo" => {
            let wanted = required(&args, "repo")?;
            let projects = state.config.read().projects;
            // Names are not unique across clones, so a path wins when given.
            let found = projects
                .iter()
                .find(|p| p.path == wanted)
                .or_else(|| {
                    let mut byname = projects.iter().filter(|p| p.name.eq_ignore_ascii_case(wanted));
                    let first = byname.next();
                    if byname.next().is_some() {
                        None
                    } else {
                        first
                    }
                })
                .ok_or_else(|| {
                    crate::error::Error::NotFound(format!("no single repository matches {wanted}; give the exact path"))
                })?
                .clone();

            let id = found.id.clone();
            commands::blocking(app.clone(), move |state| commands::remove_project_inner(state, &id)).await?;
            Ok(json!({ "forgot": found.name, "path": found.path }))
        }

        "start_work" => commands::start_work_call(app, args, caller).await,
        "create_task" => commands::task_tool_call(app, args, caller).await,
        "slack_diagnose" => Ok(commands::slack_diagnose(state).await?),
        n if details::owns(n) => details::call(app, n, args, caller).await,
        n if commands::tracker_owns(n) => commands::tracker_call(app, n, args, caller_chat(&state.ptys, caller)).await,
        n if commands::grafana_owns(n) => commands::grafana_call(&state, n, args).await,
        n if commands::slack_read_owns(n) => commands::slack_read_call(&state, n, args).await,
        n if commands::posthog_owns(n) => commands::posthog_call(&state, n, args).await,
        n if commands::locize_owns(n) => commands::locize_call(&state, n, args).await,
        n if commands::signals_owns(n) => commands::signals_call(app, n, args).await,
        n if commands::s3_logs_owns(n) => commands::s3_logs_call(&state, n, args).await,
        n if commands::spec_owns(n) => commands::spec_call(app, args, caller).await,
        n if commands::pr_images_owns(n) => commands::pr_images_call(app, args).await,
        n if commands::finish_owns(n) => commands::finish_call(app, args, caller).await,
        "set_base" => commands::base_call(app, args).await,
        "request_review" => commands::review_call(app, args).await,
        "answer_review" => commands::answer_call(app, args, caller).await,
        n if commands::lesson_owns(n) => commands::lesson_call(app, n, args).await,
        n if commands::flow_owns(n) => commands::flow_call(app, n, args, caller).await,
        n if commands::epic_owns(n) => commands::epic_call(app, n, args, caller).await,
        n if commands::henchman_owns(n) => commands::henchman_call(app, n, args, caller).await,
        n if commands::routine_owns(n) => commands::routine_call(app, n, args, caller).await,
        n if commands::hand_back_owns(n) => commands::hand_back_call(app, args, caller).await,
        n if commands::chat_tell_owns(n) => commands::chat_tell_call(app, args, caller).await,

        "slack_delete" => {
            let links: Vec<String> = args
                .get("links")
                .and_then(|l| l.as_array())
                .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            // An empty list means "everything recorded" to the command, so a
            // missing or malformed `links` — with confirm given for two
            // particular messages — deleted up to a hundred of them.
            if links.is_empty() {
                return Err(crate::error::Error::Other(
                    "slack_delete needs `links`: the permalinks of the messages to delete. \
                     Nothing was deleted."
                        .into(),
                ));
            }
            Ok(serde_json::to_value(commands::slack_delete_posted(state, Some(links)).await?)?)
        }

        "slack_cleanup" => {
            let dry = args.get("dry_run").and_then(|d| d.as_bool()).unwrap_or(false);
            Ok(commands::slack_cleanup(state, dry).await?)
        }

        "list_panes" => listed_panes(&state, &args),

        "handoff_prompt" => {
            let pane_id = required(&args, "pane_id")?.to_string();
            // It carries the pane's last 120 lines, so it answers to the same
            // setting as `pane_output` — without this it was a way round it.
            if !state.config.with(|c| c.ui.agents_read_panes) {
                return Err(crate::error::Error::Other(
                    "a handoff briefing includes terminal output, and reading terminal output \
                     is switched off in the app's settings."
                        .into(),
                ));
            }
            Ok(Value::String(commands::handoff_prompt(app.clone(), state, pane_id).await?))
        }

        "task_prs" => {
            let id = required(&args, "task_id")?.to_string();
            Ok(serde_json::to_value(commands::github_task_prs(state, id).await?)?)
        }

        "open_prs" => {
            let task_id = required(&args, "task_id")?.to_string();
            let title = required(&args, "title")?.to_string();
            let body = arg(&args, "body").unwrap_or_default().to_string();
            let draft = args.get("draft").and_then(|d| d.as_bool()).unwrap_or(true);
            Ok(serde_json::to_value(
                commands::github_open_prs(app.clone(), state, task_id, title, body, draft, Vec::new()).await?,
            )?)
        }

        "repo_notes" => {
            let repo = required(&args, "repo")?.to_string();
            let notes = commands::blocking(app.clone(), move |state| {
                let project = commands::project_named(state, &repo)?;
                Ok(commands::notes_of(state, &project))
            })
            .await?;
            let now = code_villain_time::Timestamp::now().as_millisecond();
            Ok(Value::Array(notes.iter().map(|n| commands::note_for_agent(n, now)).collect()))
        }

        "remember" => {
            let repo = required(&args, "repo")?.to_string();
            let text = required(&args, "note")?.to_string();
            let paths: Vec<String> = args
                .get("paths")
                .and_then(|p| p.as_array())
                .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            let task_id = arg(&args, "task_id").map(str::to_string);
            let agent = arg(&args, "agent").map(str::to_string);
            let note = commands::blocking(app.clone(), move |state| {
                let project = commands::project_named(state, &repo)?;
                let task = task_id.and_then(|id| state.config.task(&id).ok());
                let source = commands::agent_source(agent.as_deref(), task.as_ref());
                commands::remember_inner(state, &project, &text, paths, source)
            })
            .await?;
            crate::notes::changed(app);
            Ok(json!({ "remembered": note.id }))
        }

        "spec_read" | "spec_write" | "spec_task" | "spec_commit" => {
            let (tool, caller) = (name.to_string(), caller.map(str::to_string));
            let answer =
                commands::blocking(app.clone(), move |s| commands::spec_tool(s, &tool, &args, caller.as_deref()))
                    .await?;
            if let Some(task_id) = &answer.changed {
                use tauri::Emitter;
                let _ = app.emit("spec:changed", task_id);
            }
            Ok(answer.value)
        }

        "check_note" => {
            let id = required(&args, "id")?.to_string();
            let note = commands::blocking(app.clone(), move |state| commands::check_note_inner(state, &id)).await?;
            crate::notes::changed(app);
            Ok(commands::note_for_agent(&note, code_villain_time::Timestamp::now().as_millisecond()))
        }

        "forget_note" => {
            let id = required(&args, "id")?.to_string();
            let reason = required(&args, "reason")?.to_string();
            let note = commands::blocking(app.clone(), move |state| commands::forget_note_inner(state, &id)).await?;
            // Out of the conversation it was agreed in, so the user can see
            // later what went and why.
            crate::messages::record_all(
                app,
                vec![crate::messages::New {
                    kind: crate::messages::Kind::Notice,
                    level: crate::messages::Level::Info,
                    title: format!("A note about {} was forgotten", note.repo),
                    body: format!("{}\n\nWhy: {reason}", note.text),
                    target: None,
                }],
            );
            crate::notes::changed(app);
            Ok(json!({ "forgot": note.id }))
        }

        other => Err(crate::error::Error::NotFound(format!("tool {other}"))),
    }
}

/// Drop an `.mcp.json` next to an agent so it picks the server up on start.
///
/// Mode 0600: the file holds the bearer token for this run. Loopback is not
/// authorisation on a shared machine; neither is a world-readable config.
pub fn write_config(dir: &std::path::Path) -> Result<()> {
    let Some(config) = mcp_json() else {
        return Ok(());
    };
    let path = dir.join(".mcp.json");
    // Created 0600 rather than chmodded after: written with the default mode
    // first, the token was readable by anyone on the machine until the chmod.
    crate::agents::replace_file(&path, &serde_json::to_vec_pretty(&config)?, Some(0o600))?;
    // `mode` applies only when the file is created; one left from an older
    // run keeps whatever it had until this.
    lock_config_perms(&path)?;
    Ok(())
}

fn lock_config_perms(path: &std::path::Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(path)?.permissions();
        perms.set_mode(0o600);
        std::fs::set_permissions(path, perms)?;
    }
    let _ = path;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::TrackerKind;
    use axum::http::HeaderValue;

    #[test]
    fn a_missing_or_wrong_bearer_is_refused() {
        let mut headers = HeaderMap::new();
        assert!(!bearer_ok(&headers, "secret"));

        headers.insert("authorization", HeaderValue::from_static("Bearer other"));
        assert!(!bearer_ok(&headers, "secret"));

        headers.insert("authorization", HeaderValue::from_static("Bearer secre"));
        assert!(!bearer_ok(&headers, "secret"));
        headers.insert("authorization", HeaderValue::from_static("Bearer secrets"));
        assert!(!bearer_ok(&headers, "secret"));

        headers.insert("authorization", HeaderValue::from_static("Bearer secret"));
        assert!(bearer_ok(&headers, "secret"));
    }

    /// Every tool `tools/list` answers with, the ones defined beside their
    /// feature included: a danger tool defined there is gated here too.
    pub(super) fn served() -> Vec<Value> {
        let mut all = tools();
        all.extend(spec_tools());
        all.extend(
            commands::grafana_tools()
                .into_iter()
                .chain(commands::slack_read_tools())
                .chain(commands::posthog_tools())
                .chain(commands::locize_tools())
                .chain(commands::signals_tools())
                .chain(commands::s3_logs_tools())
                .chain(commands::spec_tools())
                .chain(commands::pr_images_tools())
                .chain(commands::finish_tools())
                .chain(commands::base_tools())
                .chain(commands::task_tools())
                .chain(commands::review_tools())
                .chain(commands::lesson_tools())
                .chain(commands::flow_tools())
                .chain(details::tools())
                .chain(commands::epic_tools())
                .chain(commands::routine_listed())
                .chain(commands::chat_tell_listed())
                .chain(commands::hand_back_listed())
                .chain(commands::routine_needs::needs_tools()),
        );
        all.extend(
            commands::tracker_tools(Some(TrackerKind::Jira))
                .into_iter()
                .chain(commands::tracker_tools(Some(TrackerKind::Github))),
        );
        all
    }

    #[test]
    fn tools_list_names_the_danger_tier() {
        let listed = served();
        let names: Vec<&str> = listed.iter().filter_map(|t| t.get("name").and_then(Value::as_str)).collect();
        for danger in DANGER {
            assert!(names.contains(danger), "{danger} missing from tools/list");
        }
    }

    #[test]
    fn spec_tools_are_listed_with_their_schemas() {
        let listed = spec_tools();
        let schema = |name: &str| {
            let t = listed.iter().find(|t| t["name"] == name).unwrap_or_else(|| panic!("{name} is not listed"));
            let required: Vec<&str> =
                t["inputSchema"]["required"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
            (t["inputSchema"]["properties"].clone(), required)
        };
        let (props, required) = schema("spec_read");
        assert!(props.get("task_id").is_some() && props.get("path").is_some() && required.is_empty());
        let (props, required) = schema("spec_write");
        assert!(props.get("text").is_some());
        assert_eq!(required, ["path", "text"]);
        let (props, required) = schema("spec_task");
        assert_eq!(props["step"]["type"], "integer");
        assert!(props.get("file").is_some() && props.get("done").is_some());
        assert_eq!(required, ["step"]);
        let (props, required) = schema("spec_commit");
        assert_eq!(props["repos"]["type"], "array");
        assert!(props.get("confirm").is_some() && required.is_empty());
        assert_eq!(listed.len(), 4, "spec_propose is no longer one of them");
        assert!(tool_needs_confirm("spec_commit", &json!({})));
        for read in ["spec_read", "spec_write", "spec_task"] {
            assert!(!tool_needs_confirm(read, &json!({})), "{read} needs no confirm");
        }
    }

    #[test]
    fn danger_tools_advertise_confirm() {
        for tool in served() {
            let name = tool.get("name").and_then(Value::as_str).unwrap_or_default();
            if !DANGER.contains(&name) {
                continue;
            }
            let props = &tool["inputSchema"]["properties"];
            assert!(props.get("confirm").is_some(), "{name} should advertise confirm in its schema");
        }
    }

    #[test]
    fn what_changes_shared_state_is_the_persons_to_answer_for_not_a_confirm_word() {
        use commands::approvals::kind_of;
        for tool in [
            "open_prs",
            "slack_delete",
            "slack_post",
            "github_close_issue",
            "finish_task",
            "subtasks_file",
            "subtask_start",
        ] {
            assert!(!tool_needs_confirm(tool, &json!({})), "{tool} is asked of the person, not of the agent");
            assert!(kind_of(tool, &json!({})).is_some(), "{tool} must be asked");
        }
        assert!(tool_needs_confirm("forget_repo", &json!({})));
        assert!(!tool_needs_confirm("list_tasks", &json!({})));
    }

    #[test]
    fn every_tool_the_person_answers_for_is_listed_and_still_accepts_confirm() {
        let listed = served();
        for name in ["open_prs", "slack_delete", "slack_cleanup"] {
            let tool = listed.iter().find(|t| t["name"] == name).expect("listed");
            assert!(tool["inputSchema"]["properties"].get("confirm").is_some(), "{name} keeps accepting confirm");
            assert!(
                !tool["description"].as_str().unwrap_or_default().contains("confirm: true"),
                "{name} must not tell the agent that confirm is the gate"
            );
        }
    }

    #[test]
    fn linking_a_ticket_is_listed_and_refuses_missing_or_false_confirmation() {
        let name = "task_link_ticket";
        for args in [json!({}), json!({ "confirm": false }), json!({ "confirm": "true" })] {
            assert!(tool_needs_confirm(name, &args), "the dispatch gate must check {name}");
            assert!(require_confirm(&args, name).is_err());
        }
        assert!(require_confirm(&json!({ "confirm": true }), name).is_ok());
        for uses in [TrackerKind::Jira, TrackerKind::Github] {
            let listed = commands::tracker_tools(Some(uses));
            let tool = listed.into_iter().find(|t| t["name"] == name).expect("listed for either tracker");
            assert_eq!(tool["inputSchema"]["required"], json!(["task_id", "key", "confirm"]));
        }
        assert!(commands::tracker_tools(None).is_empty());
    }

    #[test]
    fn confirm_false_or_absent_changes_nothing() {
        assert!(require_confirm(&json!({}), "open_prs").is_err());
        assert!(require_confirm(&json!({ "confirm": false }), "open_prs").is_err());
        assert!(require_confirm(&json!({ "confirm": true }), "open_prs").is_ok());
    }

    #[test]
    #[cfg(unix)]
    fn mcp_json_on_disk_is_owner_readable_only() {
        let path = std::env::temp_dir().join(format!("villain-mcp-perm-test-{}", std::process::id()));
        std::fs::write(&path, b"{}").unwrap();
        lock_config_perms(&path).unwrap();
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        let _ = std::fs::remove_file(&path);
        assert_eq!(mode, 0o600);
    }

    fn agent(ptys: &crate::pty::PtyManager, agent_id: &str, script: &str, title: bool) -> String {
        agent_in(ptys, "t", agent_id, script, title)
    }

    fn agent_in(ptys: &crate::pty::PtyManager, task_id: &str, agent_id: &str, script: &str, title: bool) -> String {
        use crate::pty::{PaneKind, SpawnOptions};
        let app = tauri::test::mock_app();
        ptys.spawn(
            app.handle(),
            SpawnOptions {
                task_id: task_id.into(),
                checkout_id: None,
                cwd: std::env::temp_dir().to_string_lossy().to_string(),
                kind: PaneKind::Agent,
                title: agent_id.into(),
                program: "/bin/sh".into(),
                args: vec!["-c".into(), script.into()],
                agent_id: Some(agent_id.into()),
                rows: None,
                cols: None,
                prompted: true,
                env: Vec::new(),
                title_activity: title.then_some(crate::agents::gemini_title_activity as fn(&str) -> _),
                title_topic: None,
                spared: None,
            },
        )
        .unwrap()
        .id
    }

    #[test]
    fn a_hook_post_moves_its_pane_by_what_that_pane_runs() {
        use crate::pty::Activity;
        let ptys = crate::pty::PtyManager::default();
        let claude = agent(&ptys, "claude", "sleep 5", false);
        let opencode = agent(&ptys, "opencode", "sleep 5", false);
        let gemini = agent(&ptys, "gemini", "sleep 5", false);
        let activity = |id: &str| ptys.info(id).unwrap().activity;

        // Just started, it already reads as working from its own output: said
        // again by a hook, nothing changes and nothing needs redrawing.
        assert!(!take_hook(&ptys, &claude, &json!({"hook_event_name": "UserPromptSubmit"})));
        assert_eq!(activity(&claude), Activity::Working);
        assert!(take_hook(
            &ptys,
            &claude,
            &json!({"hook_event_name": "Notification", "notification_type": "permission_prompt"})
        ));
        assert_eq!(activity(&claude), Activity::Asking);
        assert!(take_hook(&ptys, &claude, &json!({"hook_event_name": "Stop"})));
        assert_eq!(activity(&claude), Activity::Done);

        // Codex posts in Claude Code's shape, and asks with PermissionRequest.
        let codex = agent(&ptys, "codex", "sleep 5", false);
        assert!(take_hook(&ptys, &codex, &json!({"hook_event_name": "PermissionRequest", "tool_name": "Bash"})));
        assert_eq!(activity(&codex), Activity::Asking);
        let _ = ptys.close(&codex);

        // The same post means nothing from a CLI that posts in another shape.
        assert!(!take_hook(&ptys, &opencode, &json!({"hook_event_name": "Stop"})));
        assert!(take_hook(&ptys, &opencode, &json!({"state": "asking"})));
        assert_eq!(activity(&opencode), Activity::Asking);
        // Nor from one that reports through its title, or a pane not there.
        assert!(!take_hook(&ptys, &gemini, &json!({"hook_event_name": "Stop"})));
        assert!(!take_hook(&ptys, "no-such-pane", &json!({"hook_event_name": "Stop"})));

        // Pi and omp post OpenCode's words, and their session's id with them.
        for runs in ["pi", "omp"] {
            let pane = agent(&ptys, runs, "sleep 5", false);
            assert!(!take_hook(&ptys, &pane, &json!({"hook_event_name": "Stop"})), "{runs}");
            assert!(take_hook(&ptys, &pane, &json!({"state": "asking"})), "{runs}");
            assert_eq!(activity(&pane), Activity::Asking, "{runs}");
            assert!(take_hook(&ptys, &pane, &json!({"state": "done"})), "{runs}");
            assert_eq!(activity(&pane), Activity::Done, "{runs}");
            let id = "01a26ed2-ef26-7393-a9e1-a80310a0b718";
            take_hook(&ptys, &pane, &json!({"state": "started", "session_id": id}));
            assert_eq!(ptys.session(&pane).unwrap().as_deref(), Some(id), "{runs}");
            let _ = ptys.close(&pane);
        }
        for id in [claude, opencode, gemini] {
            let _ = ptys.close(&id);
        }
    }

    #[test]
    fn a_pane_keeps_the_conversation_its_hooks_last_named_for_a_restart() {
        let ptys = crate::pty::PtyManager::default();
        let (one, two) = (agent(&ptys, "claude", "sleep 5", false), agent(&ptys, "claude", "sleep 5", false));
        let (first, cleared) = ("024e8fc6-e2f5-44cd-a238-12dc258b29c8", "7d2b6a0e-1c3f-4e5a-9b8c-0d1e2f3a4b5c");
        assert_eq!(ptys.session(&one).unwrap(), None, "not until it says");

        take_hook(&ptys, &one, &json!({"hook_event_name": "SessionStart", "source": "startup", "session_id": first}));
        assert_eq!(ptys.session(&one).unwrap().as_deref(), Some(first));
        assert_eq!(ptys.session(&two).unwrap(), None, "each pane its own");
        // `/clear` starts another conversation, and a restart resumes that one.
        take_hook(&ptys, &one, &json!({"hook_event_name": "SessionStart", "source": "clear", "session_id": cleared}));
        assert_eq!(ptys.session(&one).unwrap().as_deref(), Some(cleared));
        // A post that does not say leaves it.
        take_hook(&ptys, &one, &json!({"hook_event_name": "Stop"}));
        assert_eq!(ptys.session(&one).unwrap().as_deref(), Some(cleared));
        for id in [one, two] {
            let _ = ptys.close(&id);
        }
    }

    #[test]
    fn only_a_chat_s_agent_links_the_task_it_creates_to_its_room() {
        let ptys = crate::pty::PtyManager::default();
        let chat = agent_in(&ptys, commands::CHAT_TASK_ID, "claude", "sleep 5", false);
        let in_task = agent(&ptys, "claude", "sleep 5", false);

        let room = ptys.info(&chat).unwrap().cwd;
        assert_eq!(caller_chat(&ptys, Some(&chat)), Some(room));
        // An agent already in a task is working where the task can see it.
        assert_eq!(caller_chat(&ptys, Some(&in_task)), None);
        // A CLI run by hand sends no pane, or one the app never started.
        assert_eq!(caller_chat(&ptys, None), None);
        assert_eq!(caller_chat(&ptys, Some("no-such-pane")), None);
        // Only a chat passes a message to a task's agents (CHAT-9).
        assert!(commands::chat_tell_offered(&ptys, Some(&chat)));
        assert!(!commands::chat_tell_offered(&ptys, Some(&in_task)));
        assert!(!commands::chat_tell_offered(&ptys, None));
        for id in [chat, in_task] {
            let _ = ptys.close(&id);
        }
    }

    #[test]
    fn a_title_the_agent_sets_is_read_as_it_is_printed() {
        use crate::pty::Activity;
        let ptys = crate::pty::PtyManager::default();
        let id = agent(&ptys, "gemini", r"printf '\033]0;\342\234\213  Action Required (x)\007'; sleep 5", true);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while ptys.info(&id).unwrap().activity != Activity::Asking {
            assert!(std::time::Instant::now() < deadline, "the title was never read");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let _ = ptys.close(&id);
    }
}
