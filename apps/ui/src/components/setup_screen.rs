use std::cell::Cell;
use std::rc::Rc;

use dioxus::core::{Runtime, current_scope_id, use_hook_with_cleanup};
use dioxus::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;

use crate::api::{self, TerminalUpdate};
use crate::components::terminal_pane::{PanePlacement, TerminalPane};
use crate::logic::terminal_bus::TerminalBus;
use crate::state::{now_ms, use_subscriptions};
use crate::wire::{Requirement, RequirementId, RequirementState};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Intro,
    Plans,
    Project,
}

/// What a new user needs to know, in the order it happens.
const HOW_IT_WORKS: [(&str, &str); 3] = [
    (
        "You give an order",
        "Tell the Lead what you want. It reads your code and proposes jobs. In Manual mode, nothing starts until you press Run.",
    ),
    (
        "Agents work side by side",
        "Each agent that edits works in its own copy of your project, on the plans you already pay for. Watch them in Jobs.",
    ),
    (
        "You check and merge",
        "Changes shows what each agent did, with the checks Legate ran itself. Merge what you want and discard the rest.",
    ),
];

const FIRST_ORDERS: [&str; 3] = [
    "Explain how this project is put together.",
    "Find a bug and propose a fix.",
    "Add tests for the part that has the fewest.",
];

