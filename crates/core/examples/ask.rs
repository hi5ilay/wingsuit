//! Try the engine from a terminal: `cargo run --example ask -- "open notepad"`.
//! Anything that needs approval is refused unless `--yes` is given.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use wingsuit_core::agent::{self, Event, Task};
use wingsuit_core::memory::{Memory, Settings};
use wingsuit_core::windows_pc::{Takeover, WindowsPc, installed_apps};
use wingsuit_core::llm;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let approve = args.iter().any(|a| a == "--yes");
    let request = args.into_iter().filter(|a| a != "--yes").collect::<Vec<_>>().join(" ");
    let found = llm::discover().await.into_iter().next();
    println!("model: {found:?}");
    let settings = found.map(|m| Settings { base_url: m.base_url, model: m.model, ..Settings::default() }).unwrap_or_default();
    let apps = installed_apps()?;
    let pc = Arc::new(WindowsPc::start(Arc::new(Mutex::new(apps.clone())))?);
    let cancel = CancellationToken::new();
    let _takeover = Takeover::watch(cancel.clone())?;
    let (events, mut inbox) = mpsc::unbounded_channel();
    let (_steer, steering) = mpsc::unbounded_channel();
    let started = Instant::now();
    let task = Task { request, history: vec![], settings, apps, cancel, steering, events };
    tokio::spawn(agent::run(task, pc, Arc::new(Memory::in_memory()?)));
    while let Some(event) = inbox.recv().await {
        let at = started.elapsed().as_secs_f32();
        match event {
            Event::Text(_) => {}
            Event::Confirm { question, detail, answer } => {
                println!("{at:6.2}s ASK {question} {detail:?} -> {approve}");
                let _ = answer.send(approve);
            }
            other => {
                println!("{at:6.2}s {other:?}");
                if matches!(other, Event::Done { .. } | Event::Failed(_) | Event::Stopped) { break; }
            }
        }
    }
    Ok(())
}
