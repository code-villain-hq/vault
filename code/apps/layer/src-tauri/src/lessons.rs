//! Lessons (§32, LESN-1…9): what working on a repository taught, kept until
//! Work on lessons turns them into changes in it.
//!
//! A note (§16) is read by every later task, so a wrong one steers them all.
//! A lesson is read by no task: it waits, raw, until there are enough of
//! them to change the repository's own instructions, its pull request
//! template or its checks in one reviewed pull request (LESN-6).
//!
//! Kept the way notes are (MEM-7): by the repository's remote key, in the
//! workspace once there is one, each change queued for it
//! (`config/shared.rs`), and what the workspace sends replaces them
//! (`replace`). This Mac's copy is `lessons.json`, beside `config.json`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::shared::{diff, Records, Sent, LESSON};
use crate::error::{Error, Result};

/// LESN-8. Past it, Work on lessons is overdue, not the list.
pub const PER_REPO: usize = 100;
/// In characters (LESN-1).
pub const LESSON_MAX: usize = 500;
const EVIDENCE_MAX: usize = 120;
/// Open lessons from which Work on lessons is the panel's main action (LESN-5).
pub const ENOUGH: usize = 5;
const VERSION: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Lesson {
    pub id: String,
    /// The repository, as `git::remote_key` spells where it fetches from.
    pub repo: String,
    pub text: String,
    /// What it rests on: "PR #93, 4 review comments".
    #[serde(default)]
    pub evidence: String,
    /// Where it came from: "Claude Code in DT-21532 …", "reviews" or "you".
    #[serde(default)]
    pub source: String,
    /// Unix milliseconds.
    pub written_at: i64,
    /// The Lessons task working on it (LESN-7), by its id on the Mac that runs it.
    #[serde(default)]
    pub taken_by: Option<String>,
    #[serde(default)]
    pub taken_name: Option<String>,
}

/// A lesson about to be written.
#[derive(Clone, Debug, Default)]
pub struct New {
    pub repo: String,
    pub text: String,
    pub evidence: String,
    pub source: String,
}

fn clean_text(text: &str) -> Result<String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(Error::Other("a lesson needs some text".into()));
    }
    let n = text.chars().count();
    if n > LESSON_MAX {
        return Err(Error::Other(format!(
            "a lesson is at most {LESSON_MAX} characters and this one is {n}; say what went wrong \
             and what would prevent it"
        )));
    }
    Ok(text.to_string())
}

fn clean_evidence(evidence: &str) -> String {
    evidence.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(EVIDENCE_MAX).collect()
}

/// The same lesson, said again: so an agent asked twice does not add it twice.
fn same(a: &str, b: &str) -> bool {
    let words = |s: &str| s.split_whitespace().map(str::to_lowercase).collect::<Vec<_>>();
    words(a) == words(b)
}

#[derive(Clone, Default, Debug)]
struct Book {
    lessons: Vec<Lesson>,
    /// In a workspace: changes are queued in `outbox` for it.
    shared: bool,
    outbox: Vec<serde_json::Value>,
}

impl Book {
    fn add(&mut self, new: New, now: i64) -> Result<Lesson> {
        let text = clean_text(&new.text)?;
        if let Some(there) = self.lessons.iter().find(|l| l.repo == new.repo && same(&l.text, &text)) {
            return Ok(there.clone());
        }
        if self.lessons.iter().filter(|l| l.repo == new.repo).count() >= PER_REPO {
            return Err(Error::Other(format!(
                "this repository already has {PER_REPO} lessons; work on them before adding more"
            )));
        }
        let lesson = Lesson {
            id: uuid::Uuid::now_v7().to_string(),
            repo: new.repo,
            text,
            evidence: clean_evidence(&new.evidence),
            source: new.source,
            written_at: now,
            taken_by: None,
            taken_name: None,
        };
        self.lessons.push(lesson.clone());
        Ok(lesson)
    }

