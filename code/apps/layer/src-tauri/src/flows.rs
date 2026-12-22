//! Flows (§33, FLOW-1…12): how one request moves through a system, step by
//! step, service by service, as an agent drew it from the code.
//!
//! A flow is drawn, not maintained: when the code moves on, the steps whose
//! files changed say so (FLOW-3, measured in `commands/flows.rs`), and the
//! flow is drawn again. So nothing here edits a step; a flow is replaced
//! whole, and only its notes are written by hand.
//!
//! In `flows.json`, beside `config.json`, written whole on each change from
//! blocking work, as `notes.json` is. On this Mac only for now: sharing them
//! with the workspace is `openspec/changes/share-flows-with-the-workspace`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

mod map;
pub use map::{MAP_CALLS, MAP_SERVICES, VIAS};

/// FLOW-11. A list past this has stopped being read.
pub const MAX_FLOWS: usize = 100;
pub const MAX_SERVICES: usize = 10;
pub const MAX_STEPS: usize = 60;
pub const MAX_ROUTES: usize = 4;
pub const MAX_DATA: usize = 12;
/// In characters.
const TITLE_MAX: usize = 120;
const QUESTION_MAX: usize = 300;
const NAME_MAX: usize = 40;
const WHAT_MAX: usize = 600;
const KEY_MAX: usize = 40;
const BRANCH_MAX: usize = 200;
pub const NOTE_MAX: usize = 500;
const VERSION: u32 = 1;

/// What a service is, for its icon. Anything else is drawn as `service`.
pub const KINDS: &[&str] = &["user", "web", "app", "service", "db", "queue", "cache", "external"];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Service {
    pub name: String,
    #[serde(default)]
    pub kind: String,
    /// The registered repository it lives in, by name, as it was drawn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    /// That repository by where it fetches from (`git::remote_key`), so the
    /// flow outlives the repository's registration, as notes do (MEM-7).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_key: Option<String>,
    /// Its default branch's tip when the flow was drawn (FLOW-3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Step {
    /// Index into the flow's services.
    pub service: usize,
    pub title: String,
    pub what: String,
    /// The data it carries on to the next step, by name.
    #[serde(default)]
    pub data: Vec<String>,
    /// Relative to its service's repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    /// Indexes into the flow's routes; empty means on every route.
    #[serde(default)]
    pub routes: Vec<usize>,
    /// About how long it takes, in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ms: Option<u32>,
    /// What decides where the request goes from here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// "good" or "bad": the request ends here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<String>,
    /// In a map (FLOW-14), the service this call reaches: `service` calls `to`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<usize>,
    /// In a map, how it reaches it: one of `VIAS`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct StepNote {
    pub id: String,
    /// Index into the flow's steps.
    pub step: usize,
    pub text: String,
    /// Unix milliseconds.
    pub at: i64,
    #[serde(default)]
    pub by: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Flow {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub question: String,
    pub services: Vec<Service>,
    pub steps: Vec<Step>,
    /// Named routes; the first is the main one. Empty: one route.
    #[serde(default)]
    pub routes: Vec<String>,
    /// Unix milliseconds.
    pub drawn_at: i64,
    /// Who drew it: "Claude Code in DEV-12", "an agent".
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub notes: Vec<StepNote>,
    /// A map of who calls whom (FLOW-14) rather than one request's path:
    /// its steps are calls, in no order, with no routes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub map: bool,
    /// Its own chat's room under `_chat` (FLOW-13): the chat that drew it,
    /// or the one opened beside it first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<String>,
}

/// Whether a chat room is a flow's (FLOW-13): `flow-` and eight letters or
/// digits, as `new_chat_room` names them, so no name climbs out of `_chat`.
pub fn is_chat_room(name: &str) -> bool {
    match name.strip_prefix("flow-") {
        Some(rest) => rest.len() == 8 && rest.chars().all(|c| c.is_ascii_alphanumeric()),
        // A chat from the Chat tab that drew a flow. Hex only: "henchman" and
        // "routines" are eight letters too.
        None => name.len() == 8 && name.chars().all(|c| c.is_ascii_hexdigit()),
    }
}

/// A new room for a flow's chat.
pub fn new_chat_room() -> String {
    format!("flow-{}", &uuid::Uuid::new_v4().simple().to_string()[..8])
}

/// A flow as an agent hands it over: the repositories already resolved to
/// their key and commit by the caller, which knows the registered ones.
#[derive(Clone, Debug, Default)]
pub struct Drawing {
    pub title: String,
    pub question: String,
    pub services: Vec<Service>,
    pub steps: Vec<Step>,
    pub routes: Vec<String>,
    pub source: String,
    pub map: bool,
}

fn clean(field: &str, text: &str, max: usize, required: bool) -> Result<String> {
    let t = text.trim();
    if required && t.is_empty() {
        return Err(Error::Other(format!("{field} is empty")));
    }
    if t.chars().count() > max {
        return Err(Error::Other(format!("{field} is longer than {max} characters; say it shorter")));
    }
    Ok(t.to_string())
}

fn clean_opt(field: &str, text: Option<&str>, max: usize) -> Result<Option<String>> {
    match text.map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) => clean(field, t, max, true).map(Some),
        None => Ok(None),
    }
}

