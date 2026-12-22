//! What the window shows, and the actions that change it.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::Result;
use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use wingsuit_core::agent::{self, Event as AgentEvent, Task as AgentTask};
use wingsuit_core::apps::{self, App};
use wingsuit_core::download::{self, Package};
use wingsuit_core::engine::{self, Engine};
use wingsuit_core::llm::{self, FoundModel};
use wingsuit_core::memory::{Conversation, Entry, Memory, Settings, Step, data_dir};
use wingsuit_core::windows_pc::{Takeover, WindowsPc, foreground_app, installed_apps};

use crate::voice::{Heard, Voice};

const HEALTH_EVERY: Duration = Duration::from_secs(5);
const HABIT_EVERY: Duration = Duration::from_secs(15);
const SHELL_APPS: &[&str] = &["LockApp", "explorer", "SearchHost", "ShellExperienceHost", "StartMenuExperienceHost", "TextInputHost"];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View { Chat, Memory, Settings }

#[derive(Clone, PartialEq, Eq)]
pub struct LiveStep { pub label: String, pub ok: Option<bool> }

/// The task in progress.
#[derive(Clone)]
pub struct Live {
    pub text: String,
    pub steps: Vec<LiveStep>,
    cancel: CancellationToken,
    steer: mpsc::UnboundedSender<String>,
    takeover: Arc<Takeover>,
    /// Wingsuit has used the mouse or keyboard in this task.
    pub uses_hands: bool,
}

pub struct Question { pub question: String, pub detail: String, answer: oneshot::Sender<bool> }

/// Everything that is not drawn.
pub struct Services {
    pub memory: Arc<Memory>,
    pub voice: Voice,
    pc: Arc<WindowsPc>,
    apps: Arc<Mutex<Vec<App>>>,
    engine: Mutex<Option<Engine>>,
}

impl Services {
    pub fn start() -> Result<Self> {
        let dir: PathBuf = data_dir()?;
        let apps = Arc::new(Mutex::new(Vec::new()));
        let found = apps.clone();
        std::thread::spawn(move || match installed_apps() {
            Ok(list) => *found.lock().unwrap_or_else(PoisonError::into_inner) = list,
            Err(error) => eprintln!("{error:#}"),
        });
        Ok(Self {
            memory: Arc::new(Memory::open(&dir)?),
            voice: Voice::start(dir.join("voice"))?,
            pc: Arc::new(WindowsPc::start(apps.clone())?),
            apps,
            engine: Mutex::new(None),
        })
    }

