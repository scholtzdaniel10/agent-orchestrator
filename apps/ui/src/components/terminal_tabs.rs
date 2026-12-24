use dioxus::prelude::*;
use legate_core::{ChangeSet, ProviderId, TerminalInfo, TerminalProvider, TerminalStatus};

use crate::api;
use crate::components::bot_avatar::{BotAvatar, BotName, BotState};
use crate::logic::layout::{PaneLayoutId, pane_grid};
use crate::logic::worktree_label::{NamedChange, terminal_display_title};

#[derive(Clone, PartialEq)]
pub struct ReviewTab {
    pub label: String,
    pub active: bool,
    pub on_toggle: Callback,
}

/// The file picked in the Files panel, shown in the middle.
#[derive(Clone, PartialEq)]
pub struct FileTab {
    pub label: String,
    pub path: String,
    pub active: bool,
    pub on_select: Callback,
    pub on_close: Callback,
}

#[derive(Clone, PartialEq)]
pub struct AgentTab {
    pub id: String,
    pub label: String,
    pub status: String,
    pub provider: Option<ProviderId>,
    pub avatar: BotState,
}

#[derive(Clone, PartialEq)]
pub struct AgentTabs {
    pub items: Vec<AgentTab>,
    pub active: Option<String>,
    pub on_select: Callback<String>,
    pub on_close: Callback<String>,
}