/// A path as git will be given it: relative, inside the repository.
fn clean_file(field: &str, raw: &str) -> Result<Option<String>> {
    let p = raw.trim().trim_start_matches("./");
    if p.is_empty() {
        return Ok(None);
    }
    if p.starts_with('/') || p.starts_with('-') || p.split('/').any(|seg| seg == "..") || p.len() > 300 {
        return Err(Error::Other(format!(
            "{field}: {raw:?} is not a path inside the repository; give it relative to the repository's root"
        )));
    }
    Ok(Some(p.to_string()))
}

/// Names trimmed and told apart, kinds one of `KINDS`.
fn clean_services(list: Vec<Service>) -> Result<Vec<Service>> {
    let mut services = Vec::with_capacity(list.len());
    for (i, s) in list.into_iter().enumerate() {
        let name = clean(&format!("service {i}'s name"), &s.name, NAME_MAX, true)?;
        if services.iter().any(|o: &Service| o.name.eq_ignore_ascii_case(&name)) {
            return Err(Error::Other(format!("two services are called {name}")));
        }
        let kind = s.kind.trim().to_ascii_lowercase();
        let kind = if KINDS.contains(&kind.as_str()) { kind } else { "service".to_string() };
        services.push(Service { name, kind, ..s });
    }
    Ok(services)
}

