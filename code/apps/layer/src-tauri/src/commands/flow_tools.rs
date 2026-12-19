//! The agents' flow tools (FLOW-2, FLOW-14): `draw_flow`, `draw_map`, `flows`
//! and `flow`.

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::error::{Error, Result};
use crate::flows::{
    Drawing, Service, Step, KINDS, MAP_CALLS, MAP_SERVICES, MAX_DATA, MAX_ROUTES, MAX_SERVICES, MAX_STEPS, VIAS,
};
use crate::git;
use crate::mcp::{arg, required, str_prop, tool};

use super::flows::MeasuredFlow;

pub fn flow_tools() -> Vec<Value> {
    let int = |d: &str| json!({ "type": "integer", "description": d });
    let strs = |d: &str| json!({ "type": "array", "items": { "type": "string" }, "description": d });
    vec![
        tool(
            "draw_flow",
            &format!(
                "Draw how one request moves through the system, step by step, for the user to \
                 step through in Layer's Flows view: when they ask how something works across \
                 services (\"show me the auth flow\", \"how does a booking get paid?\"). Read \
                 the code first, in every repository the request passes through (list_repos); \
                 draw only what the code shows, and name the file and line of each step. Give \
                 1-{MAX_SERVICES} services, in the order the request first meets them, and \
                 1-{MAX_STEPS} steps in order. Where it branches (signed in or not, paid or \
                 declined), name up to {MAX_ROUTES} routes, the main one first, and put each \
                 step on the routes it is on. For which service talks to which, with no one \
                 request to follow, use draw_map instead. Give id to draw an existing flow \
                 again (from flows) in its place. Afterwards, tell the user it is in the Flows view, and \
                 answer their question in a few lines."
            ),
            json!({
                "id": str_prop("To draw an existing flow again, its id from flows. Leave out for a new flow."),
                "title": str_prop("Short name, e.g. Sign-in with the company account"),
                "question": str_prop("The user's question this answers"),
                "services": {
                    "type": "array",
                    "description": "Each place the request passes: the browser, an app, a service, a database, an outside provider",
                    "items": {
                        "type": "object",
                        "properties": {
                            "name": str_prop("Short name, e.g. Web app, Auth service, Postgres"),
                            "kind": str_prop(&format!("One of {}", KINDS.join(", "))),
                            "repo": str_prop("The registered repository its code is in, as list_repos names it; leave out for one that is not yours")
                        },
                        "required": ["name"]
                    }
                },
                "routes": strs("Names of the routes, when the flow branches, the main one first, e.g. [\"signed in\", \"token expired\"]"),
                "steps": {
                    "type": "array",
                    "description": "In the order they happen",
                    "items": {
                        "type": "object",
                        "properties": {
                            "service": json!({ "description": "The service it happens in: its index in services, from 0, or its name" }),
                            "title": str_prop("What happens, in a few words, e.g. Check the session cookie"),
                            "what": str_prop("What happens there and why, for someone new to the code, in at most 600 characters"),
                            "data": strs(&format!("The data it carries on to the next step, by name (at most {MAX_DATA}), e.g. [\"email\", \"session_id\"]")),
                            "file": str_prop("Where it happens, relative to the service's repository"),
                            "line": int("The line in file"),
                            "routes": json!({ "type": "array", "items": {}, "description": "The routes it is on, by index or name; leave out for every route" }),
                            "ms": int("About how long it takes, in milliseconds, if the code makes that plain (a timeout, a network call)"),
                            "branch": str_prop("What decides where the request goes from here"),
                            "end": str_prop("good or bad, when the request ends here")
                        },
                        "required": ["service", "title", "what"]
                    }
                },
                "task_id": str_prop("Your task's id, from list_tasks, to say where it came from"),
                "agent": str_prop("Your name, e.g. Claude Code, to say where it came from")
            }),
            vec!["title", "services", "steps"],
        ),
        tool(
            "draw_map",
            &format!(
                "Draw which service calls which, and how, for the user to look at in Layer's \
                 Flows view: when they ask about the system as a whole rather than one request \
                 (\"which backend talks to which?\", \"what depends on the billing service?\", \
                 \"draw our architecture\"). Read the code of every repository first \
                 (list_repos): HTTP clients and their base URLs in settings, queue producers and \
                 consumers, database connections. Draw only what the code shows. Give \
                 2-{MAP_SERVICES} services (services, databases, queues, outside APIs) and \
                 1-{MAP_CALLS} calls, each one way from the caller to what it reaches, with how \
                 (via) and the file and line where it is set up. One call per pair and way: \
                 several endpoints between the same two go in one call's what. Give id to draw \
                 an existing map again (from flows) in its place. Afterwards, tell the user it \
                 is in the Flows view, and answer their question in a few lines."
            ),
            json!({
                "id": str_prop("To draw an existing map again, its id from flows. Leave out for a new map."),
                "title": str_prop("Short name, e.g. Backend services"),
                "question": str_prop("The user's question this answers"),
                "services": {
                    "type": "array",
                    "description": "Each service, database, queue or outside API",
                    "items": {
                        "type": "object",
                        "properties": {
                            "name": str_prop("Short name, e.g. Core service, Postgres, Kafka"),
                            "kind": str_prop(&format!("One of {}", KINDS.join(", "))),
                            "repo": str_prop("The registered repository its code is in, as list_repos names it; leave out for one that is not yours")
                        },
                        "required": ["name"]
                    }
                },
                "calls": {
                    "type": "array",
                    "description": "Who calls whom, one way, in any order",
                    "items": {
                        "type": "object",
                        "properties": {
                            "from": json!({ "description": "The caller: its index in services, from 0, or its name" }),
                            "to": json!({ "description": "What it reaches: its index in services, or its name" }),
                            "via": str_prop(&format!("How: one of {}. A message the caller puts on a queue is from the caller to the queue; the consumer's is from the queue to the consumer", VIAS.join(", "))),
                            "what": str_prop("What it calls it for, and the endpoints or topics, in at most 600 characters"),
                            "data": strs(&format!("The settings, endpoints or topics that wire it up, by name (at most {MAX_DATA}), e.g. [\"hos.api.url\", \"POST /offers\"]")),
                            "file": str_prop("Where the caller sets it up, relative to the caller's repository"),
                            "line": int("The line in file"),
                            "title": str_prop("Leave out: the two services' names are used")
                        },
                        "required": ["from", "to", "what"]
                    }
                },
                "task_id": str_prop("Your task's id, from list_tasks, to say where it came from"),
                "agent": str_prop("Your name, e.g. Claude Code, to say where it came from")
            }),
            vec!["title", "services", "calls"],
        ),
        tool(
            "flows",
            "The flows and maps drawn in Layer, newest first: id, title, whether it is a map, the \
             question each answers, its repositories, and how many of its steps name files that changed since it was drawn. \
             Look here before draw_flow or draw_map: one that exists is drawn again by its id.",
            json!({}),
            vec![],
        ),
        tool(
            "flow",
            "One flow or map whole: its services, its steps (a map's calls) with their files, which \
             may be out of date, and the user's notes on them. To answer from it, or to draw it again.",
            json!({ "id": str_prop("Flow id from flows") }),
            vec!["id"],
        ),
    ]
}