    fn apps(&self) -> Vec<App> {
        self.apps.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

#[derive(Clone, Copy)]
pub struct Ui {
    services: Signal<Arc<Services>>,
    pub view: Signal<View>,
    pub settings: Signal<Settings>,
    pub conversations: Signal<Vec<Conversation>>,
    pub current: Signal<Option<i64>>,
    pub entries: Signal<Vec<Entry>>,
    pub live: Signal<Option<Live>>,
    pub question: Signal<Option<Question>>,
    pub listening: Signal<Option<Arc<AtomicBool>>>,
    pub level: Signal<f32>,
    pub online: Signal<bool>,
    pub notice: Signal<Option<String>>,
    pub habits: Signal<Vec<String>>,
    pub download: Signal<Option<f32>>,
    /// Raised when memory lists change, so views reload.
    pub revision: Signal<u32>,
}

impl Ui {
    pub fn new(services: Arc<Services>) -> Self {
        let settings = services.memory.settings().unwrap_or_default();
        let conversations = services.memory.conversations().unwrap_or_default();
        Self {
            services: shared(services), view: shared(View::Chat), settings: shared(settings),
            conversations: shared(conversations), current: shared(None), entries: shared(vec![]), live: shared(None),
            question: shared(None), listening: shared(None), level: shared(0.0), online: shared(false),
            notice: shared(None), habits: shared(vec![]), download: shared(None), revision: shared(0),
        }
    }

    pub fn services(&self) -> Arc<Services> {
        self.services.read().clone()
    }

    /// Show a failure instead of hiding it.
    pub fn check<T>(mut self, result: Result<T>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(error) => { self.notice.set(Some(format!("{error:#}"))); None }
        }
    }

    pub fn update_settings(mut self, change: impl FnOnce(&mut Settings)) {
        let mut next = self.settings.peek().clone();
        change(&mut next);
        self.check(self.services().memory.save_settings(&next));
        self.settings.set(next);
    }

    pub fn touch_memory(mut self) {
        self.revision += 1;
    }

    // Conversations

    pub fn new_chat(mut self) {
        if self.live.peek().is_none() {
            self.current.set(None);
            self.entries.set(vec![]);
            self.view.set(View::Chat);
        }
    }

    pub fn open_chat(mut self, id: i64) {
        if self.live.peek().is_some() { return; }
        if let Some(entries) = self.check(self.services().memory.entries(id)) {
            self.entries.set(entries);
            self.current.set(Some(id));
            self.view.set(View::Chat);
        }
    }

    pub fn delete_chat(mut self, id: i64) {
        self.check(self.services().memory.delete_conversation(id));
        self.reload_chats();
        if *self.current.peek() == Some(id) {
            self.current.set(None);
            self.entries.set(vec![]);
        }
    }

    fn reload_chats(mut self) {
        if let Some(list) = self.check(self.services().memory.conversations()) {
            self.conversations.set(list);
        }
    }

    fn record(mut self, entry: Entry) {
        let memory = self.services().memory.clone();
        let current = *self.current.peek();
        let id = match current {
            Some(id) => Some(id),
            None => self.check(memory.start_conversation(&entry.text)),
        };
        if let Some(id) = id {
            self.check(memory.add_entry(id, &entry));
            self.current.set(Some(id));
        }
        self.entries.write().push(entry);
        self.reload_chats();
    }

    // Tasks

    pub fn send(mut self, text: String) {
        let text = text.trim().to_owned();
        if text.is_empty() { return; }
        self.view.set(View::Chat);
        self.notice.set(None);
        self.services().voice.hush();
        // Mid-task, new words steer the task instead of starting another.
        let running = self.live.peek().clone();
        if let Some(live) = running {
            if is_stop(&text) { live.cancel.cancel(); return; }
            let _ = live.steer.send(text.clone());
            self.record(Entry { from_user: true, text, steps: vec![] });
            return;
        }
        if self.check(engine::free_memory().and_then(engine::has_room_to_think)).is_none() { return; }
        let history = self.entries.peek().clone();
        self.record(Entry { from_user: true, text: text.clone(), steps: vec![] });

        let services = self.services();
        let cancel = CancellationToken::new();
        let (steer, steering) = mpsc::unbounded_channel();
        let (events, inbox) = mpsc::unbounded_channel();
        let Some(takeover) = self.check(Takeover::watch(cancel.clone())) else { return };
        let task = AgentTask {
            request: text, history, settings: self.settings.peek().clone(), apps: services.apps(), cancel: cancel.clone(), steering, events,
        };
        self.live.set(Some(Live { text: String::new(), steps: vec![], cancel, steer, takeover: Arc::new(takeover), uses_hands: false }));
        tokio::spawn(agent::run(task, services.pc.clone(), services.memory.clone()));
        spawn_forever(self.follow(inbox));
    }

    async fn follow(mut self, mut inbox: mpsc::UnboundedReceiver<AgentEvent>) {
        let mut outcome = String::from("I stopped unexpectedly.");
        while let Some(event) = inbox.recv().await {
            match event {
                AgentEvent::Text(more) => self.edit_live(|live| live.text.push_str(&more)),
                AgentEvent::StepStarted { label, uses_hands } => self.edit_live(|live| {
                    live.uses_hands |= uses_hands;
                    if live.uses_hands { live.takeover.mouse_counts(); }
                    live.text.clear();
                    live.steps.push(LiveStep { label, ok: None });
                }),
                AgentEvent::StepFinished { ok } => {
                    self.question.set(None);
                    self.edit_live(|live| if let Some(step) = live.steps.last_mut() { step.ok = Some(ok) });
                }
                AgentEvent::Confirm { question, detail, answer } => {
                    self.edit_live(|live| live.takeover.mouse_is_free());
                    if self.settings.peek().speak_replies { self.services().voice.say(&question); }
                    self.question.set(Some(Question { question, detail, answer }));
                }
                AgentEvent::Done { text } => { outcome = text; break; }
                AgentEvent::Stopped => { outcome = "Stopped.".into(); break; }
                AgentEvent::Failed(problem) => { outcome = problem; break; }
            }
        }
        self.question.set(None);
        let steps = self.live.write().take().map(|l| l.steps).unwrap_or_default();
        let steps = steps.into_iter().map(|s| Step { label: s.label, ok: s.ok.unwrap_or(false) }).collect();
        if self.settings.peek().speak_replies { self.services().voice.say(&outcome); }
        self.record(agent::entry_for(outcome, steps));
        self.touch_memory();
    }

    fn edit_live(mut self, change: impl FnOnce(&mut Live)) {
        if let Some(live) = self.live.write().as_mut() { change(live); }
    }

    pub fn stop(self) {
        self.services().voice.hush();
        if let Some(live) = self.live.peek().as_ref() { live.cancel.cancel(); }
    }

    pub fn answer(mut self, yes: bool) {
        self.services().voice.hush();
        if let Some(live) = self.live.peek().as_ref().filter(|live| live.uses_hands) { live.takeover.mouse_counts(); }
        let asked = self.question.write().take();
        if let Some(asked) = asked { let _ = asked.answer.send(yes); }
    }

    // Voice

    pub fn toggle_listening(mut self) {
        let current = self.listening.peek().clone();
        if let Some(stop) = current {
            stop.store(true, Ordering::Relaxed);
            return;
        }
        let (stop, mut inbox) = self.services().voice.listen();
        self.listening.set(Some(stop));
        spawn_forever(async move {
            while let Some(heard) = inbox.recv().await {
                match heard {
                    Heard::Level(level) => self.level.set(level),
                    Heard::Words(words) => self.heard(words),
                    Heard::Failed(problem) => self.notice.set(Some(problem)),
                    Heard::Nothing => {}
                }
            }
            self.level.set(0.0);
            self.listening.set(None);
        });
    }

    fn heard(self, words: String) {
        // Only an unmistakable yes counts, and only as the whole reply.
        let is_asking = self.question.peek().is_some();
        match (is_asking, spoken_answer(&words)) {
            (true, Some(yes)) => self.answer(yes),
            (true, None) => self.answer(false),
            (false, _) => self.send(words),
        }
    }

    pub fn install(mut self, packages: &'static [Package]) {
        if self.download.peek().is_some() { return; }
        self.download.set(Some(0.0));
        let dir = self.services().voice.dir().to_owned();
        spawn_forever(async move {
            let total: u64 = packages.iter().map(|p| p.bytes).sum();
            let mut finished = 0;
            for package in packages {
                let result = download::install(*package, &dir, |bytes| {
                    let portion = (finished + bytes) as f32 / total as f32;
                    // Redraw per percent, not per network packet.
                    if self.download.peek().is_none_or(|shown| portion - shown > 0.01) { self.download.set(Some(portion)); }
                }).await;
                if self.check(result).is_none() { break; }
                finished += package.bytes;
            }
            self.download.set(None);
            self.touch_memory();
        });
    }

    // Model

    pub fn use_model(self, found: FoundModel) {
        self.update_settings(|s| { s.base_url = found.base_url; s.model = found.model; });
    }

    pub fn start_engine(mut self) {
        let path = PathBuf::from(self.settings.peek().engine_path.trim_matches('"'));
        if let Some(engine) = self.check(Engine::start(&path)) {
            *self.services().engine.lock().unwrap_or_else(PoisonError::into_inner) = Some(engine);
            self.notice.set(Some("Your model is starting. This can take a minute.".into()));
        }
    }

    pub fn stop_engine(self) {
        *self.services().engine.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    pub fn engine_is_ours(&self) -> bool {
        self.services().engine.lock().unwrap_or_else(PoisonError::into_inner).is_some()
    }

    /// Runs for as long as the window is open.
    pub async fn watch_health(mut self) {
        loop {
            let ran_low = self.services().engine.lock().unwrap_or_else(PoisonError::into_inner).as_ref().is_some_and(Engine::ran_out_of_memory);
            if ran_low {
                self.stop_engine();
                self.notice.set(Some("I stopped your model because the PC was running out of memory. Close some apps before starting it again.".into()));
            }
            let base_url = self.settings.peek().base_url.clone();
            let is_online = !base_url.is_empty() && !llm::models_at(&base_url).await.is_empty();
            if *self.online.peek() != is_online { self.online.set(is_online); }
            tokio::time::sleep(HEALTH_EVERY).await;
        }
    }

    pub async fn watch_habits(mut self) {
        loop {
            if self.settings.peek().learn_habits {
                let services = self.services();
                let now = chrono::Local::now();
                if let Some(app) = foreground_app().filter(|a| !SHELL_APPS.contains(&a.as_str())) {
                    self.check(services.memory.record_activity(&app, HABIT_EVERY.as_secs() as i64, now));
                }
                let installed = services.apps();
                let habits: Vec<String> = services.memory.habits_at(now).unwrap_or_default().iter()
                    .filter_map(|name| apps::find(&installed, name)).map(|a| a.name.clone()).collect();
                if *self.habits.peek() != habits { self.habits.set(habits); }
            } else if !self.habits.peek().is_empty() {
                self.habits.set(vec![]);
            }
            tokio::time::sleep(HABIT_EVERY).await;
        }
    }
}

/// Tasks outlive the view that started them, so their state lives at the root.
fn shared<T: 'static>(value: T) -> Signal<T> {
    Signal::new_in_scope(value, ScopeId::ROOT)
}

fn is_stop(text: &str) -> bool {
    matches!(apps::normalize(text).as_str(), "stop" | "cancel" | "stop it" | "never mind" | "nevermind" | "wait stop" | "stop stop")
}

fn spoken_answer(words: &str) -> Option<bool> {
    match apps::normalize(words).as_str() {
        "yes" | "yeah" | "yep" | "yes please" | "do it" | "go ahead" | "yes do it" | "yes go ahead" => Some(true),
        "no" | "nope" | "no thanks" | "don t" | "stop" | "cancel" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_clear_yes_approves() {
        assert_eq!(spoken_answer("Yes."), Some(true));
        assert_eq!(spoken_answer("Go ahead!"), Some(true));
        assert_eq!(spoken_answer("No."), Some(false));
        assert_eq!(spoken_answer("yes but change the name first"), None);
        assert_eq!(spoken_answer("yesterday"), None);
    }

    #[test]
    fn stop_means_stop_only_on_its_own() {
        assert!(is_stop("Stop!"));
        assert!(!is_stop("stop the music when it ends"));
    }
}