/// Check a drawing against FLOW-1, and spell it one way. The whole flow is
/// refused on the first fault, naming the step, so the agent can fix that.
pub fn checked(d: Drawing) -> Result<Drawing> {
    if d.map {
        return map::checked(d);
    }
    let title = clean("title", &d.title, TITLE_MAX, true)?;
    let question = clean("question", &d.question, QUESTION_MAX, false)?;
    if d.services.is_empty() || d.services.len() > MAX_SERVICES {
        return Err(Error::Other(format!("a flow has 1 to {MAX_SERVICES} services, not {}", d.services.len())));
    }
    if d.steps.is_empty() || d.steps.len() > MAX_STEPS {
        return Err(Error::Other(format!("a flow has 1 to {MAX_STEPS} steps, not {}", d.steps.len())));
    }
    if d.routes.len() > MAX_ROUTES {
        return Err(Error::Other(format!("a flow has at most {MAX_ROUTES} routes")));
    }
    let routes =
        d.routes.iter().map(|r| clean("a route's name", r, NAME_MAX, true)).collect::<Result<Vec<String>>>()?;
    let services = clean_services(d.services)?;
    let mut steps = Vec::with_capacity(d.steps.len());
    for (i, s) in d.steps.into_iter().enumerate() {
        let at = format!("step {i}");
        if s.service >= services.len() {
            return Err(Error::Other(format!(
                "{at} is on service {}, but there are only {} services (counted from 0)",
                s.service,
                services.len()
            )));
        }
        if s.data.len() > MAX_DATA {
            return Err(Error::Other(format!("{at} carries more than {MAX_DATA} keys; name the ones that matter")));
        }
        let mut data: Vec<String> = Vec::new();
        for k in &s.data {
            let k = clean(&format!("{at}'s data"), k, KEY_MAX, true)?;
            if !data.contains(&k) {
                data.push(k);
            }
        }
        if let Some(r) = s.routes.iter().find(|r| **r >= routes.len().max(1)) {
            return Err(Error::Other(format!("{at} is on route {r}, but the flow names {} routes", routes.len())));
        }
        let end = match s.end.as_deref().map(str::trim).filter(|e| !e.is_empty()) {
            None => None,
            Some("good") => Some("good".to_string()),
            Some("bad") => Some("bad".to_string()),
            Some(other) => return Err(Error::Other(format!("{at}'s end is {other:?}; say good or bad"))),
        };
        let file = match &s.file {
            Some(f) => clean_file(&format!("{at}'s file"), f)?,
            None => None,
        };
        let mut route_ids = s.routes.clone();
        route_ids.sort_unstable();
        route_ids.dedup();
        steps.push(Step {
            service: s.service,
            title: clean(&format!("{at}'s title"), &s.title, TITLE_MAX, true)?,
            what: clean(&format!("{at}'s what"), &s.what, WHAT_MAX, true)?,
            data,
            line: s.line.filter(|_| file.is_some()).filter(|l| *l > 0),
            file,
            routes: route_ids,
            ms: s.ms,
            branch: clean_opt(&format!("{at}'s branch"), s.branch.as_deref(), BRANCH_MAX)?,
            end,
            to: None,
            via: None,
        });
    }
    Ok(Drawing { title, question, services, steps, routes, source: d.source, map: false })
}

#[derive(Default, Debug)]
struct Book {
    flows: Vec<Flow>,
}

impl Book {
    fn parse(raw: &str) -> Option<Self> {
        let v: serde_json::Value = serde_json::from_str(raw).ok()?;
        let flows = serde_json::from_value(v.get("flows")?.clone()).ok()?;
        Some(Self { flows })
    }

