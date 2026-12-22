use dioxus::prelude::*;

use super::settings::{ModelPicker, VoiceSetup};
use crate::state::Ui;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage { Hello, Model, Voice, Trust }

const STAGES: [Stage; 4] = [Stage::Hello, Stage::Model, Stage::Voice, Stage::Trust];

#[component]
pub fn Onboarding() -> Element {
    let ui = use_context::<Ui>();
    let mut at = use_signal(|| 0usize);
    let stage = STAGES[at()];
    let has_model = !ui.settings.read().model.is_empty();
    let next = match stage {
        Stage::Hello => "Get started",
        Stage::Model if !has_model => "Skip for now",
        Stage::Trust => "Start using Wingsuit",
        _ => "Continue",
    };
    let advance = move |_| {
        if at() + 1 == STAGES.len() { ui.update_settings(|s| s.onboarded = true); } else { at += 1; }
    };
    rsx! {
        section { class: "onboarding",
            div { class: "sheet glass",
                div { class: "altitude", role: "img", aria_label: "Step {at() + 1} of {STAGES.len()}",
                    for i in 0..STAGES.len() { span { class: if i <= at() { "passed" } else { "" } } }
                }
                div { class: "stage", match stage {
                    Stage::Hello => rsx! { Hello {} },
                    Stage::Model => rsx! {
                        h1 { "Pick your model" }
                        p { "Wingsuit thinks with a model on your own PC. Inkling 2 Mini is a great fit." }
                        ModelPicker {}
                    },
                    Stage::Voice => rsx! {
                        h1 { "Talk to it" }
                        p { "Typing always works. To speak instead, add listening, then press Ctrl+Shift+Space anywhere." }
                        VoiceSetup {}
                    },
                    Stage::Trust => rsx! { Trust {} },
                } }
                div { class: "choices",
                    if at() > 0 { button { onclick: move |_| at -= 1, "Back" } }
                    button { class: "primary", onclick: advance, "{next}" }
                }
            }
        }
    }
}

#[component]
fn Hello() -> Element {
    let ui = use_context::<Ui>();
    let name = ui.settings.read().name.clone();
    rsx! {
        div { class: "horizon-art", span { class: "world", span { class: "sky" } span { class: "ground" } } }
        h1 { "Say it. It’s done." }
        p { "Wingsuit opens your apps, clicks through them and gets things done, using a model that never leaves this PC." }
        label { class: "field", "What should I call you?"
            input { r#type: "text", dir: "auto", autofocus: true, value: "{name}", oninput: move |e| ui.update_settings(|s| s.name = e.value().trim().to_owned()) }
        }
    }
}

#[component]
fn Trust() -> Element {
    let ui = use_context::<Ui>();
    let learns = ui.settings.read().learn_habits;
    rsx! {
        h1 { "You stay in control" }
        dl { class: "promises",
            dt { "It asks first" } dd { "Before it sends, deletes, buys, installs, writes a file or runs a command." }
            dt { "Your mouse wins" } dd { "Move it while Wingsuit is using it, or press Esc twice, and Wingsuit lets go." }
            dt { "Passwords are yours" } dd { "It never types them and never reads password fields." }
        }
        label { class: "switch",
            input { r#type: "checkbox", checked: learns, onchange: move |e| ui.update_settings(|s| s.learn_habits = e.checked()) }
            span { "Learn which apps I use at what time"
                small { "Lets it suggest your usual setup. App names and hours only. You can erase it in Memory." }
            }
        }
    }
}