/// Checks the tools Legate needs. With `intro`, it also says how Legate works first and
/// helps open a project last.
#[component]
pub fn SetupScreen(
    bus: TerminalBus,
    #[props(default)] intro: bool,
    #[props(default)] project: Option<String>,
    #[props(default)] project_error: Option<String>,
    #[props(default)] on_open_project: Callback,
    on_close: Callback,
    on_skip: Callback,
) -> Element {
    let mut step = use_signal(|| if intro { Step::Intro } else { Step::Plans });
    let rows = use_signal(|| None::<Vec<Requirement>>);
    let checked_at = use_signal(|| None::<i64>);
    let checking = use_signal(|| true);
    let mut copied = use_signal(|| None::<RequirementId>);
    let mut sign_ins = use_signal(Vec::<(String, legate_core::TerminalInfo)>::new);
    let mut error = use_signal(|| None::<String>);
    let subscriptions = use_subscriptions();
    let context_status = super::context_settings::use_context_status();
    let scope = current_scope_id();

    use_effect(move || {
        spawn(async move {
            load(rows, checked_at, checking, error).await;
        });
        let subscriptions = subscriptions.clone();
        let runtime = Runtime::current();
        spawn_local(async move {
            let watched = api::watch_terminal_update(move |TerminalUpdate { info, removed }| {
                let found = sign_ins.read().iter().any(|(_, term)| term.id == info.id);
                if !found {
                    return;
                }
                if removed {
                    sign_ins.with_mut(|list| list.retain(|(_, term)| term.id != info.id));
                    runtime.in_scope(scope, || {
                        spawn(async move {
                            load(rows, checked_at, checking, error).await;
                        })
                    });
                    return;
                }
                let exited = info.status == legate_core::TerminalStatus::Exited;
                sign_ins.with_mut(|list| {
                    if let Some(slot) = list.iter_mut().find(|(_, term)| term.id == info.id) {
                        slot.1 = info;
                    }
                });
                if exited {
                    runtime.in_scope(scope, || {
                        spawn(async move {
                            load(rows, checked_at, checking, error).await;
                        })
                    });
                }
            })
            .await;
            if let Ok(subscription) = watched {
                subscriptions.hold(subscription);
            }
        });
    });

    let ready = rows.read().as_ref().is_some_and(|list| can_work(list));
    let ready_flag = use_hook(|| Rc::new(Cell::new(false)));
    // Escape closes Setup, but not halfway through the introduction.
    ready_flag.set(ready && !intro);
    use_hook_with_cleanup(
        move || {
            let on_close = on_close;
            let ready_flag = ready_flag.clone();
            let closure = wasm_bindgen::closure::Closure::wrap(Box::new(
                move |event: web_sys::KeyboardEvent| {
                    if event.key() == "Escape" && ready_flag.get() {
                        event.prevent_default();
                        on_close.call(());
                    }
                },
            ) as Box<dyn FnMut(_)>);
            if let Some(window) = web_sys::window() {
                let _ = window
                    .add_event_listener_with_callback("keydown", closure.as_ref().unchecked_ref());
            }
            Rc::new(closure)
        },
        |closure| {
            if let Some(window) = web_sys::window() {
                let _ = window.remove_event_listener_with_callback(
                    "keydown",
                    closure.as_ref().as_ref().unchecked_ref(),
                );
            }
        },
    );

    let list = rows.read().clone();
    let sign = sign_ins.read().clone();
    let message = error.read().clone();
    let when = checked_at();
    let busy = checking();
    let copied_id = copied();

    rsx! {
        div { class: "setup-screen", role: "dialog", aria_modal: "true", aria_labelledby: "setup-heading", tabindex: "-1",
            div { class: "setup-inner",
                if intro {
                    p { class: "setup-step", {format!("Step {} of 3", step() as usize + 1)} }
                }
                if step() == Step::Intro {
                    h1 { id: "setup-heading", "Welcome to Legate" }
                    p { "One Lead puts your AI plans to work, and you decide what gets merged." }
                    ol { class: "setup-list",
                        for (title, text) in HOW_IT_WORKS {
                            li { class: "setup-row", key: "{title}",
                                span { class: "setup-label", "{title}" }
                                p { class: "setup-note", "{text}" }
                            }
                        }
                    }
                    div { class: "setup-footer",
                        button { class: "btn btn-primary", onclick: move |_| step.set(Step::Plans), "Next: connect your plans" }
                        button { class: "btn btn-quiet", onclick: move |_| on_skip.call(()), "Skip for now" }
                    }
                }
                if step() == Step::Project {
                    h1 { id: "setup-heading", "Open a project" }
                    p { "Pick the folder you want agents to work on. A Git repository works best, because each agent can then get its own copy." }
                    if let Some(message) = project_error {
                        p { class: "setup-error", role: "alert", "{message}" }
                    }
                    div { class: "setup-row",
                        div { class: "setup-row-top",
                            span { class: "setup-label", {project.clone().unwrap_or_else(|| "No project open yet".into())} }
                            if project.is_some() {
                                span { class: "setup-mark is-ready", "Open" }
                            }
                        }
                        div { class: "setup-check",
                            button { class: "btn btn-quiet", onclick: move |_| on_open_project.call(()),
                                if project.is_some() { "Choose another folder" } else { "Choose a folder" }
                            }
                        }
                    }
                    div { class: "setup-row",
                        span { class: "setup-label", "Good first orders for the Lead" }
                        ul { class: "setup-orders",
                            for order in FIRST_ORDERS {
                                li { key: "{order}", "{order}" }
                            }
                        }
                    }
                    div { class: "setup-footer",
                        button { class: "btn btn-primary", disabled: project.is_none(), onclick: move |_| on_close.call(()), "Start using Legate" }
                        button { class: "btn btn-quiet", onclick: move |_| step.set(Step::Plans), "Back" }
                        button { class: "btn btn-quiet", onclick: move |_| on_skip.call(()), "Skip for now" }
                    }
                }
                if step() == Step::Plans {
                h1 { id: "setup-heading", if intro { "Connect your plans" } else { "Set up Legate" } }
                p { "Legate runs your own Claude, Codex and Cursor plans through their official command-line tools." }
                p { "Sign in to each tool here once — Legate never sees your password or token." }
                if let Some(message) = message {
                    p { class: "setup-error", "{message}" }
                }
                if let Some(list) = list {
                    ul { class: "setup-list",
                        for row in list.iter().cloned() {
                            {
                                let sign_id = sign_in_name(row.id);
                                let term = sign_id.and_then(|name| sign.iter().find(|(id, _)| id == name).map(|(_, term)| term.clone()));
                                let row_id = row.id;
                                let command = row.install.command.clone();
                                rsx! {
                                    li { class: "setup-row", key: "{row_id:?}",
                                        div { class: "setup-row-top",
                                            div { class: "setup-row-name",
                                                span { class: "setup-label", "{row.label}" }
                                                if row.need == crate::wire::RequirementNeed::Plan {
                                                    span { class: "setup-tag", "one plan is needed" }
                                                }
                                                if row.need == crate::wire::RequirementNeed::Optional {
                                                    span { class: "setup-tag", "optional" }
                                                }
                                            }
                                            span { class: "setup-mark is-{state_class(row.state)}", "{mark_label(row.state)}" }
                                        }
                                        if let Some(version) = row.version.clone() {
                                            p { class: "setup-version", "{version}" }
                                        }
                                        p { class: "setup-note", "{row.note}" }
                                        if row.state == RequirementState::Missing {
                                            div { class: "setup-install",
                                                div { class: "setup-command",
                                                    code { "{command}" }
                                                    button {
                                                        class: "btn btn-quiet btn-compact",
                                                        onclick: move |_| {
                                                            let command = command.clone();
                                                            let row_id = row_id;
                                                            spawn(async move {
                                                                if copy_text(&command).await {
                                                                    copied.set(Some(row_id));
                                                                }
                                                            });
                                                        },
                                                        if copied_id == Some(row_id) { "Copied" } else { "Copy" }
                                                    }
                                                }
                                                a { class: "setup-link", href: "{row.install.url}", target: "_blank", rel: "noreferrer", "Official page" }
                                                p { class: "hint", "Run this in a terminal, then press Re-check." }
                                            }
                                        }
                                        if row.state == RequirementState::SignedOut && let Some(name) = sign_id {
                                            div { class: "setup-signin",
                                                button {
                                                    class: "btn btn-primary",
                                                    onclick: move |_| {
                                                        let name = name.to_string();
                                                        spawn(async move {
                                                            match api::setup_sign_in(&name).await {
                                                                Ok(info) => {
                                                                    sign_ins.with_mut(|list| list.push((name, info)));
                                                                    error.set(None);
                                                                }
                                                                Err(text) => error.set(Some(text)),
                                                            }
                                                        });
                                                    },
                                                    "Sign in"
                                                }
                                                if let Some(term) = term {
                                                    div { class: "setup-term",
                                                        TerminalPane {
                                                            info: term.clone(),
                                                            heading: None,
                                                            bus: bus.clone(),
                                                            restore: false,
                                                            placement: PanePlacement::Slot(0),
                                                            focused: true,
                                                            focus_nonce: 1,
                                                            own_window: true,
                                                            on_activate: Callback::new(|_| {}),
                                                            on_close: Callback::new(move |_| {
                                                                let id = term.id.clone();
                                                                sign_ins.with_mut(|list| list.retain(|(_, item)| item.id != id));
                                                                spawn(async move { let _ = api::close_terminal(&id).await; });
                                                            }),
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    section { class: "setup-row setup-context", aria_labelledby: "setup-context-title",
                        div { class: "setup-row-top",
                            div { class: "setup-row-name",
                                span { id: "setup-context-title", class: "setup-label", "Keep project context in a private GitHub repo" }
                                span { class: "setup-tag", "optional" }
                            }
                        }
                        p { class: "setup-note", "Scouts note where each project's docs and decisions live, so every agent Legate starts sees them. Skip it by not linking one." }
                        super::context_settings::ContextRepoSetup { status: context_status }
                    }
                    div { class: "setup-check",
                        button {
                            class: "btn btn-quiet",
                            disabled: busy,
                            onclick: move |_| {
                                spawn(async move { load(rows, checked_at, checking, error).await; });
                            },
                            if busy { "Checking…" } else { "Re-check" }
                        }
                        if let Some(when) = when {
                            span { class: "hint", "Last check {clock(when)}" }
                        }
                    }
                    div { class: "setup-footer",
                        if intro {
                            button { class: "btn btn-primary", disabled: !ready, onclick: move |_| step.set(Step::Project), "Next: open a project" }
                            button { class: "btn btn-quiet", onclick: move |_| step.set(Step::Intro), "Back" }
                        } else {
                            button { class: "btn btn-primary", disabled: !ready, onclick: move |_| on_close.call(()), "Start using Legate" }
                        }
                        button { class: "btn btn-quiet", onclick: move |_| on_skip.call(()), "Skip for now" }
                        if !ready {
                            p { class: "hint", "{missing_line(&list)}" }
                        }
                    }
                } else {
                    p { class: "hint", "Checking…" }
                }
                }
            }
        }
    }
}

async fn load(
    mut rows: Signal<Option<Vec<Requirement>>>,
    mut checked_at: Signal<Option<i64>>,
    mut checking: Signal<bool>,
    mut error: Signal<Option<String>>,
) {
    checking.set(true);
    match api::setup_status().await {
        Ok(list) => {
            rows.set(Some(list));
            checked_at.set(Some(now_ms()));
            error.set(None);
        }
        Err(text) => error.set(Some(text)),
    }
    checking.set(false);
}

fn can_work(list: &[Requirement]) -> bool {
    let git = list
        .iter()
        .any(|row| row.id == RequirementId::Git && row.state == RequirementState::Ready);
    let plan = list.iter().any(|row| {
        matches!(
            row.id,
            RequirementId::Claude | RequirementId::Codex | RequirementId::Cursor
        ) && row.state == RequirementState::Ready
    });
    git && plan
}

fn missing_line(list: &[Requirement]) -> &'static str {
    let git = list
        .iter()
        .any(|row| row.id == RequirementId::Git && row.state == RequirementState::Ready);
    let plan = list.iter().any(|row| {
        matches!(
            row.id,
            RequirementId::Claude | RequirementId::Codex | RequirementId::Cursor
        ) && row.state == RequirementState::Ready
    });
    if !git && !plan {
        "Git and at least one plan are needed."
    } else if !git {
        "Git is needed."
    } else {
        "At least one plan is needed."
    }
}

fn mark_label(state: RequirementState) -> &'static str {
    match state {
        RequirementState::Ready => "Ready",
        RequirementState::SignedOut => "Signed out",
        RequirementState::Missing => "Not installed",
    }
}

fn state_class(state: RequirementState) -> &'static str {
    match state {
        RequirementState::Ready => "ready",
        RequirementState::SignedOut => "signed-out",
        RequirementState::Missing => "missing",
    }
}

fn sign_in_name(id: RequirementId) -> Option<&'static str> {
    match id {
        RequirementId::Claude => Some("claude"),
        RequirementId::Codex => Some("codex"),
        RequirementId::Cursor => Some("cursor"),
        RequirementId::Gh => Some("gh"),
        RequirementId::Git => None,
    }
}

/// Local `HH:MM`. `time::UtcOffset::current_local_offset` reads the system clock, which panics
/// in the browser build, so this goes through the same `js_sys::Date` path as the activity log.
fn clock(ms: i64) -> String {
    crate::logic::flow_events::format_hours_minutes(ms)
}

async fn copy_text(text: &str) -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    let clipboard = js_sys::Reflect::get(window.navigator().as_ref(), &"clipboard".into()).ok();
    let Some(clipboard) = clipboard else {
        return false;
    };
    let write = js_sys::Reflect::get(&clipboard, &"writeText".into()).ok();
    let Some(write) = write else { return false };
    let Ok(function) = write.dyn_into::<js_sys::Function>() else {
        return false;
    };
    function.call1(&clipboard, &text.into()).is_ok()
}
