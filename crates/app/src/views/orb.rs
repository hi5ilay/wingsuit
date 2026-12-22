use dioxus::prelude::*;

use crate::state::Ui;

/// The button you talk to: an attitude indicator that levels, climbs and banks.
#[component]
pub fn Orb(#[props(default)] large: bool) -> Element {
    let ui = use_context::<Ui>();
    let is_listening = ui.listening.read().is_some();
    let is_working = ui.live.read().is_some();
    let mode = if is_listening { "listening" } else if is_working { "working" } else { "idle" };
    let size = if large { "large" } else { "" };
    let climb = if is_listening { *ui.level.read() } else { 0.0 };
    let label = if is_listening { "Stop listening" } else { "Talk to Wingsuit" };
    rsx! {
        button {
            class: "orb {mode} {size}", style: "--climb: {climb}", aria_label: label, title: "{label} (Ctrl+Shift+Space)",
            onclick: move |_| ui.toggle_listening(),
            span { class: "dial",
                span { class: "world", span { class: "sky" } span { class: "ground" } }
                span { class: "wings" }
            }
        }
    }
}
