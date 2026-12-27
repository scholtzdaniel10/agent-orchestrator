use std::cell::Cell;
use std::rc::Rc;

use dioxus::prelude::*;
use legate_core::{JobAccess, JobRecord, JobStatus, JobStepStatus, ProviderId, TerminalInfo};

use super::bot_avatar::{BotAvatar, BotName, BotState, error_text};
use super::rich_text::RichText;
use crate::api;
use crate::logic::agent_deck::is_live;
use crate::logic::agent_tabs::{agent_status_label, status_name, step_word, worker_name};
use crate::logic::job_steps::edited_files_summary;
use crate::state::use_store;

pub fn agent_avatar(status: JobStatus) -> BotState {
    match status {
        JobStatus::Running => BotState::Working,
        JobStatus::Failed => BotState::Error,
        JobStatus::Queued => BotState::Resting,
        JobStatus::Done => BotState::Idle,
    }
}

/// The class that gives an agent's pane and strip its plan's colour.
pub fn by_provider(provider: Option<ProviderId>) -> String {
    provider.map_or_else(String::new, |id| format!("by-{}", id.as_str()))
}

fn log_element(id: &str) -> Option<web_sys::Element> {
    web_sys::window()?.document()?.get_element_by_id(id)
}

fn stick(id: &str) {
    if let Some(element) = log_element(id) {
        element.set_scroll_top(element.scroll_height());
    }
}

fn near_bottom(id: &str) -> bool {
    log_element(id).is_none_or(|element| {
        element.scroll_height() - element.scroll_top() - element.client_height() < 24
    })
}

/// What the pane's header needs. Without the log, so new output does not redraw the buttons.
#[derive(Clone, PartialEq)]
struct Head {
    title: String,
    meta: String,
    status: JobStatus,
    label: &'static str,
    provider: Option<ProviderId>,
    started: bool,
}

fn head_of(job: &JobRecord) -> Head {
    let mut meta = vec![
        job.provider
            .map_or_else(|| "waiting for a worker".into(), worker_name),
        job.job_type.as_str().into(),
        job.access.map_or("read", JobAccess::as_str).into(),
    ];
    meta.extend(job.model.clone());
    Head {
        title: job
            .title
            .clone()
            .unwrap_or_else(|| job.prompt.chars().take(60).collect()),
        meta: meta.join(" · "),
        status: job.status,
        label: agent_status_label(job),
        provider: job.provider,
        started: job.session_id.is_some(),
    }
}