pub fn flow_owns(name: &str) -> bool {
    matches!(name, "draw_flow" | "draw_map" | "flows" | "flow")
}

pub async fn flow_call(app: &AppHandle, name: &str, args: Value, caller: Option<&str>) -> Result<Value> {
    match name {
        "flows" => {
            let all = super::blocking(app.clone(), |state| Ok(super::flows::measured_all(state))).await?;
            let now = code_villain_time::Timestamp::now().as_millisecond();
            Ok(Value::Array(all.iter().map(|f| summary(f, now)).collect()))
        }
        "flow" => {
            let id = required(&args, "id")?.to_string();
            let f = super::blocking(app.clone(), move |state| super::flows::measured_one(state, &id)).await?;
            Ok(whole(&f))
        }
        "draw_map" => draw(app, args, caller, true).await,
        _ => draw(app, args, caller, false).await,
    }
}

async fn draw(app: &AppHandle, args: Value, caller: Option<&str>, map: bool) -> Result<Value> {
    let room = crate::mcp::caller_chat(&app.state::<super::AppState>().ptys, caller);
    let replace = arg(&args, "id").map(str::to_string);
    let task_id = arg(&args, "task_id").map(str::to_string);
    let agent = arg(&args, "agent").map(str::to_string);
    let (services, repos) = services_of(&args)?;
    let routes = if map { vec![] } else { strings(args.get("routes")) };
    let steps = if map { calls_of(&args, &services)? } else { steps_of(&args, &services, &routes)? };
    let drawing = Drawing {
        title: required(&args, "title")?.to_string(),
        question: arg(&args, "question").unwrap_or_default().to_string(),
        services,
        steps,
        routes,
        source: String::new(),
        map,
    };
    let flow = super::blocking(app.clone(), move |state| {
        let mut drawing = drawing;
        for (service, repo) in drawing.services.iter_mut().zip(repos) {
            let Some(repo) = repo else { continue };
            let project = super::project_named(state, &repo)?;
            service.repo = Some(project.name.clone());
            service.repo_key = Some(super::repo_key(&project));
            service.commit = git::default_tip(&project.repo(), &project.default_branch);
        }
        let task = task_id.and_then(|id| state.config.task(&id).ok());
        drawing.source = super::agent_source(agent.as_deref(), task.as_ref());
        // The flow this chat was asked to draw, still empty, is drawn in
        // its place rather than beside it (FLOW-9).
        let replace =
            replace.or_else(|| super::flows::room_name(room.as_deref()).and_then(|r| state.flows.waiting_for(&r)));
        let flow = state.flows.draw(drawing, replace.as_deref())?;
        super::flows::give_caller_chat(state, &flow.id, room.as_deref());
        state.flows.get(&flow.id)
    })
    .await?;
    crate::flows::drawn(app, &flow);
    Ok(json!({
        "drawn": flow.id,
        "steps": flow.steps.len(),
        "map": flow.map,
        "shown": "in Layer's Flows view; the user was offered to open it",
    }))
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

/// The services, and the repository each names, resolved once on the
/// blocking pool, where the registered ones are read.
fn services_of(args: &Value) -> Result<(Vec<Service>, Vec<Option<String>>)> {
    let list =
        args.get("services").and_then(Value::as_array).ok_or_else(|| Error::Other("services is required".into()))?;
    let mut services = Vec::new();
    let mut repos = Vec::new();
    for s in list {
        services.push(Service {
            name: s.get("name").and_then(Value::as_str).unwrap_or_default().to_string(),
            kind: s.get("kind").and_then(Value::as_str).unwrap_or_default().to_string(),
            repo: None,
            repo_key: None,
            commit: None,
        });
        repos.push(s.get("repo").and_then(Value::as_str).map(str::trim).filter(|r| !r.is_empty()).map(str::to_string));
    }
    Ok((services, repos))
}

/// An index, or a name among `names` (any case): agents give either.
fn index_of(v: &Value, names: &[String], what: &str, at: usize) -> Result<usize> {
    if let Some(i) = v.as_u64() {
        return Ok(i as usize);
    }
    if let Some(name) = v.as_str() {
        if let Ok(i) = name.trim().parse::<usize>() {
            return Ok(i);
        }
        if let Some(i) = names.iter().position(|n| n.trim().eq_ignore_ascii_case(name.trim())) {
            return Ok(i);
        }
        return Err(Error::Other(format!("step {at} names {what} {name:?}, which the flow does not have")));
    }
    Err(Error::Other(format!("step {at}'s {what} is neither an index nor a name")))
}

fn steps_of(args: &Value, services: &[Service], routes: &[String]) -> Result<Vec<Step>> {
    let list = args.get("steps").and_then(Value::as_array).ok_or_else(|| Error::Other("steps is required".into()))?;
    let names: Vec<String> = services.iter().map(|s| s.name.clone()).collect();
    let text = |s: &Value, k: &str| s.get(k).and_then(Value::as_str).map(str::to_string);
    let mut out = Vec::new();
    for (i, s) in list.iter().enumerate() {
        let service = index_of(s.get("service").unwrap_or(&Value::Null), &names, "service", i)?;
        let step_routes = s
            .get("routes")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(|r| index_of(r, routes, "route", i)).collect::<Result<Vec<usize>>>())
            .transpose()?
            .unwrap_or_default();
        out.push(Step {
            service,
            title: text(s, "title").unwrap_or_default(),
            what: text(s, "what").unwrap_or_default(),
            data: strings(s.get("data")),
            file: text(s, "file"),
            line: s.get("line").and_then(Value::as_u64).and_then(|l| u32::try_from(l).ok()),
            routes: step_routes,
            ms: s.get("ms").and_then(Value::as_u64).and_then(|l| u32::try_from(l).ok()),
            branch: text(s, "branch"),
            end: text(s, "end"),
            to: None,
            via: None,
        });
    }
    Ok(out)
}

