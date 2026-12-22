//! Everything Wingsuit remembers, in one SQLite file the user can delete.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use anyhow::{Context, Result};
use chrono::{DateTime, Datelike, Local, Timelike};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::action::Action;
use crate::apps::normalize;

const MAX_FACTS: i64 = 200;
const HABIT_MIN_DAYS: i64 = 3;
const HABIT_MIN_SECONDS: i64 = 60;
const ACTIVITY_KEEP_DAYS: i64 = 60;
const ROUTINE_MATCH: f32 = 0.6;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub onboarded: bool,
    pub base_url: String,
    pub model: String,
    pub effort: String,
    /// Program or .bat that starts the user's model server, if any.
    pub engine_path: String,
    pub speak_replies: bool,
    /// Off until the user turns it on.
    pub learn_habits: bool,
    pub name: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            onboarded: false, base_url: String::new(), model: String::new(), effort: "low".into(),
            engine_path: String::new(), speak_replies: true, learn_habits: false, name: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversation {
    pub id: i64,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub from_user: bool,
    pub text: String,
    /// Labels of what was done, for the activity trail.
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub label: String,
    pub ok: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fact {
    pub id: i64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Routine {
    pub id: i64,
    pub request: String,
    pub actions: Vec<Action>,
    pub uses: i64,
}

pub struct Memory {
    db: Mutex<Connection>,
}

/// `%APPDATA%\Wingsuit`, or `WINGSUIT_DATA_DIR` when set.
pub fn data_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("WINGSUIT_DATA_DIR") {
        return Ok(PathBuf::from(dir));
    }
    Ok(dirs::data_dir().context("Could not find your app data folder.")?.join("Wingsuit"))
}

impl Memory {
    pub fn open(dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(dir).with_context(|| format!("Could not create {}", dir.display()))?;
        Self::setup(Connection::open(dir.join("memory.db"))?)
    }

    pub fn in_memory() -> Result<Self> {
        Self::setup(Connection::open_in_memory()?)
    }

    fn setup(db: Connection) -> Result<Self> {
        db.execute_batch(
            "PRAGMA foreign_keys = ON; PRAGMA secure_delete = ON;
             CREATE TABLE IF NOT EXISTS settings (id INTEGER PRIMARY KEY CHECK (id = 1), json TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS conversations (id INTEGER PRIMARY KEY, title TEXT NOT NULL, updated INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS entries (id INTEGER PRIMARY KEY, json TEXT NOT NULL,
                conversation INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE);
             CREATE INDEX IF NOT EXISTS entries_by_conversation ON entries(conversation);
             CREATE TABLE IF NOT EXISTS facts (id INTEGER PRIMARY KEY, text TEXT NOT NULL UNIQUE COLLATE NOCASE);
             CREATE TABLE IF NOT EXISTS routines (id INTEGER PRIMARY KEY, key TEXT NOT NULL UNIQUE, request TEXT NOT NULL,
                actions TEXT NOT NULL, uses INTEGER NOT NULL DEFAULT 1);
             CREATE TABLE IF NOT EXISTS activity (app TEXT NOT NULL, day INTEGER NOT NULL, hour INTEGER NOT NULL,
                seconds INTEGER NOT NULL, PRIMARY KEY (app, day, hour));",
        )?;
        Ok(Self { db: Mutex::new(db) })
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn settings(&self) -> Result<Settings> {
        let json: Option<String> = self.db().query_row("SELECT json FROM settings", [], |r| r.get(0)).optional()?;
        json.map_or_else(|| Ok(Settings::default()), |j| Ok(serde_json::from_str(&j)?))
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        self.db().execute("INSERT OR REPLACE INTO settings (id, json) VALUES (1, ?1)", [serde_json::to_string(settings)?])?;
        Ok(())
    }

    // Conversations

    pub fn conversations(&self) -> Result<Vec<Conversation>> {
        let db = self.db();
        let mut query = db.prepare("SELECT id, title FROM conversations ORDER BY updated DESC, id DESC LIMIT 200")?;
        let rows = query.query_map([], |r| Ok(Conversation { id: r.get(0)?, title: r.get(1)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn start_conversation(&self, first_message: &str) -> Result<i64> {
        let db = self.db();
        db.execute("INSERT INTO conversations (title, updated) VALUES (?1, ?2)",
            params![crate::action::clip(first_message, 42), Local::now().timestamp()])?;
        Ok(db.last_insert_rowid())
    }

    pub fn add_entry(&self, conversation: i64, entry: &Entry) -> Result<()> {
        let db = self.db();
        db.execute("INSERT INTO entries (conversation, json) VALUES (?1, ?2)", params![conversation, serde_json::to_string(entry)?])?;
        db.execute("UPDATE conversations SET updated = ?2 WHERE id = ?1", params![conversation, Local::now().timestamp()])?;
        Ok(())
    }

    pub fn entries(&self, conversation: i64) -> Result<Vec<Entry>> {
        let db = self.db();
        let mut query = db.prepare("SELECT json FROM entries WHERE conversation = ?1 ORDER BY id")?;
        let rows = query.query_map([conversation], |r| r.get::<_, String>(0))?;
        rows.map(|json| Ok(serde_json::from_str(&json?)?)).collect()
    }

    pub fn delete_conversation(&self, id: i64) -> Result<()> {
        self.db().execute("DELETE FROM conversations WHERE id = ?1", [id])?;
        Ok(())
    }

    // Facts

    pub fn facts(&self) -> Result<Vec<Fact>> {
        let db = self.db();
        let mut query = db.prepare("SELECT id, text FROM facts ORDER BY id DESC")?;
        let rows = query.query_map([], |r| Ok(Fact { id: r.get(0)?, text: r.get(1)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn remember(&self, text: &str) -> Result<()> {
        let text = crate::action::clip(text, 240);
        anyhow::ensure!(!text.is_empty(), "there was nothing to remember");
        let db = self.db();
        db.execute("INSERT OR IGNORE INTO facts (text) VALUES (?1)", [text])?;
        db.execute("DELETE FROM facts WHERE id NOT IN (SELECT id FROM facts ORDER BY id DESC LIMIT ?1)", [MAX_FACTS])?;
        Ok(())
    }

    pub fn forget_fact(&self, id: i64) -> Result<()> {
        self.db().execute("DELETE FROM facts WHERE id = ?1", [id])?;
        Ok(())
    }

    // Routines: requests that worked, so the next one is faster.

    pub fn learn_routine(&self, request: &str, actions: &[Action]) -> Result<()> {
        // Typed text and file contents can be private, and are rarely right twice.
        // A look at the screen takes their place, so the request still needs thinking.
        let kept: Vec<Action> = actions.iter().filter_map(|action| match action {
            Action::ReadScreen | Action::Wait { .. } => None,
            Action::TypeText { .. } | Action::WriteFile { .. } | Action::Remember { .. } => Some(Action::ReadScreen),
            other => Some(other.clone()),
        }).collect();
        let key = normalize(request);
        if kept.iter().all(|a| *a == Action::ReadScreen) || key.is_empty() {
            return Ok(());
        }
        self.db().execute(
            "INSERT INTO routines (key, request, actions) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET actions = excluded.actions, uses = uses + 1",
            params![key, crate::action::clip(request, 160), serde_json::to_string(&kept)?],
        )?;
        Ok(())
    }

    pub fn routines(&self) -> Result<Vec<Routine>> {
        let db = self.db();
        let mut query = db.prepare("SELECT id, request, actions, uses FROM routines ORDER BY uses DESC, id DESC LIMIT 200")?;
        let rows = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, String>(2)?, r.get(3)?)))?;
        rows.map(|row| {
            let (id, request, actions, uses) = row?;
            Ok(Routine { id, request, actions: serde_json::from_str(&actions)?, uses })
        }).collect()
    }

    pub fn forget_routine(&self, id: i64) -> Result<()> {
        self.db().execute("DELETE FROM routines WHERE id = ?1", [id])?;
        Ok(())
    }

    /// The exact same request, when all it ever did was open things.
    pub fn shortcut(&self, request: &str) -> Result<Option<Vec<Action>>> {
        let key = normalize(request);
        let found = self.routines()?.into_iter().find(|r| normalize(&r.request) == key);
        Ok(found.map(|r| r.actions).filter(|a| a.iter().all(Action::is_plain_open)))
    }

    /// The closest past request, as a hint for the model.
    pub fn similar_routine(&self, request: &str) -> Result<Option<Routine>> {
        let best = self.routines()?.into_iter()
            .map(|r| (overlap(&r.request, request), r))
            .filter(|(score, _)| *score >= ROUTINE_MATCH)
            .max_by(|a, b| a.0.total_cmp(&b.0));
        Ok(best.map(|(_, routine)| routine))
    }

    // Habits: which app was in front, by hour. Never window titles or content.

    pub fn record_activity(&self, app: &str, seconds: i64, at: DateTime<Local>) -> Result<()> {
        let day = i64::from(at.num_days_from_ce());
        let db = self.db();
        db.execute(
            "INSERT INTO activity (app, day, hour, seconds) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(app, day, hour) DO UPDATE SET seconds = seconds + excluded.seconds",
            params![app, day, at.hour(), seconds],
        )?;
        db.execute("DELETE FROM activity WHERE day < ?1", [day - ACTIVITY_KEEP_DAYS])?;
        Ok(())
    }

    /// Apps used around this hour on at least three different days.
    pub fn habits_at(&self, at: DateTime<Local>) -> Result<Vec<String>> {
        let hour = i64::from(at.hour());
        let db = self.db();
        let mut query = db.prepare(
            "SELECT app FROM activity WHERE hour IN (?1, ?2, ?3) AND seconds >= ?4
             GROUP BY app HAVING COUNT(DISTINCT day) >= ?5 ORDER BY SUM(seconds) DESC LIMIT 3",
        )?;
        let rows = query.query_map(params![hour, (hour + 23) % 24, (hour + 1) % 24, HABIT_MIN_SECONDS, HABIT_MIN_DAYS], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn clear_habits(&self) -> Result<()> {
        self.db().execute("DELETE FROM activity", [])?;
        Ok(())
    }

    /// Erase what was learned, keeping settings and conversations.
    pub fn forget_everything(&self) -> Result<()> {
        self.db().execute_batch("DELETE FROM facts; DELETE FROM routines; DELETE FROM activity; VACUUM;")?;
        Ok(())
    }
}

/// Share of words two requests have in common (Jaccard).
fn overlap(a: &str, b: &str) -> f32 {
    let words = |s: &str| normalize(s).split(' ').map(str::to_owned).collect::<std::collections::HashSet<_>>();
    let (a, b) = (words(a), words(b));
    let union = a.union(&b).count();
    if union == 0 { 0.0 } else { a.intersection(&b).count() as f32 / union as f32 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone};

    fn open(name: &str) -> Action {
        Action::OpenApp { name: name.into() }
    }

    #[test]
    fn settings_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let saved = Settings { onboarded: true, model: "inkling".into(), ..Settings::default() };
        Memory::open(dir.path()).unwrap().save_settings(&saved).unwrap();
        assert_eq!(Memory::open(dir.path()).unwrap().settings().unwrap(), saved);
    }

    #[test]
    fn habit_learning_is_off_by_default() {
        assert!(!Memory::in_memory().unwrap().settings().unwrap().learn_habits);
    }

    #[test]
    fn deleting_a_conversation_deletes_its_messages() {
        let memory = Memory::in_memory().unwrap();
        let id = memory.start_conversation("hello there").unwrap();
        memory.add_entry(id, &Entry { from_user: true, text: "hello there".into(), steps: vec![] }).unwrap();
        assert_eq!(memory.entries(id).unwrap().len(), 1);
        memory.delete_conversation(id).unwrap();
        assert!(memory.entries(id).unwrap().is_empty());
        assert!(memory.conversations().unwrap().is_empty());
    }

    #[test]
    fn facts_are_not_duplicated() {
        let memory = Memory::in_memory().unwrap();
        memory.remember("Likes dark mode").unwrap();
        memory.remember("likes dark mode").unwrap();
        assert_eq!(memory.facts().unwrap().len(), 1);
        assert!(memory.remember("  ").is_err());
    }

    #[test]
    fn a_repeated_open_request_becomes_a_shortcut() {
        let memory = Memory::in_memory().unwrap();
        memory.learn_routine("Start my work setup", &[open("Slack"), Action::ReadScreen, open("Notepad")]).unwrap();
        assert_eq!(memory.shortcut("start my work setup!").unwrap(), Some(vec![open("Slack"), open("Notepad")]));
        assert_eq!(memory.shortcut("start my game setup").unwrap(), None);
    }

    #[test]
    fn anything_beyond_opening_is_a_hint_not_a_shortcut() {
        let memory = Memory::in_memory().unwrap();
        let actions = [open("Notepad"), Action::PressKeys { keys: "ctrl+s".into() }];
        memory.learn_routine("save my notes file", &actions).unwrap();
        assert_eq!(memory.shortcut("save my notes file").unwrap(), None);
        assert_eq!(memory.similar_routine("save my notes file please").unwrap().unwrap().actions, actions);
        assert_eq!(memory.similar_routine("play some jazz").unwrap(), None);
    }

    #[test]
    fn typed_text_is_never_stored_in_a_routine() {
        let memory = Memory::in_memory().unwrap();
        let typed = Action::TypeText { text: "private".into(), id: None, submit: false };
        memory.learn_routine("write a note", &[open("Notepad"), typed]).unwrap();
        assert_eq!(memory.routines().unwrap()[0].actions, [open("Notepad"), Action::ReadScreen]);
        // Opening Notepad alone would not have written the note.
        assert_eq!(memory.shortcut("write a note").unwrap(), None);
    }

    #[test]
    fn a_habit_needs_three_days_at_the_same_time() {
        let memory = Memory::in_memory().unwrap();
        let morning = Local.with_ymd_and_hms(2026, 12, 1, 9, 0, 0).unwrap();
        for day in 0..2 {
            memory.record_activity("Slack", 600, morning + Duration::days(day)).unwrap();
        }
        assert!(memory.habits_at(morning).unwrap().is_empty());
        memory.record_activity("Slack", 600, morning + Duration::days(2)).unwrap();
        assert_eq!(memory.habits_at(morning).unwrap(), ["Slack"]);
        assert!(memory.habits_at(morning + Duration::hours(6)).unwrap().is_empty());
    }

    #[test]
    fn forgetting_everything_keeps_settings() {
        let memory = Memory::in_memory().unwrap();
        memory.save_settings(&Settings { onboarded: true, ..Settings::default() }).unwrap();
        memory.remember("a").unwrap();
        memory.learn_routine("open x", &[open("x")]).unwrap();
        memory.forget_everything().unwrap();
        assert!(memory.facts().unwrap().is_empty() && memory.routines().unwrap().is_empty());
        assert!(memory.settings().unwrap().onboarded);
    }
}
