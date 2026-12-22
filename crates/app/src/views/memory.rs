use dioxus::prelude::*;
use wingsuit_core::action::Action;

use crate::state::Ui;

#[component]
pub fn MemoryView() -> Element {
    let ui = use_context::<Ui>();
    let mut draft = use_signal(String::new);
    let mut is_sure = use_signal(|| false);
    let _ = ui.revision.read();
    let memory = ui.services().memory.clone();
    let facts = memory.facts().unwrap_or_default();
    let routines = memory.routines().unwrap_or_default();
    let learns = ui.settings.read().learn_habits;
    // Each button changes the store, then redraws from it.
    let after = move |result: anyhow::Result<()>| { ui.check(result); ui.touch_memory(); };
    rsx! {
        section { class: "page",
            header { h1 { "Memory" } p { "Everything Wingsuit has learned about you. It stays in one file on this PC." } }

            h2 { "About you" }
            form { class: "add", onsubmit: move |e| {
                    e.prevent_default();
                    let text = draft.take();
                    if !text.trim().is_empty() { after(ui.services().memory.remember(&text)); }
                },
                input { r#type: "text", dir: "auto", aria_label: "Something to remember", placeholder: "I use Zen as my browser", value: "{draft}", oninput: move |e| draft.set(e.value()) }
                button { r#type: "submit", "Remember" }
            }
            ul { class: "list",
                for fact in facts {
                    li { key: "{fact.id}", span { dir: "auto", "{fact.text}" }
                        button { onclick: move |_| after(ui.services().memory.forget_fact(fact.id)), "Forget" }
                    }
                }
            }

            h2 { "Routines" }
            p { class: "hint", "Requests that worked. Asking again skips the thinking when it only opens things." }
            ul { class: "list",
                for routine in routines {
                    li { key: "{routine.id}",
                        span { dir: "auto", "{routine.request}" small { {routine.actions.iter().map(Action::label).collect::<Vec<_>>().join(", ")} } }
                        button { onclick: move |_| after(ui.services().memory.forget_routine(routine.id)), "Forget" }
                    }
                }
            }

            h2 { "Habits" }
            label { class: "switch",
                input { r#type: "checkbox", checked: learns, onchange: move |e| ui.update_settings(|s| s.learn_habits = e.checked()) }
                span { "Learn which apps I use at what time"
                    small { "Records app names and hours only. Never window titles, text or screenshots." }
                }
            }
            button { onclick: move |_| after(ui.services().memory.clear_habits()), "Clear habits" }

            div { class: "danger",
                if is_sure() {
                    p { "This erases every fact, routine and habit. It cannot be undone." }
                    button { onclick: move |_| is_sure.set(false), "Keep them" }
                    button { class: "stop", onclick: move |_| { after(ui.services().memory.forget_everything()); is_sure.set(false); }, "Erase everything" }
                } else {
                    button { onclick: move |_| is_sure.set(true), "Forget everything" }
                }
            }
        }
    }
}