/// A map's calls, as steps from their caller to what they reach (FLOW-14).
fn calls_of(args: &Value, services: &[Service]) -> Result<Vec<Step>> {
    let list = args.get("calls").and_then(Value::as_array).ok_or_else(|| Error::Other("calls is required".into()))?;
    let names: Vec<String> = services.iter().map(|s| s.name.clone()).collect();
    let text = |s: &Value, k: &str| s.get(k).and_then(Value::as_str).map(str::to_string);
    let mut out = Vec::new();
    for (i, s) in list.iter().enumerate() {
        let end = |k: &str| index_of(s.get(k).unwrap_or(&Value::Null), &names, k, i);
        out.push(Step {
            service: end("from").map_err(|e| Error::Other(e.to_string().replacen("step", "call", 1)))?,
            to: Some(end("to").map_err(|e| Error::Other(e.to_string().replacen("step", "call", 1)))?),
            via: text(s, "via"),
            title: text(s, "title").unwrap_or_default(),
            what: text(s, "what").unwrap_or_default(),
            data: strings(s.get("data")),
            file: text(s, "file"),
            line: s.get("line").and_then(Value::as_u64).and_then(|l| u32::try_from(l).ok()),
            routes: vec![],
            ms: None,
            branch: None,
            end: None,
        });
    }
    Ok(out)
}

