//! Maps (FLOW-14): which service calls which, and how, as an agent read it
//! from the code. A map is kept as a flow whose steps are its calls, so
//! notes, out-of-date files and links to the code work the same on both.

use super::{clean, clean_file, clean_services, Drawing, Step, KEY_MAX, MAX_DATA, TITLE_MAX, WHAT_MAX};
use crate::error::{Error, Result};

/// A system past this is two maps: one per area.
pub const MAP_SERVICES: usize = 40;
pub const MAP_CALLS: usize = 150;
/// How a call reaches its service, for its line. Anything else is `other`.
pub const VIAS: &[&str] = &["http", "grpc", "queue", "db", "cache", "file", "other"];

/// Check a map, and spell it one way. As with a flow, the first fault
/// refuses the whole map, naming the call.
pub(super) fn checked(d: Drawing) -> Result<Drawing> {
    let title = clean("title", &d.title, TITLE_MAX, true)?;
    let question = clean("question", &d.question, super::QUESTION_MAX, false)?;
    if d.services.len() < 2 || d.services.len() > MAP_SERVICES {
        return Err(Error::Other(format!("a map has 2 to {MAP_SERVICES} services, not {}", d.services.len())));
    }
    if d.steps.is_empty() || d.steps.len() > MAP_CALLS {
        return Err(Error::Other(format!(
            "a map has 1 to {MAP_CALLS} calls, not {}; draw one map per area",
            d.steps.len()
        )));
    }
    let services = clean_services(d.services)?;
    let mut calls: Vec<Step> = Vec::with_capacity(d.steps.len());
    for (i, s) in d.steps.into_iter().enumerate() {
        let at = format!("call {i}");
        let n = services.len();
        let to = s.to.ok_or_else(|| Error::Other(format!("{at} has no to: name the service it calls")))?;
        for (end, ix) in [("from", s.service), ("to", to)] {
            if ix >= n {
                return Err(Error::Other(format!(
                    "{at}'s {end} is service {ix}, but there are only {n} services (counted from 0)"
                )));
            }
        }
        if s.service == to {
            return Err(Error::Other(format!("{at} calls its own service; leave calls inside a service out")));
        }
        let via = s.via.as_deref().map(|v| v.trim().to_ascii_lowercase()).unwrap_or_default();
        let via = if VIAS.contains(&via.as_str()) { via } else { "other".to_string() };
        if s.data.len() > MAX_DATA {
            return Err(Error::Other(format!("{at} names more than {MAX_DATA} keys; name the ones that matter")));
        }
        let mut data: Vec<String> = Vec::new();
        for k in &s.data {
            let k = clean(&format!("{at}'s data"), k, KEY_MAX, true)?;
            if !data.contains(&k) {
                data.push(k);
            }
        }
        let file = match &s.file {
            Some(f) => clean_file(&format!("{at}'s file"), f)?,
            None => None,
        };
        let title = match s.title.trim() {
            "" => format!("{} → {}", services[s.service].name, services[to].name),
            t => clean(&format!("{at}'s title"), t, TITLE_MAX, true)?,
        };
        // Two calls the same way between the same two services are one line
        // on the map, so they are one call: the agent says both in `what`.
        if calls.iter().any(|c| c.service == s.service && c.to == Some(to) && c.via.as_deref() == Some(&via)) {
            return Err(Error::Other(format!(
                "{at} repeats a call from {} to {} by {via}; say both in one call's what",
                services[s.service].name, services[to].name
            )));
        }
        calls.push(Step {
            service: s.service,
            title,
            what: clean(&format!("{at}'s what"), &s.what, WHAT_MAX, true)?,
            data,
            line: s.line.filter(|_| file.is_some()).filter(|l| *l > 0),
            file,
            routes: vec![],
            ms: None,
            branch: None,
            end: None,
            to: Some(to),
            via: Some(via),
        });
    }
    Ok(Drawing { title, question, services, steps: calls, routes: vec![], source: d.source, map: true })
}

#[cfg(test)]
mod tests {
    use super::super::Service;
    use super::*;

    fn service(name: &str) -> Service {
        Service { name: name.into(), kind: "service".into(), repo: None, repo_key: None, commit: None }
    }

    fn call(from: usize, to: Option<usize>, via: &str) -> Step {
        Step {
            service: from,
            title: String::new(),
            what: "asks for offers".into(),
            data: vec![],
            file: None,
            line: None,
            routes: vec![1],
            ms: Some(3),
            branch: Some("x".into()),
            end: Some("good".into()),
            to,
            via: Some(via.into()),
        }
    }

    fn map(calls: Vec<Step>) -> Drawing {
        Drawing {
            title: "Backends".into(),
            question: "which backend talks to which?".into(),
            services: vec![service("Core"), service("Hotels"), service("Kafka")],
            steps: calls,
            routes: vec!["ignored".into()],
            source: "an agent".into(),
            map: true,
        }
    }

    #[test]
    fn a_call_is_named_after_its_two_services_and_keeps_only_what_a_map_shows() {
        let d = super::super::checked(map(vec![call(0, Some(1), "HTTP"), call(1, Some(2), "carrier pigeon")]))
            .expect("checked");
        assert!(d.map);
        assert_eq!(d.steps[0].title, "Core → Hotels");
        assert_eq!(d.steps[0].via.as_deref(), Some("http"));
        assert_eq!(d.steps[1].via.as_deref(), Some("other"));
        assert!(d.routes.is_empty());
        assert_eq!((d.steps[0].ms, d.steps[0].end.clone(), d.steps[0].routes.len()), (None, None, 0));
    }

    #[test]
    fn a_call_without_a_service_to_reach_or_to_itself_is_refused_naming_it() {
        let none = checked(map(vec![call(0, Some(1), "http"), call(0, None, "http")]));
        assert!(none.is_err_and(|e| e.to_string().contains("call 1 has no to")));
        let missing = checked(map(vec![call(0, Some(7), "http")]));
        assert!(missing.is_err_and(|e| e.to_string().contains("call 0's to is service 7")));
        let itself = checked(map(vec![call(2, Some(2), "queue")]));
        assert!(itself.is_err_and(|e| e.to_string().contains("its own service")));
    }

    #[test]
    fn the_same_call_twice_is_refused_but_another_way_between_the_same_two_is_not() {
        assert!(checked(map(vec![call(0, Some(1), "http"), call(0, Some(1), "http")])).is_err());
        assert!(checked(map(vec![call(0, Some(1), "http"), call(0, Some(1), "queue")])).is_ok());
        assert!(checked(map(vec![call(0, Some(1), "http"), call(1, Some(0), "http")])).is_ok());
    }
}
