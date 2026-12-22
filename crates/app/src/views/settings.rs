use dioxus::prelude::*;
use wingsuit_core::llm;

use crate::state::Ui;
use crate::voice::{LISTENING, SPEAKING, has};

#[component]
pub fn SettingsView() -> Element {
    let ui = use_context::<Ui>();
    let settings = ui.settings.read().clone();
    rsx! {
        section { class: "page",
            header { h1 { "Settings" } }
            h2 { "Model" }
            ModelPicker {}
            label { class: "field", "Thinking"
                select { value: "{settings.effort}", onchange: move |e| ui.update_settings(|s| s.effort = e.value()),
                    option { value: "none", "Off, fastest" }
                    option { value: "low", "A little" }
                    option { value: "medium", "More, slower" }
                }
            }
            h2 { "Voice" }
            VoiceSetup {}
            h2 { "You" }
            label { class: "field", "Name"
                input { r#type: "text", dir: "auto", value: "{settings.name}", onchange: move |e| ui.update_settings(|s| s.name = e.value().trim().to_owned()) }
            }
        }
    }
}

#[component]
pub fn ModelPicker() -> Element {
    let ui = use_context::<Ui>();
    let settings = ui.settings.read().clone();
    let is_online = *ui.online.read();
    let mut is_running = use_signal(|| ui.engine_is_ours());
    let mut found = use_resource(llm::discover);
    // A server that has just come up should appear on its own.
    use_effect(move || { if *ui.online.read() { found.restart(); } });
    let is_remote = !settings.base_url.is_empty() && !llm::is_local(&settings.base_url);
    rsx! {
        div { class: "models",
            match found.read().as_ref() {
                None => rsx! { p { class: "hint", "Looking for models on this PC" } },
                Some(models) if models.is_empty() => rsx! { p { class: "hint", "No model is running. Start Ollama, LM Studio or llama.cpp, or point Wingsuit at your own launcher below." } },
                Some(models) => rsx! { for model in models.iter().cloned() {
                    button { key: "{model.base_url}{model.model}",
                        class: if model.model == settings.model && model.base_url == settings.base_url { "model chosen" } else { "model" },
                        onclick: move |_| ui.use_model(model.clone()),
                        span { "{model.model}" } small { "{model.base_url}" }
                    }
                } },
            }
            button { onclick: move |_| found.restart(), "Look again" }
        }
        label { class: "field", "Server address"
            input { r#type: "url", placeholder: "http://127.0.0.1:8080/v1", value: "{settings.base_url}", onchange: move |e| ui.update_settings(|s| s.base_url = e.value().trim().to_owned()) }
        }
        if is_remote { p { class: "hint warn", "This address is not on your PC. What Wingsuit reads on your screen will be sent there." } }
        label { class: "field", "Program that starts your model (optional)"
            input { r#type: "text", placeholder: "C:\\path\\to\\start-my-model.bat", value: "{settings.engine_path}", onchange: move |e| ui.update_settings(|s| s.engine_path = e.value().trim().to_owned()) }
        }
        if is_running() {
            button { onclick: move |_| { ui.stop_engine(); is_running.set(false); }, "Stop model" }
        } else {
            button { disabled: settings.engine_path.is_empty() || is_online, onclick: move |_| { ui.start_engine(); is_running.set(ui.engine_is_ours()); }, "Start model" }
        }
        p { class: "hint", "Wingsuit checks free memory first, and stops the model if your PC runs low." }
    }
}

#[component]
pub fn VoiceSetup() -> Element {
    let ui = use_context::<Ui>();
    let _ = ui.revision.read();
    let services = ui.services();
    let dir = services.voice.dir();
    let (hears, speaks) = (has(LISTENING, dir), has(SPEAKING, dir));
    let download = *ui.download.read();
    let talks = ui.settings.read().speak_replies;
    rsx! {
        div { class: "voices",
            div { class: "option", span { "Listening" small { "Understands spoken English. 112 MB, runs on this PC." } }
                if hears { span { class: "ready", "Ready" } } else { button { disabled: download.is_some(), onclick: move |_| ui.install(LISTENING), "Download" } }
            }
            div { class: "option", span { "Natural voice" small { "Sounds better than the built-in Windows voice. 85 MB." } }
                if speaks { span { class: "ready", "Ready" } } else { button { disabled: download.is_some(), onclick: move |_| ui.install(SPEAKING), "Download" } }
            }
        }
        if let Some(portion) = download { progress { max: "1", value: "{portion}" } }
        label { class: "switch",
            input { r#type: "checkbox", checked: talks, onchange: move |e| ui.update_settings(|s| s.speak_replies = e.checked()) }
            span { "Speak replies" }
        }
        button { onclick: move |_| ui.services().voice.say("Hey, it's Wingsuit. Where to?"), "Hear the voice" }
    }
}