    fn find(&mut self, id: &str) -> Result<&mut Lesson> {
        self.lessons.iter_mut().find(|l| l.id == id).ok_or_else(|| Error::NotFound(format!("lesson {id}")))
    }

    fn edit(&mut self, id: &str, text: &str) -> Result<Lesson> {
        let text = clean_text(text)?;
        let lesson = self.find(id)?;
        lesson.text = text;
        Ok(lesson.clone())
    }

    fn delete(&mut self, id: &str) -> Result<Lesson> {
        let at = self.lessons.iter().position(|l| l.id == id).ok_or_else(|| Error::NotFound(format!("lesson {id}")))?;
        Ok(self.lessons.remove(at))
    }

    /// A repository's lessons, newest first.
    fn of(&self, repo: &str) -> Vec<Lesson> {
        let mut out: Vec<Lesson> = self.lessons.iter().filter(|l| l.repo == repo).cloned().collect();
        out.sort_by_key(|l| std::cmp::Reverse(l.written_at));
        out
    }

    /// LESN-7: the open lessons of `repo` are the task's now.
    fn take(&mut self, repo: &str, task: &str, name: &str) -> Vec<Lesson> {
        let mut taken = Vec::new();
        for l in self.lessons.iter_mut().filter(|l| l.repo == repo && l.taken_by.is_none()) {
            l.taken_by = Some(task.to_string());
            l.taken_name = Some(name.to_string());
            taken.push(l.clone());
        }
        taken.sort_by_key(|l| l.written_at);
        taken
    }

    /// The task's lessons: done (removed) when its pull request merged,
    /// open again when it went without one.
    fn end(&mut self, task: &str, merged: bool) -> usize {
        let before = self.lessons.len();
        if merged {
            self.lessons.retain(|l| l.taken_by.as_deref() != Some(task));
            return before - self.lessons.len();
        }
        let mut opened = 0;
        for l in self.lessons.iter_mut().filter(|l| l.taken_by.as_deref() == Some(task)) {
            l.taken_by = None;
            l.taken_name = None;
            opened += 1;
        }
        opened
    }

    fn to_json(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec_pretty(&serde_json::json!({
            "version": VERSION,
            "shared": self.shared,
            "outbox": self.outbox,
            "lessons": self.lessons,
        }))?)
    }

    /// The lessons as the workspace's records; not those of a repository
    /// with no `origin`, which stay on this Mac.
    fn records(&self) -> Records {
        let mut out = Records::new();
        if !self.shared {
            return out;
        }
        for l in self.lessons.iter().filter(|l| syncs(l)) {
            let serde_json::Value::Object(data) = serde_json::json!({
                "repo": l.repo,
                "text": l.text,
                "evidence": l.evidence,
                "source": l.source,
                "written_at": time(l.written_at),
                "taken_by": l.taken_by,
                "taken_name": l.taken_name,
            }) else {
                continue;
            };
            out.insert((LESSON, l.id.clone()), data);
        }
        out
    }

    fn parse(raw: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(raw).ok()?;
        let lessons =
            value.get("lessons")?.as_array()?.iter().filter_map(|l| serde_json::from_value(l.clone()).ok()).collect();
        let shared = value.get("shared").and_then(serde_json::Value::as_bool).unwrap_or(false);
        let outbox = value.get("outbox").and_then(serde_json::Value::as_array).cloned().unwrap_or_default();
        Some(Self { lessons, shared, outbox })
    }
}

pub struct Lessons {
    path: PathBuf,
    book: parking_lot::Mutex<Book>,
}

impl Lessons {
    /// The lessons in `dir`. A missing file is none; one that cannot be read
    /// is kept beside it, since the next write replaces it.
    pub fn load(dir: &Path) -> Self {
        let path = dir.join("lessons.json");
        let book = match std::fs::read_to_string(&path) {
            Ok(raw) => Book::parse(&raw).unwrap_or_else(|| {
                let kept = path.with_extension("json.unreadable");
                let _ = std::fs::copy(&path, &kept);
                eprintln!("lessons.json could not be read; starting empty, the old one is at {}", kept.display());
                Book::default()
            }),
            Err(_) => Book::default(),
        };
        Self { path, book: parking_lot::Mutex::new(book) }
    }