fn repos(f: &MeasuredFlow) -> Vec<String> {
    let mut out: Vec<String> = f.flow.services.iter().filter_map(|s| s.repo.clone()).collect();
    out.dedup();
    out
}

fn summary(f: &MeasuredFlow, now: i64) -> Value {
    json!({
        "id": f.flow.id,
        "title": f.flow.title,
        "map": f.flow.map,
        "question": f.flow.question,
        "repos": repos(f),
        "steps": f.flow.steps.len(),
        "drawn": super::age(f.flow.drawn_at, now),
        "steps_out_of_date": f.stale.len(),
    })
}

fn whole(f: &MeasuredFlow) -> Value {
    let flow = &f.flow;
    json!({
        "id": flow.id,
        "title": flow.title,
        "map": flow.map,
        "question": flow.question,
        "routes": flow.routes,
        "services": flow.services.iter().map(|s| json!({ "name": s.name, "kind": s.kind, "repo": s.repo })).collect::<Vec<_>>(),
        "steps": flow.steps.iter().enumerate().map(|(i, s)| json!({
            "service": flow.services.get(s.service).map(|v| v.name.clone()),
            "to": s.to.and_then(|t| flow.services.get(t)).map(|v| v.name.clone()),
            "via": s.via,
            "title": s.title,
            "what": s.what,
            "data": s.data,
            "file": s.file,
            "line": s.line,
            "routes": s.routes,
            "branch": s.branch,
            "end": s.end,
            "may_be_out_of_date": f.stale.contains(&i),
            "notes": flow.notes.iter().filter(|n| n.step == i).map(|n| n.text.clone()).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_names_its_service_by_index_or_by_name() {
        let names = vec!["Web".to_string(), "Auth service".to_string()];
        assert_eq!(index_of(&json!(1), &names, "service", 0).ok(), Some(1));
        assert_eq!(index_of(&json!("auth service"), &names, "service", 0).ok(), Some(1));
        assert_eq!(index_of(&json!("0"), &names, "service", 0).ok(), Some(0));
        assert!(index_of(&json!("Billing"), &names, "service", 3).is_err_and(|e| e.to_string().contains("step 3")));
    }

    #[test]
    fn steps_are_read_from_what_an_agent_sends() {
        let services = vec![
            Service { name: "Web".into(), kind: String::new(), repo: None, repo_key: None, commit: None },
            Service { name: "Auth".into(), kind: String::new(), repo: None, repo_key: None, commit: None },
        ];
        let routes = vec!["signed in".to_string(), "expired".to_string()];
        let args = json!({ "steps": [
            { "service": "Auth", "title": "Check", "what": "checks", "data": ["token"], "file": "a.ts", "line": 3, "routes": ["expired"], "end": "bad" }
        ]});
        let steps = steps_of(&args, &services, &routes).expect("read");
        assert_eq!(steps[0].service, 1);
        assert_eq!(steps[0].routes, vec![1]);
        assert_eq!(steps[0].line, Some(3));
        assert_eq!(steps[0].end.as_deref(), Some("bad"));
    }

    #[test]
    fn a_map_s_calls_name_both_their_services_by_index_or_by_name() {
        let services = vec![
            Service { name: "Core".into(), kind: String::new(), repo: None, repo_key: None, commit: None },
            Service { name: "HOS".into(), kind: String::new(), repo: None, repo_key: None, commit: None },
        ];
        let args = json!({ "calls": [
            { "from": "core", "to": 1, "via": "http", "what": "offers", "data": ["hos.api.url"], "file": "a.properties", "line": 4 }
        ]});
        let calls = calls_of(&args, &services).expect("read");
        assert_eq!((calls[0].service, calls[0].to), (0, Some(1)));
        assert_eq!(calls[0].via.as_deref(), Some("http"));
        let bad = calls_of(&json!({ "calls": [{ "from": "Core", "to": "Billing", "what": "x" }] }), &services);
        assert!(bad.is_err_and(|e| e.to_string().contains("call 0")));
    }
}
