#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod glass;
mod state;
mod views;
mod voice;

use std::sync::Arc;

use dioxus::desktop::{Config, HotKeyState, LogicalSize, WindowBuilder, use_global_shortcut, window};
use dioxus::prelude::*;

use glass::Shape;
use state::{Services, Ui, View};
use views::{chat::Chat, memory::MemoryView, onboarding::Onboarding, pill::Pill, settings::SettingsView, sidebar::Sidebar};

const STYLE: &str = include_str!("style.css");
const SHORTCUT: &str = "ctrl+shift+space";

fn main() {
    let window = WindowBuilder::new()
        .with_title("Wingsuit")
        .with_inner_size(glass::FULL)
        .with_min_inner_size(LogicalSize::new(360.0, 90.0))
        .with_decorations(false)
        .with_transparent(true);
    let config = Config::new()
        .with_window(window)
        .with_menu(None)
        .with_background_color((0, 0, 0, 0))
        .with_disable_context_menu(true)
        .with_custom_head(format!("<style>{STYLE}</style>"));
    LaunchBuilder::desktop().with_cfg(config).launch(Root);
}

#[component]
fn Root() -> Element {
    let services = use_hook(|| Services::start().map(Arc::new).map_err(|e| format!("{e:#}")));
    use_hook(|| glass::apply(&window()));
    match services {
        Ok(services) => rsx! { Wingsuit { services: Shared(services) } },
        Err(problem) => rsx! {
            div { class: "app", div { class: "fatal glass",
                h1 { "Wingsuit could not start" }
                p { "{problem}" }
                button { class: "primary", onclick: |_| window().close(), "Close" }
            } }
        },
    }
}

/// Services never change, so they always compare equal.
#[derive(Clone)]
struct Shared(Arc<Services>);
impl PartialEq for Shared {
    fn eq(&self, _: &Self) -> bool { true }
}

#[component]
fn Wingsuit(services: Shared) -> Element {
    let mut ui = use_context_provider(|| Ui::new(services.0));
    use_future(move || ui.watch_health());
    use_future(move || ui.watch_habits());
    let shortcut = use_global_shortcut(SHORTCUT, move |state| {
        if state == HotKeyState::Pressed && ui.settings.peek().onboarded { ui.toggle_listening(); }
    });
    use_hook(move || if shortcut.is_err() {
        ui.notice.set(Some("Ctrl+Shift+Space is used by another app, so use the orb to talk.".into()));
    });

    // Step aside while working, so the user can see their apps.
    let mut expanded = use_signal(|| false);
    let is_busy = use_memo(move || ui.live.read().is_some());
    let is_pill = use_memo(move || is_busy() && !expanded());
    let shape = use_memo(move || match (is_pill(), ui.question.read().is_some()) {
        (false, _) => Shape::Full,
        (true, false) => Shape::Pill,
        (true, true) => Shape::PillAsking,
    });
    use_effect(move || glass::resize(&window(), shape()));
    use_effect(move || if !is_busy() { expanded.set(false); });

    rsx! {
        div { class: "lens-defs", dangerous_inner_html: glass::LENS }
        div { class: if is_pill() { "app pill-mode" } else { "app" },
            if is_pill() {
                Pill { on_expand: move |()| expanded.set(true) }
            } else {
                div { class: "titlebar", onmousedown: move |_| window().drag(),
                    div { class: "window-buttons", onmousedown: |e| e.stop_propagation(),
                        button { aria_label: "Minimize", onclick: |_| window().set_minimized(true), "–" }
                        button { aria_label: "Close", onclick: |_| window().close(), "×" }
                    }
                }
                if !ui.settings.read().onboarded {
                    Onboarding {}
                } else {
                    Sidebar {}
                    main {
                        match *ui.view.read() {
                            View::Chat => rsx! { Chat {} },
                            View::Memory => rsx! { MemoryView {} },
                            View::Settings => rsx! { SettingsView {} },
                        }
                    }
                }
                if let Some(notice) = ui.notice.read().clone() {
                    div { class: "notice glass", role: "status",
                        span { "{notice}" }
                        button { aria_label: "Dismiss", onclick: move |_| ui.notice.set(None), "×" }
                    }
                }
            }
        }
    }
}
