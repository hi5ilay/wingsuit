//! Drives Windows through UI Automation, falling back to real input.
//!
//! Most clicks go straight to the control, so the user's mouse stays theirs.

mod input;
mod screen;
mod system;
mod takeover;

use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use tokio::sync::{mpsc, oneshot};

use crate::action::{Action, ClickKind, ScrollDirection, clip};
use crate::apps::{self, App};
use crate::computer::{Computer, Pending};
use crate::safety::Target;
use screen::Screen;

pub use system::{foreground_app, installed_apps};
pub use takeover::Takeover;

const DEFAULT_SCROLL: u32 = 5;
const MAX_SCROLL: u32 = 30;
const MAX_WAIT_SECONDS: u32 = 10;
const SETTLE: Duration = Duration::from_millis(350);
const APP_START_LIMIT: Duration = Duration::from_secs(10);
const APP_START_INTERVAL: Duration = Duration::from_millis(150);
const BRING_FORWARD_AFTER: Duration = Duration::from_secs(2);
/// A broken app can flash a window and vanish.
const APP_STAYS_OPEN: Duration = Duration::from_millis(500);

enum Job {
    Perform(Action, oneshot::Sender<Result<String>>),
    Target(Action, oneshot::Sender<Target>),
}

/// A handle to the one thread that owns the Windows automation objects.
pub struct WindowsPc {
    jobs: mpsc::UnboundedSender<Job>,
}

impl WindowsPc {
    pub fn start(installed: Arc<Mutex<Vec<App>>>) -> Result<Self> {
        let (jobs, mut inbox) = mpsc::unbounded_channel();
        let (ready, started) = std::sync::mpsc::channel();
        thread::Builder::new().name("wingsuit-pc".into()).spawn(move || {
            let mut worker = match Screen::new() {
                Ok(screen) => Worker { screen, installed },
                Err(error) => { let _ = ready.send(Err(error)); return; }
            };
            let _ = ready.send(Ok(()));
            while let Some(job) = inbox.blocking_recv() {
                // A send fails only when the task was stopped, so nobody is waiting.
                match job {
                    Job::Perform(action, reply) if reply.is_closed() => drop(action),
                    Job::Perform(action, reply) => {
                        let result = worker.perform(action, &|| !reply.is_closed());
                        let _ = reply.send(result);
                    }
                    Job::Target(action, reply) => { let _ = reply.send(worker.screen.target(&action)); }
                }
            }
        })?;
        started.recv().context("The automation thread stopped early.")??;
        Ok(Self { jobs })
    }
}

impl Computer for WindowsPc {
    fn perform(&self, action: Action) -> Pending<'_, Result<String>> {
        Box::pin(async move {
            match action {
                // These need no automation thread, and can take a while.
                Action::Wait { seconds } => {
                    tokio::time::sleep(Duration::from_secs(u64::from(seconds.min(MAX_WAIT_SECONDS)))).await;
                    self.on_thread(Action::ReadScreen).await
                }
                Action::RunCommand { command } => system::run_command(&command).await,
                Action::FindFiles { query } => tokio::task::spawn_blocking(move || system::find_files(&query)).await?,
                other => self.on_thread(other).await,
            }
        })
    }

    fn target(&self, action: &Action) -> Pending<'_, Target> {
        let action = action.clone();
        Box::pin(async move {
            let (reply, answer) = oneshot::channel();
            if self.jobs.send(Job::Target(action, reply)).is_err() {
                return Target::default();
            }
            answer.await.unwrap_or_default()
        })
    }
}

impl WindowsPc {
    async fn on_thread(&self, action: Action) -> Result<String> {
        let (reply, answer) = oneshot::channel();
        self.jobs.send(Job::Perform(action, reply)).ok().context("The automation thread has stopped.")?;
        answer.await.context("The automation thread has stopped.")?
    }
}

struct Worker {
    screen: Screen,
    installed: Arc<Mutex<Vec<App>>>,
}