/// One of the Lead's agents: a tile in the pane grid when it has a `seat`, else the whole middle.
#[component]
pub fn AgentPane(
    id: String,
    #[props(default)] seat: Option<usize>,
    #[props(default)] focused: bool,
    #[props(default)] on_activate: Option<Callback>,
    #[props(default)] on_expand: Option<Callback>,
    on_take_over: Callback<(String, TerminalInfo)>,
    on_close: Callback,
) -> Element {
    let store = use_store();
    let mut busy = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let job_id = id.clone();
    let head = use_memo(move || {
        let jobs = store.jobs.read();
        jobs.iter().find(|job| job.id == job_id).map(head_of)
    });
    let Some(head) = head() else {
        return rsx! {
            section { class: "agent-pane",
                p { class: "hint", "This job is no longer available." }
                button { class: "btn btn-quiet", r#type: "button", onclick: move |_| on_close.call(()), "Back" }
            }
        };
    };
    let live = is_live(head.status);
    let tile = seat.is_some();
    let take_title = if !head.started {
        "Take over is possible once the agent has started"
    } else if live {
        "Stop the job and continue its session in a terminal"
    } else {
        "Continue this session in a terminal"
    };
    let mut class = format!("agent-pane {}", by_provider(head.provider));
    if let Some(seat) = seat {
        class.push_str(&format!(" terminal-pane is-tile is-slot-{seat}"));
    }
    if head.status == JobStatus::Running {
        class.push_str(" is-working");
    }
    if focused {
        class.push_str(" is-focused");
    }
    let button = if tile {
        "btn btn-quiet btn-compact"
    } else {
        "btn"
    };
    let status = status_name(head.status);
    let take_id = id.clone();
    let stop_id = id.clone();

    rsx! {
        section {
            class: "{class}",
            style: "--seat: {seat.unwrap_or(0)};",
            aria_label: "Agent: {head.title}",
            onmousedown: move |_| {
                if let Some(activate) = on_activate {
                    activate.call(());
                }
            },
            header { class: "agent-pane-head",
                div { class: "agent-pane-title",
                    if let Some(provider) = head.provider {
                        BotAvatar {
                            bot: BotName::Plan(provider),
                            state: agent_avatar(head.status),
                            size: if tile { 18.0 } else { 22.0 },
                            title: None,
                        }
                    }
                    div { class: "agent-pane-name",
                        strong { title: "{head.title}", "{head.title}" }
                        span { class: "agent-pane-meta", "{head.meta}" }
                    }
                    span { class: "status status-{status}",
                        span { class: "status-dot", aria_hidden: "true" }
                        "{head.label}"
                    }
                }
                div { class: "agent-pane-actions",
                    button {
                        r#type: "button",
                        class: "{button}",
                        disabled: busy() || !head.started,
                        title: "{take_title}",
                        onclick: move |_| {
                            if busy() {
                                return;
                            }
                            busy.set(true);
                            error.set(None);
                            let id = take_id.clone();
                            spawn(async move {
                                match api::take_over_job(&id, 100.0, 30.0).await {
                                    Ok(info) => on_take_over.call((id, info)),
                                    Err(err) => error.set(Some(error_text(&err))),
                                }
                                busy.set(false);
                            });
                        },
                        if busy() { "Opening…" } else { "Take over" }
                    }
                    if live {
                        button {
                            r#type: "button",
                            class: "btn btn-quiet btn-compact",
                            onclick: move |_| {
                                error.set(None);
                                let id = stop_id.clone();
                                spawn(async move {
                                    if let Err(err) = api::cancel_job(&id).await {
                                        error.set(Some(error_text(&err)));
                                    }
                                });
                            },
                            "Stop"
                        }
                    }
                    if let Some(expand) = on_expand {
                        button {
                            r#type: "button",
                            class: "tab-close",
                            title: "Open the whole conversation",
                            aria_label: "Open the whole conversation",
                            onclick: move |_| expand.call(()),
                            "⤢"
                        }
                    }
                    if tile {
                        button {
                            r#type: "button",
                            class: "tab-close",
                            title: "Fold into the strip below. The agent keeps working.",
                            aria_label: "Fold {head.title}",
                            onclick: move |_| on_close.call(()),
                            "–"
                        }
                    } else {
                        button {
                            r#type: "button",
                            class: "btn btn-quiet",
                            onclick: move |_| on_close.call(()),
                            "Back"
                        }
                    }
                }
            }
            if let Some(message) = error.read().clone() {
                p { class: "error-text", role: "alert", "{message}" }
            }
            AgentLog { id: id.clone(), tile: tile }
        }
    }
}

/// The conversation between the Lead and one agent: the task, then what the agent did and said.
#[component]
fn AgentLog(id: String, tile: bool) -> Element {
    let mut store = use_store();
    let job_id = id.clone();
    let job = use_memo(move || {
        let jobs = store.jobs.read();
        jobs.iter().find(|job| job.id == job_id).cloned()
    });
    let stick_to = use_hook(|| Rc::new(Cell::new(true)));
    // The same agent can have a tile and the full view in the page at once.
    let log_id = format!("agent-log-{}-{id}", if tile { "tile" } else { "full" });
    let log_effect = log_id.clone();
    let log_scroll = log_id.clone();
    let stick_effect = stick_to.clone();
    use_effect(move || {
        let _ = job.read();
        if stick_effect.get() {
            stick(&log_effect);
        }
    });
    let shown = job.read();
    let Some(job) = shown.as_ref() else {
        return rsx! {};
    };
    let live = is_live(job.status);
    let who = job.provider.map_or("agent", |id| id.as_str());
    let steps = job.steps.as_deref().unwrap_or(&[]);
    let edits = edited_files_summary(job).filter(|_| !live);
    let change = job
        .change
        .clone()
        .filter(|id| store.changes.read().iter().any(|change| &change.id == id));

    rsx! {
        div {
            id: "{log_id}",
            class: "agent-pane-log",
            onscroll: move |_| stick_to.set(near_bottom(&log_scroll)),
            div { class: "agent-turn is-lead",
                span { class: "agent-turn-who", if job.lead_message.is_some() { "Lead" } else { "You" } }
                p { class: "agent-pane-prompt", "{job.prompt}" }
            }
            div { class: "agent-turn is-worker",
                span { class: "agent-turn-who", "{who}" }
                for step in steps {
                    p {
                        key: "{step.id}",
                        class: match step.status {
                            JobStepStatus::Running => "agent-pane-step is-running",
                            JobStepStatus::Done => "agent-pane-step is-done",
                            JobStepStatus::Failed => "agent-pane-step is-failed",
                        },
                        span { class: "agent-pane-word", "{step_word(step.tool)}" }
                        span { "{step.title}" }
                        if let Some(edit) = &step.edit {
                            span { class: "agent-pane-edit",
                                span { class: "stat-add", "+{edit.added}" }
                                " "
                                span { class: "stat-del", "−{edit.removed}" }
                            }
                        }
                        if step.status == JobStepStatus::Failed {
                            span { class: "agent-pane-failed", "failed" }
                        }
                    }
                }
                if !job.output.is_empty() {
                    div { class: "agent-pane-output",
                        if live {
                            "{job.output}"
                        } else {
                            RichText { text: job.output.clone() }
                        }
                    }
                }
                if job.status == JobStatus::Queued {
                    p { class: "agent-pane-wait", "Waiting for a free worker…" }
                }
                if let Some(message) = &job.error {
                    p { class: "agent-pane-error", "{message}" }
                }
                if let Some(edits) = edits {
                    p { class: "agent-pane-done",
                        if edits.files == 1 { "Edited 1 file " } else { "Edited {edits.files} files " }
                        span { class: "stat-add", "+{edits.added}" }
                        " "
                        span { class: "stat-del", "−{edits.removed}" }
                        if let Some(change) = change {
                            button {
                                class: "btn btn-quiet btn-compact",
                                r#type: "button",
                                onclick: move |_| {
                                    store.selected_change.set(Some(change.clone()));
                                    store.drawer_tab.set("changes".into());
                                    store.drawer_open.set(true);
                                },
                                "Review change"
                            }
                        }
                    }
                }
            }
        }
    }
}
