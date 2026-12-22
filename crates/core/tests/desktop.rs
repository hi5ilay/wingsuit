//! Drives a real window. It takes over the keyboard for a few seconds, so it only
//! runs when asked: `cargo test -p wingsuit-core --test desktop -- --ignored`.
#![cfg(windows)]

use std::process::{Child, Command};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use wingsuit_core::action::{Action, ClickKind};
use wingsuit_core::computer::Computer;
use wingsuit_core::safety::{Verdict, assess};
use wingsuit_core::windows_pc::WindowsPc;

struct Pad(Child);

impl Drop for Pad {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

fn id_of(screen: &str, label: &str) -> u32 {
    let line = screen.lines().find(|l| l.starts_with('[') && l.contains(label)).unwrap_or_else(|| panic!("no {label} in:\n{screen}"));
    line[1..line.find(']').unwrap()].parse().unwrap()
}

#[tokio::test]
#[ignore = "takes over the keyboard for a few seconds"]
async fn reads_types_clicks_and_respects_limits() {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/test_pad.ps1");
    let _pad = Pad(Command::new("powershell.exe").args(["-NoProfile", "-STA", "-ExecutionPolicy", "Bypass", "-File", script]).spawn().unwrap());
    let pc = WindowsPc::start(Arc::new(Mutex::new(Vec::new()))).unwrap();
    let focus = Action::FocusWindow { title: "Wingsuit Test Pad".into() };
    let mut screen = Err(anyhow::anyhow!("not open"));
    for _ in 0..40 {
        screen = pc.perform(focus.clone()).await;
        if screen.is_ok() { break; }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let screen = screen.expect("the test window never came to the front");

    assert!(!screen.contains("do-not-read-me"), "a password was read");

    // Types text beyond plain English, then clicks a control by number.
    let note = Action::TypeText { text: "hello שלום 👋 {ctrl}".into(), id: Some(id_of(&screen, "Note")), submit: false };
    let screen = pc.perform(note).await.unwrap();
    let copy = Action::Click { id: id_of(&screen, "Copy down"), kind: ClickKind::Single };
    assert_eq!(assess(&copy, &pc.target(&copy).await, true), Verdict::Allow);
    let screen = pc.perform(copy).await.unwrap();
    assert!(screen.contains("Got: hello שלום 👋 {ctrl}"), "{screen}");

    // The safety check sees the real control, and the password field is refused twice over.
    let delete = Action::Click { id: id_of(&screen, "Delete all"), kind: ClickKind::Single };
    assert!(matches!(assess(&delete, &pc.target(&delete).await, false), Verdict::Confirm(_)));
    let secret = Action::TypeText { text: "x".into(), id: Some(id_of(&screen, "Secret")), submit: false };
    assert!(matches!(assess(&secret, &pc.target(&secret).await, false), Verdict::Block(_)));
    assert!(pc.perform(secret).await.is_err());

    // Physical clicks work too, and a stale number is refused.
    let screen = pc.perform(focus).await.unwrap();
    let physical = Action::Click { id: id_of(&screen, "Copy down"), kind: ClickKind::Double };
    pc.perform(physical).await.unwrap();
    assert!(pc.perform(Action::Click { id: 999, kind: ClickKind::Single }).await.is_err());
}