impl Worker {
    /// `wanted` turns false when the user stops the task.
    fn perform(&mut self, action: Action, wanted: &dyn Fn() -> bool) -> Result<String> {
        match action {
            Action::OpenApp { name } => self.open_app(&name),
            Action::OpenUrl { url } => {
                system::shell_open(&url)?;
                Ok(format!("Opened {} in the browser.", clip(&url, 80)))
            }
            Action::OpenPath { path } => {
                anyhow::ensure!(std::path::Path::new(&path).exists(), "{path} does not exist");
                system::shell_open(&path)?;
                Ok(format!("Opened {path}."))
            }
            Action::ReadScreen => self.screen.read(),
            Action::ListWindows => Ok(self.screen.list_windows()),
            Action::FocusWindow { title } => {
                if let Err(error) = self.screen.focus_matching(&title) {
                    // Windows may show a translated name: "Calculator" is titled "מחשבון".
                    let app = self.installed_app(&title).ok_or(error)?;
                    self.screen.focus_matching(&app.name)?;
                }
                self.look()
            }
            Action::Click { id, kind } => {
                self.screen.click(id, kind)?;
                self.look()
            }
            Action::TypeText { text, id, submit } => {
                if let Some(id) = id {
                    self.screen.focus_element(id)?;
                }
                self.screen.ensure_front()?;
                anyhow::ensure!(!self.screen.password_has_focus(), "a password field has focus; the user must type passwords");
                let window = screen::foreground();
                let may_continue = || wanted() && screen::foreground() == window;
                input::type_text(&text, &may_continue)?;
                if submit {
                    anyhow::ensure!(may_continue(), "stopped before pressing Enter");
                    input::press("enter")?;
                }
                self.look()
            }
            Action::PressKeys { keys } => {
                // Media keys work everywhere and should not steal focus.
                if input::is_global(&keys) {
                    input::press(&keys)?;
                    return Ok(format!("Pressed {keys}."));
                }
                self.screen.ensure_front()?;
                input::press(&keys)?;
                self.look()
            }
            Action::Scroll { direction, amount } => {
                let notches = amount.unwrap_or(DEFAULT_SCROLL).min(MAX_SCROLL) as i32;
                self.screen.scroll(if direction == ScrollDirection::Up { notches } else { -notches })?;
                self.look()
            }
            Action::SetVolume { percent } => {
                system::set_volume(percent.min(100))?;
                Ok(format!("Volume is {}%.", percent.min(100)))
            }
            Action::ReadFile { path } => system::read_file(&path),
            Action::WriteFile { path, content } => system::write_file(&path, &content),
            Action::Wait { .. } | Action::RunCommand { .. } | Action::FindFiles { .. } | Action::Remember { .. } => {
                bail!("this action is handled elsewhere")
            }
        }
    }

    fn look(&mut self) -> Result<String> {
        thread::sleep(SETTLE);
        self.screen.read()
    }

    fn installed_app(&self, name: &str) -> Option<App> {
        let installed = self.installed.lock().unwrap_or_else(PoisonError::into_inner);
        apps::find(&installed, name).cloned()
    }

    fn open_app(&mut self, name: &str) -> Result<String> {
        let Some(app) = self.installed_app(name) else {
            bail!("no installed app matches “{name}”; try another name, or open_url for a website");
        };
        let before = screen::open_windows();
        system::shell_open(&format!("shell:AppsFolder\\{}", app.id))?;
        let started = Instant::now();
        while started.elapsed() < APP_START_LIMIT {
            thread::sleep(APP_START_INTERVAL);
            let Some(window) = screen::window_of(&app.name, &before) else {
                // Already open behind other windows: Windows may only flash its button.
                if started.elapsed() > BRING_FORWARD_AFTER && self.screen.focus_matching(&app.name).is_ok() {
                    return Ok(format!("Opened {}.", app.name));
                }
                continue;
            };
            thread::sleep(APP_STAYS_OPEN);
            if screen::open_windows().iter().any(|w| w.handle == window) {
                return Ok(format!("Opened {}.", app.name));
            }
        }
        bail!("{} did not show a window after I opened it", app.name)
    }
}

pub(crate) fn is_single(kind: ClickKind) -> bool {
    kind == ClickKind::Single
}
