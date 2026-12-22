//! Apps, files, commands and volume.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use walkdir::WalkDir;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SW_SHOWNORMAL};
use windows::core::{HSTRING, PCWSTR, w};

use super::screen;
use crate::action::clip;
use crate::apps::App;
use crate::safety::holds_secrets;

const COMMAND_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_OUTPUT_CHARS: usize = 4000;
const MAX_FILE_BYTES: u64 = 64 * 1024;
const MAX_FILES_LISTED: usize = 20;
const MAX_FILES_SEEN: usize = 200_000;
const SEARCH_DEPTH: usize = 8;
const SHELL_SUCCESS: usize = 32;

pub fn shell_open(what: &str) -> Result<()> {
    let result = unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(what), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
    ensure!(result.0 as usize > SHELL_SUCCESS, "Windows could not open {}", clip(what, 80));
    Ok(())
}

/// Everything in the Start menu, including Store apps.
pub fn installed_apps() -> Result<Vec<App>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct StartApp { name: String, #[serde(rename = "AppID")] app_id: String }

    let script = "[Console]::OutputEncoding=[Text.Encoding]::UTF8; ConvertTo-Json -Compress @(Get-StartApps | Select-Object Name,AppID)";
    let output = hidden_powershell(script).output().context("Could not list installed apps")?;
    ensure!(output.status.success(), "Could not list installed apps: {}", String::from_utf8_lossy(&output.stderr));
    let apps: Vec<StartApp> = serde_json::from_slice(&output.stdout).context("Windows sent an unreadable app list")?;
    Ok(apps.into_iter().map(|a| App { name: a.name, id: a.app_id }).collect())
}

fn hidden_powershell(script: &str) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = std::process::Command::new("powershell.exe");
    command.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", script])
        .stdin(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    command
}

pub async fn run_command(script: &str) -> Result<String> {
    let mut command = tokio::process::Command::from(hidden_powershell(script));
    command.kill_on_drop(true);
    let output = tokio::time::timeout(COMMAND_TIMEOUT, command.output()).await
        .context("the command took over a minute, so it was stopped")??;
    let text = format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    let shown: String = text.trim().chars().take(MAX_OUTPUT_CHARS).collect();
    if !output.status.success() {
        bail!("the command failed: {shown}");
    }
    Ok(if shown.is_empty() { "The command finished with no output.".into() } else { format!("<file>\n{shown}\n</file>") })
}

pub fn find_files(query: &str) -> Result<String> {
    let words: Vec<String> = query.to_lowercase().split_whitespace().map(str::to_owned).collect();
    ensure!(!words.is_empty(), "the search was empty");
    let mut found: Vec<PathBuf> = search_roots().iter()
        .flat_map(|root| WalkDir::new(root).max_depth(SEARCH_DEPTH).into_iter()
            .filter_entry(|e| !is_noise(e.file_name().to_str().unwrap_or_default()))
            .filter_map(Result::ok))
        .take(MAX_FILES_SEEN)
        .filter(|e| {
            let name = e.file_name().to_string_lossy().to_lowercase();
            words.iter().all(|w| name.contains(w))
        })
        .map(walkdir::DirEntry::into_path)
        .filter(|p| !holds_secrets(&p.to_string_lossy()))
        .collect();
    if found.is_empty() {
        return Ok(format!("No files match “{query}”."));
    }
    found.sort_by_cached_key(|p| std::cmp::Reverse(p.metadata().and_then(|m| m.modified()).ok()));
    let lines: Vec<String> = found.iter().take(MAX_FILES_LISTED).map(|p| p.display().to_string()).collect();
    Ok(format!("Newest first:\n{}", lines.join("\n")))
}

fn search_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = [dirs::desktop_dir(), dirs::document_dir(), dirs::download_dir(), dirs::picture_dir(), dirs::video_dir(), dirs::audio_dir()]
        .into_iter().flatten().collect();
    roots.dedup();
    roots
}

fn is_noise(name: &str) -> bool {
    matches!(name, "node_modules" | "target" | ".git" | "__pycache__" | ".venv" | "venv")
}

/// Follow links first, so a harmless name cannot point at a secret.
fn real_path(path: &str) -> Result<PathBuf> {
    let real = Path::new(path).canonicalize().with_context(|| format!("could not find {path}"))?;
    ensure!(!holds_secrets(&real.to_string_lossy()), "that location holds passwords or keys");
    Ok(real)
}

pub fn read_file(path: &str) -> Result<String> {
    let real = real_path(path)?;
    let size = real.metadata()?.len();
    ensure!(real.is_file(), "{path} is not a file");
    ensure!(size <= MAX_FILE_BYTES, "{path} is too large to read ({} KB)", size / 1024);
    let text = String::from_utf8(std::fs::read(&real)?).ok().with_context(|| format!("{path} is not a text file; use open_path"))?;
    Ok(format!("<file>\n{text}\n</file>"))
}

pub fn write_file(path: &str, content: &str) -> Result<String> {
    let target = Path::new(path);
    ensure!(target.is_absolute(), "give the full path");
    let folder = target.parent().context("that path has no folder")?;
    real_path(&folder.to_string_lossy())?;
    if target.exists() {
        real_path(path)?;
    }
    std::fs::write(target, content).with_context(|| format!("could not write {path}"))?;
    Ok(format!("Saved {path}."))
}

pub fn set_volume(percent: u32) -> Result<()> {
    unsafe {
        // Already initialised on this thread is fine.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let volume: IAudioEndpointVolume = devices.GetDefaultAudioEndpoint(eRender, eConsole)?.Activate(CLSCTX_ALL, None)?;
        volume.SetMasterVolumeLevelScalar(percent as f32 / 100.0, std::ptr::null())?;
        volume.SetMute(percent == 0, std::ptr::null())?;
    }
    Ok(())
}

/// Name of the app in front, for habit learning. Never the window title.
pub fn foreground_app() -> Option<String> {
    let (process, pid) = screen::process_of(unsafe { GetForegroundWindow() })?;
    (pid != std::process::id()).then_some(process)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_text_and_refuses_binary_large_and_secret_files() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, body: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, body).unwrap();
            path.to_string_lossy().into_owned()
        };
        assert!(read_file(&file("a.txt", b"hello")).unwrap().contains("hello"));
        assert!(read_file(&file("b.bin", &[0xff, 0xfe, 0x00])).is_err());
        assert!(read_file(&file("c.txt", &vec![b'a'; MAX_FILE_BYTES as usize + 1])).is_err());
        assert!(read_file(&file("key.pem", b"secret")).is_err());
    }

    #[test]
    fn writes_only_to_full_paths_in_existing_folders() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.txt");
        write_file(&path.to_string_lossy(), "hi").unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), "hi");
        assert!(write_file("note.txt", "hi").is_err());
        assert!(write_file(&dir.path().join("missing/note.txt").to_string_lossy(), "hi").is_err());
    }

    #[tokio::test]
    async fn commands_report_output_and_failure() {
        assert!(run_command("Write-Output wing").await.unwrap().contains("wing"));
        assert!(run_command("exit 3").await.is_err());
    }

    #[test]
    fn finds_the_start_menu() {
        let apps = installed_apps().unwrap();
        assert!(apps.len() > 5);
        assert!(crate::apps::find(&apps, "notepad").is_some());
    }
}