    pub fn of(&self, repo: &str) -> Vec<Lesson> {
        self.book.lock().of(repo)
    }

    /// The lessons a task works on (LESN-7).
    pub fn taken_by(&self, task: &str) -> Vec<Lesson> {
        self.book.lock().lessons.iter().filter(|l| l.taken_by.as_deref() == Some(task)).cloned().collect()
    }

    pub fn add(&self, new: New) -> Result<Lesson> {
        self.change(|book, now| book.add(new, now))
    }

    /// Several at once, as one write: what a proposal from reviews brings.
    /// One that cannot be kept is skipped; how many were added is returned.
    pub fn add_all(&self, news: Vec<New>) -> Result<usize> {
        self.change(|book, now| {
            let before = book.lessons.len();
            for new in news {
                let _ = book.add(new, now);
            }
            Ok(book.lessons.len() - before)
        })
    }

    pub fn edit(&self, id: &str, text: &str) -> Result<Lesson> {
        self.change(|book, _| book.edit(id, text))
    }

    pub fn delete(&self, id: &str) -> Result<Lesson> {
        self.change(|book, _| book.delete(id))
    }

    pub fn take(&self, repo: &str, task: &str, name: &str) -> Result<Vec<Lesson>> {
        self.change(|book, _| Ok(book.take(repo, task, name)))
    }

    /// Whether anything changed.
    pub fn end(&self, task: &str, merged: bool) -> Result<bool> {
        if self.taken_by(task).is_empty() {
            return Ok(false);
        }
        self.change(|book, _| Ok(book.end(task, merged) > 0))
    }

    /// Make a change and write the whole file under one lock; in a
    /// workspace, queue what changed for it. Blocking.
    fn change<T>(&self, f: impl FnOnce(&mut Book, i64) -> Result<T>) -> Result<T> {
        let mut book = self.book.lock();
        let before = book.records();
        let out = f(&mut book, code_villain_time::Timestamp::now().as_millisecond())?;
        let (ops, refused) = diff(&before, &book.records());
        let sent = Sent { queued: ops.len(), refused };
        book.outbox.extend(ops);
        crate::config::write_whole(&self.path, &book.to_json()?)?;
        drop(book);
        crate::workspace::wrote(sent);
        Ok(out)
    }

    /// Into the workspace, as notes go (PROF-12). Ids become uuids.
    pub fn share(&self) -> Result<()> {
        self.change(|book, _| {
            for l in book.lessons.iter_mut().filter(|l| uuid::Uuid::parse_str(&l.id).is_err()) {
                l.id = uuid::Uuid::now_v7().to_string();
            }
            book.shared = true;
            Ok(())
        })
    }

    pub fn unshare(&self) -> Result<()> {
        let mut book = self.book.lock();
        book.shared = false;
        book.outbox.clear();
        crate::config::write_whole(&self.path, &book.to_json()?)
    }

    pub fn read_writes(&self) -> Result<Vec<crate::workspace::outbox::Write>> {
        let mut book = self.book.lock();
        let mut next = book.clone();
        if crate::workspace::outbox::identify(&mut next.outbox) {
            crate::config::write_whole(&self.path, &next.to_json()?)?;
            *book = next;
        }
        crate::workspace::outbox::writes(&book.outbox)
    }

    pub fn ack_writes(&self, ids: &[String]) -> Result<()> {
        let mut book = self.book.lock();
        let mut next = book.clone();
        if crate::workspace::outbox::acknowledge(&mut next.outbox, ids) {
            crate::config::write_whole(&self.path, &next.to_json()?)?;
            *book = next;
        }
        Ok(())
    }

