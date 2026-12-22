//! Print what Wingsuit can read from the front window. Handy for bug reports.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use wingsuit_core::action::Action;
use wingsuit_core::computer::Computer;
use wingsuit_core::windows_pc::{WindowsPc, installed_apps};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let pc = WindowsPc::start(Arc::new(Mutex::new(installed_apps()?)))?;
    println!("{}", pc.perform(Action::ListWindows).await?);
    if let Some(title) = std::env::args().nth(1) {
        pc.perform(Action::FocusWindow { title }).await?;
    }
    let started = Instant::now();
    println!("{}\nread in {:?}", pc.perform(Action::ReadScreen).await?, started.elapsed());
    Ok(())
}
