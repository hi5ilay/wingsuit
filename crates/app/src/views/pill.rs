use dioxus::desktop::window;
use dioxus::prelude::*;

use super::chat::ConfirmCard;
use super::orb::Orb;
use crate::state::Ui;

/// What stays on screen while Wingsuit works in other apps.
#[component]
pub fn Pill(on_expand: EventHandler<()>) -> Element {
    let ui = use_context::<Ui>();
    let uses_hands = ui.live.read().as_ref().is_some_and(|live| live.uses_hands);
    let hint = if uses_hands { "Move your mouse or press Esc twice to take over" } else { "Press Esc twice to stop" };
    let doing = ui.live.read().as_ref().map(|live| {
        live.steps.iter().rev().find(|s| s.ok.is_none()).map(|s| s.label.clone())
            .or_else(|| (!live.text.is_empty()).then(|| live.text.clone()))
            .unwrap_or_else(|| "Thinking".into())
    }).unwrap_or_default();
    rsx! {
        div { class: "pill-stack",
            ConfirmCard {}
            div { class: "pill glass lens", onmousedown: move |_| window().drag(),
                span { onmousedown: |e| e.stop_propagation(), Orb {} }
                div { class: "doing", p { dir: "auto", "{doing}" } small { "{hint}" } }
                span { class: "choices", onmousedown: |e| e.stop_propagation(),
                    button { onclick: move |_| on_expand.call(()), "Show" }
                    button { class: "stop", onclick: move |_| ui.stop(), "Stop" }
                }
            }
        }
    }
}