    fn to_json(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec_pretty(&serde_json::json!({ "version": VERSION, "flows": self.flows }))?)
    }

    fn find(&mut self, id: &str) -> Result<&mut Flow> {
        self.flows.iter_mut().find(|f| f.id == id).ok_or_else(|| Error::NotFound(format!("flow {id}")))
    }

    /// A new flow, or `replace`'s drawn again in its place: its notes stay
    /// on the steps whose title stays, the rest go with their steps.
    fn draw(&mut self, d: Drawing, replace: Option<&str>, now: i64) -> Result<Flow> {
        let d = checked(d)?;
        let old = match replace {
            Some(id) => Some(self.find(id)?.clone()),
            None => None,
        };
        if old.is_none() && self.flows.len() >= MAX_FLOWS {
            return Err(Error::Other(format!(
                "Layer already keeps {MAX_FLOWS} flows; ask the user which to delete, or draw one again by its id"
            )));
        }
        let notes = old
            .as_ref()
            .map(|o| {
                o.notes
                    .iter()
                    .filter_map(|n| {
                        let title = &o.steps.get(n.step)?.title;
                        let step = d.steps.iter().position(|s| s.title.eq_ignore_ascii_case(title))?;
                        Some(StepNote { step, ..n.clone() })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let flow = Flow {
            id: old.as_ref().map(|o| o.id.clone()).unwrap_or_else(|| uuid::Uuid::now_v7().to_string()),
            title: d.title,
            question: d.question,
            services: d.services,
            steps: d.steps,
            routes: d.routes,
            drawn_at: now,
            source: d.source,
            notes,
            map: d.map,
            chat: old.as_ref().and_then(|o| o.chat.clone()),
        };
        self.flows.retain(|f| f.id != flow.id);
        self.flows.push(flow.clone());
        Ok(flow)
    }

    /// A flow asked for and not drawn yet (FLOW-9): the question as its
    /// title, no steps, and the chat asked to draw it, which fills it in.
    fn start(&mut self, question: &str, room: &str, now: i64) -> Result<Flow> {
        let question = clean("the question", question, QUESTION_MAX, true)?;
        if self.flows.len() >= MAX_FLOWS {
            return Err(Error::Other(format!("Layer already keeps {MAX_FLOWS} flows; delete one first")));
        }
        let flow = Flow {
            id: uuid::Uuid::now_v7().to_string(),
            title: question.chars().take(TITLE_MAX).collect(),
            question,
            services: vec![],
            steps: vec![],
            routes: vec![],
            drawn_at: now,
            source: "you".into(),
            notes: vec![],
            map: false,
            chat: Some(room.to_string()),
        };
        self.flows.push(flow.clone());
        Ok(flow)
    }

    /// The flow a chat was started to draw and has not yet (FLOW-9).
    fn waiting_for(&self, room: &str) -> Option<String> {
        self.flows.iter().find(|f| f.steps.is_empty() && f.chat.as_deref() == Some(room)).map(|f| f.id.clone())
    }

    fn note(&mut self, id: &str, step: usize, text: &str, by: &str, now: i64) -> Result<Flow> {
        let text = clean("a note", text, NOTE_MAX, true)?;
        let flow = self.find(id)?;
        if step >= flow.steps.len() {
            return Err(Error::NotFound(format!("step {step} of flow {id}")));
        }
        flow.notes.push(StepNote { id: uuid::Uuid::now_v7().to_string(), step, text, at: now, by: by.to_string() });
        Ok(flow.clone())
    }

    fn unnote(&mut self, id: &str, note: &str) -> Result<Flow> {
        let flow = self.find(id)?;
        let before = flow.notes.len();
        flow.notes.retain(|n| n.id != note);
        if flow.notes.len() == before {
            return Err(Error::NotFound(format!("note {note}")));
        }
        Ok(flow.clone())
    }

    /// Keeps a chat it has: a flow has one chat, whoever asks later.
    fn give_chat(&mut self, id: &str, room: &str) -> Result<Flow> {
        let flow = self.find(id)?;
        if flow.chat.is_none() {
            flow.chat = Some(room.to_string());
        }
        Ok(flow.clone())
    }

    fn delete(&mut self, id: &str) -> Result<Flow> {
        let at = self.flows.iter().position(|f| f.id == id).ok_or_else(|| Error::NotFound(format!("flow {id}")))?;
        Ok(self.flows.remove(at))
    }

    /// Newest first (FLOW-4).
    fn all(&self) -> Vec<Flow> {
        let mut out = self.flows.clone();
        out.sort_by_key(|f| std::cmp::Reverse(f.drawn_at));
        out
    }
}

pub struct Flows {
    path: PathBuf,
    book: parking_lot::Mutex<Book>,
}

impl Flows {
    /// FLOW-11: an unreadable file is kept aside, and Layer starts with none.
    pub fn load(dir: &Path) -> Self {
        let path = dir.join("flows.json");
        let book = match std::fs::read_to_string(&path) {
            Ok(raw) => Book::parse(&raw).unwrap_or_else(|| {
                let kept = path.with_extension("json.unreadable");
                let _ = std::fs::copy(&path, &kept);
                eprintln!("flows.json could not be read; starting empty, the old one is at {}", kept.display());
                Book::default()
            }),
            Err(_) => Book::default(),
        };
        Self { path, book: parking_lot::Mutex::new(book) }
    }

    pub fn all(&self) -> Vec<Flow> {
        self.book.lock().all()
    }

    pub fn get(&self, id: &str) -> Result<Flow> {
        self.book.lock().find(id).map(|f| f.clone())
    }

    pub fn draw(&self, d: Drawing, replace: Option<&str>) -> Result<Flow> {
        self.change(|book, now| book.draw(d, replace, now))
    }

    pub fn start(&self, question: &str, room: &str) -> Result<Flow> {
        self.change(|book, now| book.start(question, room, now))
    }

    pub fn waiting_for(&self, room: &str) -> Option<String> {
        self.book.lock().waiting_for(room)
    }

    pub fn note(&self, id: &str, step: usize, text: &str, by: &str) -> Result<Flow> {
        self.change(|book, now| book.note(id, step, text, by, now))
    }

    pub fn unnote(&self, id: &str, note: &str) -> Result<Flow> {
        self.change(|book, _| book.unnote(id, note))
    }

    pub fn delete(&self, id: &str) -> Result<Flow> {
        self.change(|book, _| book.delete(id))
    }

    /// The flow's chat room, given `room` when it has none yet (FLOW-13).
    pub fn give_chat(&self, id: &str, room: &str) -> Result<Flow> {
        self.change(|book, _| book.give_chat(id, room))
    }

    /// Make a change and write the whole file under one lock, so two changes
    /// never write over each other. Blocking: only from `commands::blocking`.
    fn change<T>(&self, f: impl FnOnce(&mut Book, i64) -> Result<T>) -> Result<T> {
        let mut book = self.book.lock();
        let out = f(&mut book, code_villain_time::Timestamp::now().as_millisecond())?;
        crate::config::write_whole(&self.path, &book.to_json()?)?;
        Ok(out)
    }
}

/// Say a flow was drawn, so an open Flows view reads them again and the
/// window offers to open it. Its own changes the view reads after itself.
pub fn drawn(app: &tauri::AppHandle, flow: &Flow) {
    use tauri::Emitter;
    let _ = app.emit("flows:drawn", serde_json::json!({ "id": flow.id, "title": flow.title }));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(name: &str) -> Service {
        Service { name: name.into(), kind: "service".into(), repo: None, repo_key: None, commit: None }
    }

    fn step(service: usize, title: &str) -> Step {
        Step {
            service,
            title: title.into(),
            what: "does a thing".into(),
            data: vec![],
            file: None,
            line: None,
            routes: vec![],
            ms: None,
            branch: None,
            end: None,
            to: None,
            via: None,
        }
    }

    fn drawing(steps: Vec<Step>) -> Drawing {
        Drawing {
            title: "Sign-in".into(),
            question: "how does sign-in work?".into(),
            services: vec![service("Web"), service("Auth")],
            steps,
            routes: vec![],
            source: "an agent".into(),
            map: false,
        }
    }

    #[test]
    fn a_step_on_a_service_that_is_not_there_is_refused_naming_the_step() {
        let refused = checked(drawing(vec![step(0, "a"), step(4, "b")]));
        assert!(refused.is_err_and(|e| e.to_string().contains("step 1 is on service 4")));
    }

    #[test]
    fn a_file_outside_the_repository_is_refused() {
        for bad in ["/etc/passwd", "../x", "--output=x"] {
            let mut s = step(0, "a");
            s.file = Some(bad.into());
            assert!(checked(drawing(vec![s])).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_unknown_kind_is_drawn_as_a_service_and_a_line_needs_a_file() {
        let mut d = drawing(vec![step(0, "a")]);
        d.services[0].kind = "Database Thing".into();
        d.steps[0].line = Some(12);
        let d = checked(d).expect("checked");
        assert_eq!(d.services[0].kind, "service");
        assert_eq!(d.steps[0].line, None);
    }

    #[test]
    fn an_end_is_good_or_bad() {
        let mut s = step(0, "a");
        s.end = Some("maybe".into());
        assert!(checked(drawing(vec![s])).is_err());
    }

    #[test]
    fn a_flow_keeps_its_first_chat_when_given_another_and_when_drawn_again() {
        let mut book = Book::default();
        let first = book.draw(drawing(vec![step(0, "Open page")]), None, 1).expect("drawn");
        assert_eq!(first.chat, None);
        book.give_chat(&first.id, "flow-aaaa1111").expect("given");
        let kept = book.give_chat(&first.id, "flow-bbbb2222").expect("given");
        assert_eq!(kept.chat.as_deref(), Some("flow-aaaa1111"));
        let again = book.draw(drawing(vec![step(0, "Open page")]), Some(&first.id), 2).expect("drawn again");
        assert_eq!(again.chat.as_deref(), Some("flow-aaaa1111"));
    }

    #[test]
    fn a_flow_asked_for_waits_in_its_chat_until_drawn_in_its_place() {
        let mut book = Book::default();
        let asked = book.start("  how does sign-in work?  ", "flow-aaaa1111", 1).expect("started");
        assert_eq!(asked.title, "how does sign-in work?");
        assert!(asked.steps.is_empty());
        assert_eq!(book.waiting_for("flow-aaaa1111"), Some(asked.id.clone()));
        assert_eq!(book.waiting_for("flow-bbbb2222"), None);

        let drawn = book.draw(drawing(vec![step(0, "Open page")]), Some(&asked.id), 2).expect("drawn");
        assert_eq!(drawn.id, asked.id);
        assert_eq!(drawn.title, "Sign-in");
        assert_eq!(drawn.chat.as_deref(), Some("flow-aaaa1111"));
        assert_eq!(book.waiting_for("flow-aaaa1111"), None);
        assert_eq!(book.all().len(), 1);
    }

    #[test]
    fn only_a_flow_room_name_is_a_flow_chat() {
        assert!(is_chat_room(&new_chat_room()));
        assert!(is_chat_room("ab12cd34"), "a chat from the Chat tab");
        for bad in ["henchman", "routines", "flow-../../x", "flow-", "flow-abcd123", "flow-abcd12345", "ab12cd3"] {
            assert!(!is_chat_room(bad), "{bad}");
        }
    }

    #[test]
    fn drawing_again_keeps_the_notes_of_steps_whose_title_stays() {
        let mut book = Book::default();
        let first = book.draw(drawing(vec![step(0, "Open page"), step(1, "Check token")]), None, 1).expect("drawn");
        book.note(&first.id, 1, "the token is a JWT", "you", 2).expect("noted");
        book.note(&first.id, 0, "gone with its step", "you", 2).expect("noted");

        let again = book
            .draw(drawing(vec![step(1, "Check token"), step(0, "Show page")]), Some(&first.id), 3)
            .expect("drawn again");
        assert_eq!(again.id, first.id);
        assert_eq!(again.notes.len(), 1);
        assert_eq!(again.notes[0].step, 0, "moved with its step");
        assert_eq!(book.all().len(), 1);
    }

    #[test]
    fn past_the_cap_a_new_flow_is_refused_but_one_can_be_drawn_again() {
        let mut book = Book::default();
        for i in 0..MAX_FLOWS {
            book.draw(drawing(vec![step(0, "a")]), None, i as i64).expect("under the cap");
        }
        assert!(book.draw(drawing(vec![step(0, "a")]), None, 999).is_err_and(|e| e.to_string().contains("delete")));
        let id = book.all()[0].id.clone();
        assert!(book.draw(drawing(vec![step(0, "b")]), Some(&id), 999).is_ok());
    }

    #[test]
    fn flows_survive_a_restart_and_an_unreadable_file_is_kept_aside() {
        let dir = std::env::temp_dir().join(format!("vl-flows-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let flows = Flows::load(&dir);
        let f = flows.draw(drawing(vec![step(0, "a")]), None).expect("drawn");
        assert_eq!(Flows::load(&dir).get(&f.id).expect("read back").title, "Sign-in");

        std::fs::write(dir.join("flows.json"), "{ not json").expect("written");
        assert!(Flows::load(&dir).all().is_empty());
        assert!(dir.join("flows.json.unreadable").exists());
    }
}