    /// The workspace's lessons, in place of these. `None` while changes made
    /// here are still on their way; otherwise whether anything changed.
    pub fn replace(&self, lessons: Vec<Lesson>) -> Result<Option<bool>> {
        let mut book = self.book.lock();
        if !book.shared || !book.outbox.is_empty() {
            return Ok(None);
        }
        let mut next: Vec<Lesson> = book.lessons.iter().filter(|l| !syncs(l)).cloned().collect();
        next.extend(lessons);
        let same = next.len() == book.lessons.len() && next.iter().all(|l| book.lessons.contains(l));
        if same {
            return Ok(Some(false));
        }
        book.lessons = next;
        crate::config::write_whole(&self.path, &book.to_json()?)?;
        Ok(Some(true))
    }
}

/// Not one kept by a clone's path: like the repository, it stays here.
fn syncs(lesson: &Lesson) -> bool {
    !lesson.repo.starts_with('/')
}

fn time(ms: i64) -> Option<String> {
    code_villain_time::Timestamp::from_millisecond(ms).ok().map(|t| t.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
}

/// Say the lessons changed, so an open Repos view reads them again.
pub fn changed(app: &tauri::AppHandle) {
    use tauri::Emitter;
    let _ = app.emit("lessons:changed", ());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new(repo: &str, text: &str) -> New {
        New { repo: repo.into(), text: text.into(), ..Default::default() }
    }

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vl-lessons-{}", uuid::Uuid::new_v4()));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn the_same_lesson_said_twice_is_kept_once() {
        let mut book = Book::default();
        let a = book.add(new("r", "Check git diff after a bulk replace."), 1).expect("added");
        let b = book.add(new("r", "check git diff  after a bulk replace."), 2).expect("added");
        assert_eq!(a.id, b.id);
        assert_eq!(book.of("r").len(), 1);
        assert!(book.add(new("other", "Check git diff after a bulk replace."), 3).is_ok());
    }

    #[test]
    fn a_repository_past_its_cap_is_told_to_work_on_its_lessons() {
        let mut book = Book::default();
        for i in 0..PER_REPO {
            book.add(new("r", &format!("lesson {i}")), i as i64).expect("under the cap");
        }
        assert!(book.add(new("r", "one more"), 999).is_err_and(|e| e.to_string().contains("work on them")));
    }

    #[test]
    fn a_task_takes_the_open_lessons_and_a_merge_ends_them() {
        let mut book = Book::default();
        book.add(new("r", "first"), 1).expect("added");
        book.add(new("r", "second"), 2).expect("added");
        let taken = book.take("r", "task-1", "Lessons for r");
        assert_eq!(taken.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["first", "second"]);
        book.add(new("r", "while it runs"), 3).expect("added");
        assert!(book.take("r", "task-2", "again").len() == 1, "only the new one is left to take");

        assert_eq!(book.end("task-1", true), 2);
        assert_eq!(book.of("r").iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["while it runs"]);
    }

    #[test]
    fn a_task_removed_without_a_merge_gives_its_lessons_back() {
        let mut book = Book::default();
        book.add(new("r", "first"), 1).expect("added");
        book.take("r", "task-1", "Lessons for r");
        assert_eq!(book.end("task-1", false), 1);
        let back = &book.of("r")[0];
        assert_eq!((back.taken_by.as_deref(), back.taken_name.as_deref()), (None, None));
    }

    #[test]
    fn lessons_come_back_after_a_restart() {
        let dir = temp_dir();
        let lessons = Lessons::load(&dir);
        let kept =
            lessons.add(New { evidence: "PR #93,   R7".into(), ..new("github.com/acme/api", "t") }).expect("added");
        assert_eq!(kept.evidence, "PR #93, R7");
        let gone = lessons.add(new("github.com/acme/api", "gone")).expect("added");
        lessons.delete(&gone.id).expect("deleted");
        assert_eq!(Lessons::load(&dir).of("github.com/acme/api"), vec![kept]);
    }
}