#[component]
pub fn TerminalTabs(
    terminals: Vec<TerminalInfo>,
    changes: Vec<ChangeSet>,
    project: String,
    active: String,
    pane_layout: String,
    opening: bool,
    on_select: Callback<(String, String)>,
    on_close: Callback<String>,
    on_open: Callback<String>,
    on_pane_layout: Callback<String>,
    review: Option<ReviewTab>,
    agents: Option<AgentTabs>,
    #[props(default)] file: Option<FileTab>,
) -> Element {
    let mut seen_project = use_signal(String::new);
    if !project.is_empty() && seen_project() != project {
        seen_project.set(project.clone());
        spawn(async move {
            let _ = api::restore_terminals(80.0, 24.0).await;
        });
    }
    let named: Vec<NamedChange> = changes
        .iter()
        .map(|change| NamedChange {
            id: change.id.clone(),
            name: change.name.clone(),
        })
        .collect();
    let tab_ids: Vec<String> = terminals.iter().map(|term| term.id.clone()).collect();
    let review_on = review.as_ref().is_some_and(|item| item.active);
    let agent_on = agents.as_ref().and_then(|item| item.active.clone());
    let file_on = file.as_ref().is_some_and(|item| item.active);

    rsx! {
        div { class: "tab-bar",
            div { class: "tab-scroll", role: "tablist", aria_label: "Terminals",
                for (index, info) in terminals.iter().cloned().enumerate() {
                    {
                        let heading = terminal_display_title(&info.title, info.change.as_deref(), &named);
                        let selected = info.id == active && !review_on && agent_on.is_none() && !file_on;
                        let id = info.id.clone();
                        let close_id = id.clone();
                        let heading_label = heading.clone();
                        let next_right = tab_ids.get(index + 1).cloned();
                        let next_left = index.checked_sub(1).and_then(|slot| tab_ids.get(slot).cloned());
                        rsx! {
                            div { class: if selected { "tab-item is-selected" } else { "tab-item" }, key: "{id}",
                                button {
                                    id: "worker-tab-{id}",
                                    class: "tab",
                                    role: "tab",
                                    aria_selected: "{selected}",
                                    onclick: move |_| on_select.call((id.clone(), "click".into())),
                                    onkeydown: move |event| {
                                        let key = event.key().to_string();
                                        if key != "ArrowLeft" && key != "ArrowRight" {
                                            return;
                                        }
                                        let next = if key == "ArrowRight" { next_right.clone() } else { next_left.clone() };
                                        if let Some(term) = next {
                                            on_select.call((term, "arrow".into()));
                                        }
                                    },
                                    if info.provider != TerminalProvider::Shell {
                                        BotAvatar {
                                            bot: bot_of(info.provider),
                                            state: avatar_of(info.status),
                                            size: 16.0,
                                            title: None,
                                        }
                                    }
                                    span { class: "tab-label", "{heading}" }
                                }
                                button {
                                    class: "tab-close",
                                    aria_label: "Close {heading_label}",
                                    onclick: move |_| on_close.call(close_id.clone()),
                                    "×"
                                }
                            }
                        }
                    }
                }
                if let Some(agents) = agents.clone() {
                    for agent in agents.items.iter().cloned() {
                        {
                            let id = agent.id.clone();
                            let close_id = id.clone();
                            let on = agents.active.as_deref() == Some(id.as_str());
                            rsx! {
                                div { class: if on { "tab-item tab-agent is-selected" } else { "tab-item tab-agent" }, key: "{id}",
                                    button {
                                        class: "tab",
                                        title: "{agent.label} · {agent.status}",
                                        onclick: move |_| agents.on_select.call(id.clone()),
                                        if let Some(provider) = agent.provider {
                                            BotAvatar { bot: BotName::Plan(provider), state: agent.avatar, size: 16.0, title: None }
                                        }
                                        span { class: "tab-label", "{agent.label}" }
                                    }
                                    button {
                                        class: "tab-close",
                                        aria_label: "Close {agent.label}",
                                        onclick: move |_| agents.on_close.call(close_id.clone()),
                                        "×"
                                    }
                                }
                            }
                        }
                    }
                }
                if let Some(file) = file.clone() {
                    div { class: if file.active { "tab-item tab-file is-selected" } else { "tab-item tab-file" }, key: "file-{file.path}",
                        button {
                            class: "tab",
                            role: "tab",
                            aria_selected: "{file.active}",
                            title: "{file.path}",
                            onclick: move |_| file.on_select.call(()),
                            span { class: "tab-label", "{file.label}" }
                        }
                        button {
                            class: "tab-close",
                            aria_label: "Close {file.label}",
                            onclick: move |_| file.on_close.call(()),
                            "×"
                        }
                    }
                }
            }
            div { class: "tab-actions",
                if let Some(review) = review.clone() {
                    button {
                        class: if review.active { "tab tab-review is-selected" } else { "tab tab-review" },
                        onclick: move |_| review.on_toggle.call(()),
                        span { class: "tab-label", "{review.label}" }
                    }
                }
                for id in [ProviderId::Claude, ProviderId::Codex, ProviderId::Cursor, ProviderId::Grok] {
                    button {
                        class: "btn btn-quiet tab-new",
                        disabled: opening,
                        aria_label: "New {worker_label(id)} terminal",
                        title: "New {worker_label(id)} terminal",
                        onclick: move |_| on_open.call(id.as_str().into()),
                        BotAvatar { bot: BotName::Plan(id), state: BotState::Idle, size: 16.0, title: None }
                        span { class: "tab-new-plus", "+" }
                        span { class: "tab-new-label", "{worker_label(id)}" }
                    }
                }
                div { class: "pane-layout-picker", role: "radiogroup", aria_label: "Panes",
                    span { class: "pane-layout-label", aria_hidden: "true", "Panes" }
                    for layout in PaneLayoutId::ALL {
                        {
                            let on = layout.as_str() == pane_layout;
                            let (cols, rows) = pane_grid(layout);
                            rsx! {
                                button {
                                    key: "{layout.as_str()}",
                                    class: if on { "pane-pic is-selected" } else { "pane-pic" },
                                    r#type: "button",
                                    role: "radio",
                                    aria_checked: "{on}",
                                    aria_label: "{layout.label()}",
                                    title: "{layout.label()}",
                                    onclick: move |_| on_pane_layout.call(layout.as_str().to_string()),
                                    if layout == PaneLayoutId::Auto {
                                        span { class: "pane-pic-auto", aria_hidden: "true", "Auto" }
                                    } else {
                                        span {
                                            class: "pane-pic-grid",
                                            aria_hidden: "true",
                                            style: "grid-template-columns: repeat({cols}, 1fr); grid-template-rows: repeat({rows}, 1fr);",
                                            for cell in 0..cols * rows {
                                                span { key: "{cell}" }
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
    }
}

fn worker_label(id: ProviderId) -> &'static str {
    match id {
        ProviderId::Claude => "Claude",
        ProviderId::Codex => "Codex",
        ProviderId::Cursor => "Cursor",
        ProviderId::Grok => "Grok",
        ProviderId::Local => "Local",
    }
}

fn bot_of(provider: TerminalProvider) -> BotName {
    match provider {
        TerminalProvider::Claude => BotName::Plan(ProviderId::Claude),
        TerminalProvider::Codex => BotName::Plan(ProviderId::Codex),
        TerminalProvider::Cursor => BotName::Plan(ProviderId::Cursor),
        TerminalProvider::Grok => BotName::Plan(ProviderId::Grok),
        TerminalProvider::Local => BotName::Plan(ProviderId::Local),
        TerminalProvider::Shell => BotName::Plan(ProviderId::Local),
    }
}

fn avatar_of(status: TerminalStatus) -> BotState {
    match status {
        TerminalStatus::Sleeping => BotState::Resting,
        TerminalStatus::Exited => BotState::Error,
        TerminalStatus::Running => BotState::Idle,
    }
}
