//! Starts the user's own model server, and stops it before it can hurt the PC.
//!
//! A model that does not fit in VRAM spills into system memory. When Windows runs
//! out, it is the user's *other* apps that crash. So Wingsuit checks before
//! starting, and keeps checking while the engine runs.

use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::core::PCWSTR;

const GB: u64 = 1 << 30;
/// Room a mid-size local model needs beyond VRAM, plus the reserve below.
pub const FREE_TO_START: u64 = 9 * GB;
/// Below this, other apps start to fail.
pub const RESERVE: u64 = 5 * GB / 2;
const CHECK_EVERY: Duration = Duration::from_millis(400);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Memory Windows can still promise to programs (RAM plus page file).
pub fn free_memory() -> Result<u64> {
    let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut status) }.context("Could not check free memory")?;
    Ok(status.ullAvailPageFile)
}

pub fn has_room_to_start(free: u64) -> Result<()> {
    ensure!(free >= FREE_TO_START,
        "Your PC has {:.1} GB of memory free, and starting a model needs about {} GB. Close some apps and try again.",
        free as f64 / GB as f64, FREE_TO_START / GB);
    Ok(())
}

/// Checked before each task, whoever started the server.
pub fn has_room_to_think(free: u64) -> Result<()> {
    ensure!(free >= GB, "Your PC is almost out of memory, so I stopped before other apps crash. Close something and try again.");
    Ok(())
}

/// A running engine. Dropping it stops the engine and everything it started.
pub struct Engine {
    job: Arc<Job>,
    ran_low: Arc<AtomicBool>,
}

struct Job(HANDLE);

// Safety: job object handles may be used from any thread.
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

impl Job {
    /// Windows ends every process in the job when the last handle closes, even if Wingsuit crashes.
    fn new() -> Result<Self> {
        let job = Self(unsafe { CreateJobObjectW(None, PCWSTR::null())? });
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        unsafe {
            SetInformationJobObject(job.0, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size_of_val(&limits) as u32)?;
        }
        Ok(job)
    }

    fn add(&self, child: &Child) -> Result<()> {
        unsafe { AssignProcessToJobObject(self.0, HANDLE(child.as_raw_handle()))? };
        Ok(())
    }

    /// A launcher script may exit long before the server it started.
    fn is_empty(&self) -> bool {
        let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        let size = size_of_val(&info) as u32;
        let asked = unsafe { QueryInformationJobObject(Some(self.0), JobObjectBasicAccountingInformation, (&raw mut info).cast(), size, None) };
        asked.is_ok() && info.ActiveProcesses == 0
    }

    fn end(&self) {
        let _ = unsafe { TerminateJobObject(self.0, 1) };
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

impl Engine {
    pub fn start(program: &Path) -> Result<Self> {
        has_room_to_start(free_memory()?)?;
        Self::launch(command_for(program)?, RESERVE)
    }

    fn launch(mut command: Command, reserve: u64) -> Result<Self> {
        let job = Arc::new(Job::new()?);
        let mut child = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW).spawn().context("Could not start your model server")?;
        if let Err(error) = job.add(&child) {
            // Without the job there is no reliable way to stop it later.
            let _ = child.kill();
            return Err(error.context("Could not supervise your model server"));
        }
        let ran_low = Arc::new(AtomicBool::new(false));
        let (guarded, flag) = (Arc::downgrade(&job), ran_low.clone());
        std::thread::Builder::new().name("wingsuit-memory-guard".into()).spawn(move || {
            while let Some(job) = guarded.upgrade() {
                if job.is_empty() {
                    return;
                }
                if free_memory().is_ok_and(|free| free < reserve) {
                    flag.store(true, Ordering::Relaxed);
                    job.end();
                    return;
                }
                drop(job);
                std::thread::sleep(CHECK_EVERY);
            }
        })?;
        Ok(Self { job, ran_low })
    }

    /// Did the guard stop it?
    pub fn ran_out_of_memory(&self) -> bool {
        self.ran_low.load(Ordering::Relaxed)
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.job.end();
    }
}

fn command_for(program: &Path) -> Result<Command> {
    ensure!(program.is_file(), "{} was not found", program.display());
    let extension = program.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    ensure!(matches!(extension.as_str(), "exe" | "bat" | "cmd"), "Choose an .exe, .bat or .cmd file that starts your server.");
    let mut command = Command::new(program);
    if let Some(folder) = program.parent() {
        command.current_dir(folder);
    }
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn sleeper() -> Command {
        let mut command = Command::new("powershell.exe");
        command.args(["-NoProfile", "-Command", "Start-Sleep 30"]);
        command
    }

    fn wait_until(done: impl Fn() -> bool) -> bool {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            if done() { return true; }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    #[test]
    fn refuses_to_start_when_memory_is_short() {
        assert!(has_room_to_start(FREE_TO_START).is_ok());
        assert!(has_room_to_start(6 * GB).unwrap_err().to_string().contains("6.0 GB"));
        assert!(has_room_to_think(GB / 2).is_err());
    }

    #[test]
    fn stops_the_engine_when_memory_runs_low() {
        // A reserve no PC can meet stands in for real memory pressure.
        let engine = Engine::launch(sleeper(), u64::MAX).unwrap();
        assert!(wait_until(|| engine.ran_out_of_memory() && engine.job.is_empty()));
    }

    #[test]
    fn keeps_watching_after_the_launcher_exits() {
        let mut command = Command::new("cmd.exe");
        command.args(["/c", "start", "/b", "powershell.exe", "-NoProfile", "-Command", "Start-Sleep 30"]);
        let engine = Engine::launch(command, 0).unwrap();
        std::thread::sleep(CHECK_EVERY * 4);
        assert!(!engine.job.is_empty());
        assert!(Arc::weak_count(&engine.job) > 0, "the guard gave up");
    }

    #[test]
    fn dropping_the_engine_ends_its_processes() {
        let engine = Engine::launch(sleeper(), 0).unwrap();
        let job = engine.job.clone();
        assert!(!job.is_empty());
        drop(engine);
        assert!(wait_until(|| job.is_empty()));
    }

    #[test]
    fn only_runs_program_files() {
        let dir = tempfile::tempdir().unwrap();
        let text = dir.path().join("notes.txt");
        std::fs::write(&text, "").unwrap();
        assert!(command_for(&text).is_err());
        assert!(command_for(&dir.path().join("missing.exe")).is_err());
    }
}
