use dioxus::prelude::*;
use wingsuit_core::memory::{Entry, Step};

use super::orb::Orb;
use crate::state::{LiveStep, Ui};

const IDEAS: &[&str] = &["Open Spotify and Notepad", "Find my newest PDF and open it", "Set the volume to 30%"];

#[component]
pub fn Chat() -> Element {
    let ui = use_context::<Ui>();
    let is_empty = ui.entries.read().is_empty() && ui.live.read().is_none();
    rsx! {
        section { class: "chat",
            if is_empty { Welcome {} } else {
                div { class: "thread",
                    for (index, entry) in ui.entries.read().iter().cloned().enumerate().rev() {
                        Message { key: "{index}", entry }
                    }
                    LiveMessage {}
                }
            }
            ConfirmCard {}
            Composer {}
        }
    }
}

#[component]
fn Welcome() -> Element {
    let ui = use_context::<Ui>();
    let name = ui.settings.read().name.clone();
    let habits = ui.habits.read().clone();
    let greeting = if name.is_empty() { "What should we do?".to_owned() } else { format!("What should we do, {name}?") };
    rsx! {
        div { class: "welcome",
            Orb { large: true }
            h1 { "{greeting}" }
            div { class: "ideas",
                if !habits.is_empty() {
                    button { class: "idea habit", onclick: { let ask = format!("Open {}", habits.join(" and ")); move |_| ui.send(ask.clone()) },
                        "Open {habits.join(\" and \")}, like you usually do around now"
                    }
                }
                for idea in IDEAS {
                    button { class: "idea", onclick: move |_| ui.send((*idea).to_owned()), "{idea}" }
                }
            }
        }
    }
}

#[component]
fn Message(entry: Entry) -> Element {
    rsx! {
        article { class: if entry.from_user { "message mine" } else { "message" },
            if !entry.steps.is_empty() { Steps { steps: entry.steps } }
            p { dir: "auto", "{entry.text}" }
        }
    }
}

#[component]
fn Steps(steps: Vec<Step>) -> Element {
    let failed = steps.iter().filter(|s| !s.ok).count();
    let count = steps.len();
    let summary = match (count, failed) {
        (1, 0) => steps[0].label.clone(),
        (1, _) => format!("{} did not work", steps[0].label),
        (_, 0) => format!("{count} steps"),
        _ => format!("{count} steps, {failed} did not work"),
    };
    rsx! {
        details { class: "steps",
            summary { dir: "auto", "{summary}" }
            ol { for step in steps { li { class: if step.ok { "ok" } else { "bad" }, dir: "auto", "{step.label}" } } }
        }
    }
}

#[component]
pub fn LiveMessage() -> Element {
    let ui = use_context::<Ui>();
    let Some(live) = ui.live.read().clone() else { return rsx! {} };
    rsx! {
        article { class: "message live",
            ol { class: "trail", for LiveStep { label, ok } in live.steps {
                li { class: match ok { None => "now", Some(true) => "ok", Some(false) => "bad" }, dir: "auto", "{label}" }
            } }
            p { dir: "auto", if live.text.is_empty() { "Thinking" } else { "{live.text}" } }
        }
    }
}

#[component]
pub fn ConfirmCard() -> Element {
    let ui = use_context::<Ui>();
    let question = ui.question.read();
    let Some(asked) = question.as_ref() else { return rsx! {} };
    rsx! {
        div { class: "confirm glass", role: "alertdialog", aria_label: "Wingsuit needs your OK",
            p { dir: "auto", "{asked.question}" }
            if !asked.detail.is_empty() { pre { dir: "auto", "{asked.detail}" } }
            div { class: "choices",
                button { onclick: move |_| ui.answer(false), "No" }
                button { class: "primary", onclick: move |_| ui.answer(true), "Yes, do it" }
            }
        }
    }
}

#[component]
fn Composer() -> Element {
    let ui = use_context::<Ui>();
    let mut draft = use_signal(String::new);
    let is_busy = ui.live.read().is_some();
    let hint = if ui.listening.read().is_some() { "Listening" } else if is_busy { "Add something or change course" } else { "Tell me what to do" };
    let mut submit = move || { let text = draft.take(); ui.send(text); };
    rsx! {
        form { class: "composer glass lens", onsubmit: move |e| { e.prevent_default(); submit(); },
            Orb {}
            input {
                r#type: "text", dir: "auto", autofocus: true, aria_label: "Message", placeholder: hint, value: "{draft}",
                oninput: move |e| draft.set(e.value()),
            }
            if is_busy {
                button { r#type: "button", class: "stop", onclick: move |_| ui.stop(), "Stop" }
            } else {
                button { r#type: "submit", class: "primary", disabled: draft.read().trim().is_empty(), "Go" }
            }
        }
    }
}
