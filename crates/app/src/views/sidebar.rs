use dioxus::prelude::*;

use crate::state::{Ui, View};

#[component]
pub fn Sidebar() -> Element {
    let mut ui = use_context::<Ui>();
    let view = *ui.view.read();
    let current = *ui.current.read();
    let is_online = *ui.online.read();
    let active = |is_active: bool| if is_active { "row active" } else { "row" };
    rsx! {
        nav { class: "sidebar glass",
            button { class: "new", onclick: move |_| ui.new_chat(), "New conversation" }
            div { class: "chats",
                for chat in ui.conversations.read().iter().cloned() {
                    div { key: "{chat.id}", class: active(view == View::Chat && current == Some(chat.id)),
                        button { class: "open", dir: "auto", onclick: move |_| ui.open_chat(chat.id), "{chat.title}" }
                        button { class: "remove", aria_label: "Delete conversation", onclick: move |_| ui.delete_chat(chat.id), "×" }
                    }
                }
            }
            div { class: "foot",
                button { class: active(view == View::Memory), onclick: move |_| ui.view.set(View::Memory), "Memory" }
                button { class: active(view == View::Settings), onclick: move |_| ui.view.set(View::Settings),
                    "Settings"
                    span { class: if is_online { "status on" } else { "status" }, if is_online { "Model ready" } else { "Model offline" } }
                }
            }
        }
    }
}
