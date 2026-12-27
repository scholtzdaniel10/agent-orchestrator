use std::cell::{Cell, RefCell};
use std::rc::Rc;

use dioxus::html::{Key, Modifiers};
use dioxus::prelude::*;
use dioxus::web::WebEventExt;
use legate_core::{
    ApprovalStatus, CursorModels, JobAccess, JobRecord, JobStatus, LeadApproval, LeadMessage,
    LeadMessageKind, LeadMode, LeadRole, LeadStatus, ModelOption, PROVIDERS, PlanStatus,
    ProposalStatus, ProposedJob, ProviderId, is_provider_id, plan_of,
};
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

use super::bot_avatar::{BotAvatar, BotName, BotState, FieldSelect, SelectOption, error_text};
use super::lead_plan::LeadPlan;
use super::rich_text::RichText;
use super::sidebar_menu::{MenuEntry, SidebarMenu};
use super::star::{RayBurst, Star};
use crate::api;
use crate::logic::agent_tabs::{status_name, worker_name};
use crate::logic::job_steps::{edited_files_summary, latest_step_title};
use crate::logic::lead_pick::LeadPick;
use crate::logic::lead_queue::{self, Queued, QueuedImage};
use crate::logic::slash;
use crate::state::{self, use_store};

#[component]
pub fn LeadChat(
    messages: Vec<LeadMessage>,
    jobs: Vec<JobRecord>,
    plans: Option<Vec<PlanStatus>>,
    on_reset: Callback<Option<ProviderId>>,
    on_open_terminal: Callback<ProviderId>,
    on_show_job: Callback<String>,
    on_run_plan: Callback<(String, Vec<ProposedJob>)>,
    settings_nonce: i64,
) -> Element {
    let mut store = use_store();
    // Worktrees with changes still waiting; a plan with two or more can be reviewed together.
    // A popped-out panel has no middle to show the review in.
    let waiting_changes: Vec<String> = if crate::app::query("panel").is_some() {
        Vec::new()
    } else {
        store
            .changes
            .read()
            .iter()
            .filter(|change| !change.files.is_empty())
            .map(|change| change.id.clone())
            .collect()
    };
    let on_review_plan = Callback::new(move |id: String| {
        let nonce = store.open_plan.peek().as_ref().map_or(0, |(_, n)| n + 1);
        store.open_plan.set(Some((id, nonce)));
    });
    let project = store
        .project
        .read()
        .as_ref()
        .map(|p| p.path.clone())
        .unwrap_or_default();
    let mut draft = use_signal(|| {
        crate::logic::project_workspace::read::<String>(&project, "draft").unwrap_or_default()
    });
    let mut draft_project = use_signal(|| project.clone());
    let mut send_error = use_signal(|| None::<String>);
    // Images picked for the next message (pasted, dropped or chosen), shown above the box.
    let mut attached = use_signal(Vec::<api::Attached>::new);
    // Messages typed while the Lead replies, sent in order once it is free.
    let mut queued = use_signal(|| {
        crate::logic::project_workspace::read::<Vec<Queued>>(&project, "queue").unwrap_or_default()
    });
    let mut drop_hover = use_signal(|| false);
    let mut stopping = use_signal(|| false);
    let mut choice = use_signal(|| "auto".to_string());
    let mut plan_error = use_signal(|| None::<String>);
    let mut worker_access = use_signal(|| JobAccess::Read);
    let mut lead_model = use_signal(|| None::<LeadModels>);
    let mut model_error = use_signal(|| None::<String>);
    let mut new_menu = use_signal(|| None::<(f64, f64)>);
    let mut live = use_signal(|| messages.clone());
    let mut seen_props = use_signal(|| messages.clone());
    // The store's own signal: it arrives after the first render.
    let mode_live = store.lead_mode;
    let action_error = use_signal(|| None::<(String, String)>);
    let access_ref = use_hook(|| Rc::new(Cell::new(JobAccess::Read)));
    let choice_ref = use_hook(|| Rc::new(RefCell::new("auto".to_string())));
    let picked = use_hook(|| Rc::new(Cell::new(false)));
    let sending = use_hook(|| Rc::new(Cell::new(false)));
    let send_ticket = use_hook(|| Rc::new(Cell::new(0u64)));
    let dispose_ticket = send_ticket.clone();
    use_drop(move || dispose_ticket.set(dispose_ticket.get().wrapping_add(1)));
    let resetting = use_hook(|| Rc::new(Cell::new(false)));
    let load_ticket = use_hook(|| Rc::new(Cell::new(0u64)));

    if draft_project() != project {
        draft_project.set(project.clone());
        draft.set(
            crate::logic::project_workspace::read::<String>(&project, "draft").unwrap_or_default(),
        );
        queued.set(
            crate::logic::project_workspace::read::<Vec<Queued>>(&project, "queue")
                .unwrap_or_default(),
        );
        sending.set(false);
        send_ticket.set(send_ticket.get().wrapping_add(1));
        send_error.set(None);
        live.set(messages.clone());
        seen_props.set(messages.clone());
    }
    if messages != seen_props() {
        seen_props.set(messages.clone());
        live.set(messages.clone());
    }
    let mut nonce = use_signal(|| settings_nonce);
    if nonce() != settings_nonce {
        nonce.set(settings_nonce);
    }

    {
        let load_ticket = load_ticket.clone();
        let picked = picked.clone();
        let choice_ref = choice_ref.clone();
        let access_ref = access_ref.clone();
        use_effect(move || {
            let fresh = nonce() > 0;
            let ticket = load_ticket.get() + 1;
            load_ticket.set(ticket);
            let picked = picked.clone();
            let choice_ref = choice_ref.clone();
            let plan_ticket = load_ticket.clone();
            spawn(async move {
                match api::lead_choice().await {
                    Ok(plan) => {
                        if plan_ticket.get() != ticket || (picked.get() && !fresh) {
                            return;
                        }
                        let value = plan
                            .map(|id| id.as_str().to_string())
                            .unwrap_or_else(|| "auto".into());
                        *choice_ref.borrow_mut() = value.clone();
                        choice.set(value);
                    }
                    Err(err) => {
                        if plan_ticket.get() == ticket && !picked.get() {
                            plan_error.set(Some(error_text(&err)));
                        }
                    }
                }
            });
            let access_ticket = load_ticket.clone();
            let access_ref = access_ref.clone();
            spawn(async move {
                match api::get_lead_access().await {
                    Ok(access) => {
                        if access_ticket.get() != ticket {
                            return;
                        }
                        access_ref.set(access);
                        worker_access.set(access);
                    }
                    Err(err) => {
                        if access_ticket.get() == ticket {
                            plan_error.set(Some(error_text(&err)));
                        }
                    }
                }
            });
        });
    }

    {
        let model_ticket = use_hook(|| Rc::new(Cell::new(0u64)));
        let model_ticket = model_ticket.clone();
        use_effect(move || {
            let selected = choice();
            let _ = nonce();
            if selected == "auto" {
                return;
            }
            let Some(provider) = ProviderId::parse(&selected) else {
                return;
            };
            let ticket = model_ticket.get() + 1;
            model_ticket.set(ticket);
            let model_ticket = model_ticket.clone();
            spawn(async move {
                match load_lead_models(provider).await {
                    Ok(models) => {
                        if model_ticket.get() == ticket {
                            lead_model.set(Some(models));
                        }
                    }
                    Err(err) => {
                        if model_ticket.get() == ticket {
                            model_error.set(Some(error_text(&err)));
                        }
                    }
                }
            });
        });
    }

    let composer = Composer {
        store,
        draft,
        attached,
        send_error,
        live,
        queued,
        sending: sending.clone(),
        send_ticket: send_ticket.clone(),
    };
    {
        let composer = composer.clone();
        use_effect(move || {
            let busy = live.read().iter().any(|message| {
                message.role == LeadRole::Lead && message.status == LeadStatus::Streaming
            });
            let waiting = !queued.read().is_empty();
            if !waiting || busy || composer.sending.get() || *store.project_switching.read() {
                return;
            }
            let Some(next) = queued.with_mut(|list| lead_queue::take_next(list, false)) else {
                return;
            };
            composer.save_queue();
            send_text(
                &composer,
                next.text.clone(),
                next.images.iter().map(to_attached).collect(),
                Some(next),
            );
        });
    }

    let shown = live.read().clone();
    let mut stamp_sig = use_signal(String::new);
    let stamp = message_stamp(&shown);
    if stamp_sig() != stamp {
        stamp_sig.set(stamp);
    }
    use_effect(move || {
        let _ = stamp_sig();
        scroll_bottom("lead-log");
    });
    // Installed when the log is in the page (an effect can run before it is), again whenever
    // the log is mounted anew.
    let keeper = use_hook(|| Rc::new(RefCell::new(None::<LogKeeper>)));
    let mut search_target = store.lead_search_target;
    use_effect(move || {
        let _ = stamp_sig();
        if let Some(id) = search_target()
            && super::search_dialog::reveal_message(&id)
        {
            search_target.set(None);
        }
    });

    // The commands the CLIs list, asked for again after each reply: a turn is when they are told.
    let replying = use_memo(move || {
        live.read().iter().any(|message| {
            message.role == LeadRole::Lead && message.status == LeadStatus::Streaming
        })
    });
    let commands = use_resource(move || {
        let _ = replying();
        async move { api::lead_commands().await.unwrap_or_default() }
    });
    let mut slash_at = use_signal(|| 0usize);
    let mut slash_closed = use_signal(|| false);
    let slash_names: Vec<String> = if slash_closed() {
        Vec::new()
    } else {
        slash::matches(
            &draft.read(),
            commands.read().as_deref().unwrap_or_default(),
        )
        .into_iter()
        .map(str::to_string)
        .collect()
    };
    let slash_open = !slash_names.is_empty();
    let slash_index = slash_at().min(slash_names.len().saturating_sub(1));
    let pick_command = Callback::new(move |name: String| {
        let text = slash::pick(&name);
        if let Some(project) = store.project.peek().as_ref() {
            crate::logic::project_workspace::write(&project.path, "draft", &text);
        }
        draft.set(text);
        slash_at.set(0);
    });

    let direct = mode_live();
    // The open chat's session is the Claude app's, which never shows turns sent from here. Once
    // dismissed, the note stays away in every chat.
    let mut app_note_hidden = use_signal(app_note_dismissed);
    // A long chat from another app: its size, whether the person already said yes to sending
    // in it (this window, this chat), and whether the "send anyway?" question is up.
    let open_chat = store.chats.read().iter().find(|chat| chat.active).cloned();
    let large_tokens = open_chat.as_ref().and_then(|chat| chat.context_tokens);
    let mut large_confirmed = use_signal(|| None::<String>);
    let mut large_asking = use_signal(|| false);
    let large_gate = crate::logic::large_chat::gate(
        large_tokens,
        store.prefs.read().large_chats,
        open_chat
            .as_ref()
            .is_some_and(|chat| large_confirmed.read().as_deref() == Some(chat.id.as_str())),
    );
    let large_size = large_tokens
        .map(crate::logic::large_chat::tokens_phrase)
        .unwrap_or_default();
    let in_app_chat = store
        .chats
        .read()
        .iter()
        .find(|chat| chat.active && chat.in_claude_app == Some(true))
        .map(|chat| chat.id.clone());
    let lead_streaming = shown
        .iter()
        .any(|message| message.role == LeadRole::Lead && message.status == LeadStatus::Streaming);
    let can_stop = lead_streaming
        || jobs.iter().any(|job| {
            matches!(job.status, JobStatus::Queued | JobStatus::Running)
                && job
                    .lead_message
                    .as_ref()
                    .is_some_and(|id| shown.iter().any(|message| &message.id == id))
        });
    let draft_empty = draft.read().trim().is_empty();
    let no_plan_ready = plans.as_ref().is_some_and(|list| match direct {
        None => !list.iter().any(|plan| plan.available),
        Some(id) => !plan_available(Some(list), id),
    });
    let read_only = large_gate == crate::logic::large_chat::Gate::ReadOnly;
    let send_disabled = (draft_empty && attached.read().is_empty()) || no_plan_ready || read_only;
    let needs_confirm = large_gate == crate::logic::large_chat::Gate::Confirm;
    let show_models = store.prefs.read().cursor_models;
    let model_state = lead_model.read().clone();
    let model_shown = choice() != "auto"
        && model_state
            .as_ref()
            .is_some_and(|model| model.plan.as_str() == choice());
    let model_options = model_options(model_state.as_ref(), &choice(), show_models);
    let effort_options = model_state
        .as_ref()
        .filter(|_| model_shown)
        .map(effort_options)
        .unwrap_or_default();
    let heading = match direct {
        None => "Lead".to_string(),
        Some(id) => format!("Just {}", id.as_str()),
    };
    let avatar = match direct {
        Some(id) => BotName::Plan(id),
        None => BotName::Lead,
    };
    let direct_name = direct.map(|id| id.as_str().to_string()).unwrap_or_default();
    let menu_at = new_menu();
    let plans_for_menu = plans.clone();

    rsx! {
        div { class: "lead-chat",
            div { class: "panel-head",
                div { class: "panel-title",
                    Star { size: 12.0 }
                    BotAvatar {
                        bot: avatar,
                        state: if lead_streaming { BotState::Working } else { BotState::Idle },
                        size: 20.0,
                        title: None,
                    }
                    h2 { id: "lead-heading", "{heading}" }
                }
                div { class: "head-actions",
                    if direct.is_none() {
                        LeadModeControl {}
                    }
                    button {
                        id: "lead-new-chat",
                        r#type: "button",
                        class: "btn btn-quiet",
                        aria_haspopup: "menu",
                        aria_expanded: if menu_at.is_some() { "true" } else { "false" },
                        disabled: lead_streaming,
                        onclick: move |_| {
                            if let Some(rect) = element_rect("lead-new-chat") {
                                new_menu.set(Some((rect.left(), rect.bottom() + 4.0)));
                            }
                        },
                        "New chat ▾"
                    }
                    if let Some((x, y)) = menu_at {
                        SidebarMenu {
                            label: "New chat".to_string(),
                            at: (x, y),
                            entries: new_chat_entries(plans_for_menu.as_deref(), on_reset, mode_live, live, resetting, store),
                            on_close: Callback::new(move |_| new_menu.set(None)),
                        }
                    }
                }
            }
            div { class: "lead-options",
                if let Some(id) = direct {
                    span { class: "hint", title: "Reads the project. No edits, no commands, no delegation.", "read only" }
                    button {
                        r#type: "button",
                        class: "btn btn-quiet",
                        title: "Open {direct_name} in a terminal in this project",
                        onclick: move |_| on_open_terminal.call(id),
                        "Open in terminal"
                    }
                } else {
                    span { class: "lead-option",
                        label { r#for: "lead-plan", "Runs on" }
                        FieldSelect {
                            id: "lead-plan".to_string(),
                            class: "plan-choice".to_string(),
                            title: "Switching plans starts a fresh lead session.".to_string(),
                            value: choice(),
                            disabled: lead_streaming,
                            aria_invalid: plan_error.read().is_some(),
                            aria_describedby: if plan_error.read().is_some() { "lead-plan-error".to_string() } else { String::new() },
                            options: plan_options(plans.as_deref()),
                            on_change: {
                                let choice_ref = choice_ref.clone();
                                let picked = picked.clone();
                                Callback::new(move |next: String| {
                                    let value = if is_provider_id(&next) { next } else { "auto".into() };
                                    let previous = choice_ref.borrow().clone();
                                    picked.set(true);
                                    *choice_ref.borrow_mut() = value.clone();
                                    choice.set(value.clone());
                                    plan_error.set(None);
                                    let choice_ref = choice_ref.clone();
                                    spawn(async move {
                                        let plan = if value == "auto" { None } else { ProviderId::parse(&value) };
                                        let saved = api::set_project_lead(plan).await;
                                        if saved.is_ok() {
                                            store.lead_pick.set(LeadPick::Picked(plan));
                                        }
                                        if let Err(err) = saved
                                            && choice_ref.borrow().as_str() == value
                                        {
                                            *choice_ref.borrow_mut() = previous.clone();
                                            choice.set(previous);
                                            plan_error.set(Some(error_text(&err)));
                                        }
                                    });
                                })
                            },
                        }
                    }
                    if model_shown {
                        span { class: "lead-option",
                            label { r#for: "lead-model", "Model" }
                            FieldSelect {
                                id: "lead-model".to_string(),
                                class: "plan-choice lead-model".to_string(),
                                title: "The lead's own model. Workers keep the model set in Settings.".to_string(),
                                value: model_state.as_ref().and_then(|model| model.value.clone()).unwrap_or_default(),
                                disabled: lead_streaming,
                                options: model_options,
                                on_change: Callback::new(move |next: String| {
                                    let Some(model) = lead_model.read().clone() else { return };
                                    let value = if next.is_empty() { None } else { Some(next) };
                                    let plan = model.plan;
                                    lead_model.set(Some(LeadModels { value: value.clone(), ..model }));
                                    model_error.set(None);
                                    spawn(async move {
                                        if let Err(err) = api::set_lead_model(plan, value.as_deref()).await {
                                            model_error.set(Some(error_text(&err)));
                                        }
                                    });
                                }),
                            }
                        }
                    }
                    if effort_options.len() > 1 {
                        span { class: "lead-option",
                            label { r#for: "lead-effort", "Effort" }
                            FieldSelect {
                                id: "lead-effort".to_string(),
                                class: "plan-choice lead-effort".to_string(),
                                title: "How hard the lead thinks. More effort is slower and uses more of the plan.".to_string(),
                                value: model_state.as_ref().and_then(|model| model.effort.clone()).unwrap_or_default(),
                                disabled: lead_streaming,
                                options: effort_options,
                                on_change: Callback::new(move |next: String| {
                                    let Some(model) = lead_model.read().clone() else { return };
                                    let value = if next.is_empty() { None } else { Some(next) };
                                    let plan = model.plan;
                                    lead_model.set(Some(LeadModels { effort: value.clone(), ..model }));
                                    model_error.set(None);
                                    spawn(async move {
                                        if let Err(err) = api::set_lead_effort(plan, value.as_deref()).await {
                                            model_error.set(Some(error_text(&err)));
                                        }
                                    });
                                }),
                            }
                        }
                    }
                    span { class: "lead-option",
                        label { r#for: "lead-access", "Workers may" }
                        FieldSelect {
                            id: "lead-access".to_string(),
                            class: "plan-choice lead-access".to_string(),
                            value: worker_access().as_str().to_string(),
                            disabled: lead_streaming,
                            options: vec![
                                SelectOption::new("read", "read only"),
                                SelectOption::new("edit", "edit files"),
                                SelectOption::new("full", "do anything"),
                            ],
                            on_change: {
                                let access_ref = access_ref.clone();
                                Callback::new(move |next: String| {
                                    let value = JobAccess::parse(&next).unwrap_or(JobAccess::Read);
                                    let previous = access_ref.get();
                                    access_ref.set(value);
                                    worker_access.set(value);
                                    plan_error.set(None);
                                    let access_ref = access_ref.clone();
                                    spawn(async move {
                                        if let Err(err) = api::set_lead_access(value).await
                                            && access_ref.get() == value
                                        {
                                            access_ref.set(previous);
                                            worker_access.set(previous);
                                            plan_error.set(Some(error_text(&err)));
                                        }
                                    });
                                })
                            },
                        }
                    }
                }
            }
            if let Some(message) = model_error.read().clone() {
                p { class: "error-text", role: "alert", "{message}" }
            }
            if let Some(message) = plan_error.read().clone() {
                p { id: "lead-plan-error", class: "error-text", role: "alert", "{message}" }
            }
            div { id: "lead-log", class: "lead-log", role: "log", aria_live: "polite",
                onmounted: {
                    let keeper = keeper.clone();
                    move |_| *keeper.borrow_mut() = keep_log_place("lead-log")
                },
                if shown.is_empty() {
                    div { class: "empty",
                        RayBurst {}
                        BotAvatar { bot: BotName::Lead, state: BotState::Idle, size: 40.0, title: None }
                        p { class: "hint",
                            if no_plan_ready {
                                "No plan is ready. See Usage in the panel."
                            } else if direct.is_none() {
                                "Ask the lead for something and it will split the work across your plans."
                            } else {
                                "Talk straight to {direct_name}. It can read this project but not change files or run commands. For that, open it in a terminal."
                            }
                        }
                    }
                } else {
                    for message in shown {
                        {message_row(message, jobs.clone(), &waiting_changes, on_show_job, on_run_plan, on_review_plan, action_error)}
                    }
                }
            }
            if read_only {
                div { class: "lead-app-note lead-large-note", role: "note",
                    p { class: "hint",
                        "This chat carries about {large_size}. Large chats from other apps are read-only here (Settings, General). Open it in its own app, or start a new chat."
                    }
                }
            } else if needs_confirm {
                div { class: "lead-app-note lead-large-note", role: "note",
                    p { class: "hint",
                        if large_asking() {
                            "Send anyway? Claude will re-read all {large_size} of this chat, about as much as dozens of ordinary turns."
                        } else {
                            "This chat carries about {large_size}. A message sent from here makes Claude re-read all of it, about as much as dozens of ordinary turns. Replies within a few minutes are cheap."
                        }
                    }
                    if large_asking() {
                        div { class: "lead-app-note-side lead-large-actions",
                            button {
                                class: "btn btn-primary btn-compact",
                                r#type: "button",
                                onclick: {
                                    let composer = composer.clone();
                                    let chat_id = open_chat.as_ref().map(|chat| chat.id.clone());
                                    move |_| {
                                        large_confirmed.set(chat_id.clone());
                                        large_asking.set(false);
                                        launch_send(&composer, lead_streaming);
                                    }
                                },
                                "Send"
                            }
                            button {
                                class: "btn btn-quiet btn-compact",
                                r#type: "button",
                                onclick: move |_| large_asking.set(false),
                                "Cancel"
                            }
                        }
                    }
                }
            }
            if let Some(app_chat) = in_app_chat.filter(|_| !app_note_hidden()) {
                div { class: "lead-app-note", role: "note",
                    p { class: "hint",
                        "The Claude app won't show messages sent from here, but replies here see everything said in the app."
                    }
                    div { class: "lead-app-note-side",
                        button {
                            class: "lead-app-note-close",
                            r#type: "button",
                            aria_label: "Dismiss this note",
                            title: "Dismiss. It won't show again.",
                            onclick: move |_| {
                                hide_app_note();
                                app_note_hidden.set(true);
                            },
                            "×"
                        }
                        button {
                            class: "btn btn-quiet btn-compact",
                            r#type: "button",
                            onclick: move |_| {
                                let id = app_chat.clone();
                                spawn(async move {
                                    if let Err(error) = api::open_chat_in_claude_app(&id).await {
                                        send_error.set(Some(error));
                                    }
                                });
                            },
                            "Open in Claude app"
                        }
                    }
                }
            }
            if !queued.read().is_empty() {
                {queued_list(&composer)}
            }
            if let Some(message) = send_error.read().clone() {
                pre { id: "lead-error", class: "output-error", role: "alert", "{message}" }
            }
            form {
                class: "composer",
                onsubmit: {
                    let composer = composer.clone();
                    move |event| {
                        event.prevent_default();
                        if needs_confirm { large_asking.set(true); } else { launch_send(&composer, lead_streaming); }
                    }
                },
                label { r#for: "lead-input",
                    if direct.is_none() { "Message to the lead" } else { "Message to {direct_name}" }
                }
                div {
                    class: if drop_hover() { "composer-box is-dropping" } else { "composer-box" },
                    ondragover: move |event| {
                        event.prevent_default();
                        if !drop_hover() {
                            drop_hover.set(true);
                        }
                    },
                    ondragleave: move |_| drop_hover.set(false),
                    ondrop: move |event| {
                        event.prevent_default();
                        drop_hover.set(false);
                        let files = event
                            .try_as_web_event()
                            .and_then(|drag| drag.data_transfer())
                            .and_then(|data| data.files());
                        take_images(files, attached, send_error);
                    },
                    if !attached.read().is_empty() {
                        div { class: "composer-images", aria_label: "Images to send",
                            for (index, image) in attached.read().iter().cloned().enumerate() {
                                div { class: "composer-image", key: "{index}-{image.name}",
                                    img { src: "{image.data}", alt: "{image.name}" }
                                    button {
                                        class: "composer-image-remove",
                                        r#type: "button",
                                        aria_label: "Remove {image.name}",
                                        title: "Remove",
                                        onclick: move |_| {
                                            attached.with_mut(|list| {
                                                if index < list.len() {
                                                    list.remove(index);
                                                }
                                            });
                                        },
                                        "×"
                                    }
                                }
                            }
                        }
                    }
                    if slash_open {
                        div { id: "slash-list", class: "slash-list", role: "listbox", aria_label: "Commands",
                            for (index, name) in slash_names.iter().cloned().enumerate() {
                                div {
                                    key: "{name}",
                                    id: "slash-{index}",
                                    class: "side-menu-item",
                                    role: "option",
                                    aria_selected: if index == slash_index { "true" } else { "false" },
                                    // Keeps the caret in the message box.
                                    onmousedown: move |event| event.prevent_default(),
                                    onclick: {
                                        let name = name.clone();
                                        move |_| pick_command.call(name.clone())
                                    },
                                    "/{name}"
                                }
                            }
                        }
                    }
                    textarea {
                        id: "lead-input",
                        aria_autocomplete: "list",
                        aria_controls: if slash_open { "slash-list" } else { "" },
                        aria_activedescendant: if slash_open { "slash-{slash_index}" } else { "" },
                        disabled: read_only,
                        onpaste: move |event| {
                            // Pictures in the clipboard (a screenshot, a copied image) are
                            // attached; text pastes as usual.
                            let files = event
                                .try_as_web_event()
                                .map(|event| event.unchecked_into::<web_sys::ClipboardEvent>())
                                .and_then(|paste| paste.clipboard_data())
                                .and_then(|data| data.files());
                            if files.as_ref().is_some_and(|list| !image_files(list).is_empty()) {
                                event.prevent_default();
                                take_images(files, attached, send_error);
                            }
                        },
                        rows: "3",
                        value: "{draft}",
                        aria_describedby: if send_error.read().is_some() { "lead-error" } else { "" },
                        oninput: move |event| {
                            let text = event.value();
                            if let Some(project) = store.project.read().as_ref() {
                                crate::logic::project_workspace::write(&project.path, "draft", &text);
                            }
                            draft.set(text);
                            slash_at.set(0);
                            slash_closed.set(false);
                        },
                        onkeydown: {
                            let composer = composer.clone();
                            move |event| {
                                if slash_open && event.modifiers().is_empty() {
                                    let count = slash_names.len();
                                    match event.key() {
                                        Key::ArrowDown => slash_at.set((slash_index + 1) % count),
                                        Key::ArrowUp => slash_at.set((slash_index + count - 1) % count),
                                        Key::Enter | Key::Tab => pick_command.call(slash_names[slash_index].clone()),
                                        Key::Escape => slash_closed.set(true),
                                        _ => return,
                                    }
                                    event.prevent_default();
                                    event.stop_propagation();
                                    return;
                                }
                                if event.key() == Key::Enter && event.modifiers().contains(Modifiers::CONTROL) {
                                    event.prevent_default();
                                    if needs_confirm { large_asking.set(true); } else { launch_send(&composer, lead_streaming); }
                                }
                            }
                        },
                    }
                    div { class: "composer-foot",
                        input {
                            id: "lead-attach",
                            class: "composer-attach-input",
                            r#type: "file",
                            accept: "image/png,image/jpeg,image/gif,image/webp",
                            multiple: true,
                            tabindex: "-1",
                            onchange: move |event| {
                                let input = event
                                    .try_as_web_event()
                                    .and_then(|event| event.target())
                                    .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok());
                                if let Some(input) = input {
                                    take_images(input.files(), attached, send_error);
                                    // Let the same picture be chosen again later.
                                    input.set_value("");
                                }
                            },
                        }
                        button {
                            class: "btn btn-quiet composer-attach",
                            r#type: "button",
                            title: "Attach images (or paste or drop them)",
                            aria_label: "Attach images",
                            onclick: move |_| {
                                if let Some(input) = web_sys::window()
                                    .and_then(|window| window.document())
                                    .and_then(|document| document.get_element_by_id("lead-attach"))
                                    .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok())
                                {
                                    input.click();
                                }
                            },
                            svg {
                                width: "14",
                                height: "14",
                                view_box: "0 0 16 16",
                                fill: "none",
                                stroke: "currentColor",
                                stroke_width: "1.4",
                                "aria-hidden": "true",
                                rect { x: "1.5", y: "2.5", width: "13", height: "11", rx: "1.5" }
                                circle { cx: "5.5", cy: "6", r: "1.3" }
                                path { d: "M2 12l4-4 3 3 2-2 3 3" }
                            }
                        }
                        span { class: "composer-hint",
                            if lead_streaming { "Ctrl+Enter to queue" } else { "Ctrl+Enter to send" }
                        }
                        if can_stop {
                            button {
                                class: "btn btn-quiet", r#type: "button",
                                title: "Stop the lead and this chat's jobs",
                                disabled: stopping(),
                                onclick: move |_| {
                                    if stopping() { return; }
                                    stopping.set(true);
                                    let generation = *store.project_request.peek();
                                    let chat_id = store.chats.peek().iter().find(|chat| chat.active).map(|chat| chat.id.clone());
                                    spawn(async move {
                                        let result = api::stop_lead(chat_id.as_deref()).await;
                                        stopping.set(false);
                                        if generation != *store.project_request.peek()
                                            || chat_id.as_ref().is_some_and(|id| !store.chats.peek().iter().any(|chat| chat.active && &chat.id == id))
                                        {
                                            return;
                                        }
                                        match result {
                                            Ok(Some(text)) => {
                                                if draft.peek().trim().is_empty() {
                                                    if let Some(project) = store.project.peek().as_ref() {
                                                        crate::logic::project_workspace::write(&project.path, "draft", &text);
                                                    }
                                                    draft.set(text);
                                                }
                                                send_error.set(None);
                                            }
                                            Ok(None) => {}
                                            Err(err) => send_error.set(Some(error_text(&err))),
                                        }
                                    });
                                },
                                "Stop"
                            }
                        }
                        button {
                            class: "btn btn-primary",
                            r#type: "submit",
                            disabled: send_disabled,
                            title: if lead_streaming { "Send when the lead is free" } else { "" },
                            if lead_streaming { "Queue" } else { "Send" }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn LeadModeControl() -> Element {
    let mut store = use_store();
    let mut confirming = use_signal(|| false);
    let mut saving = use_signal(|| false);
    let selected = store.prefs.read().lead_mode;
    let save = Callback::new(move |mode: LeadMode| {
        if saving() {
            return;
        }
        saving.set(true);
        spawn(async move {
            match api::set_prefs(&serde_json::json!({ "leadMode": mode })).await {
                Ok(prefs) => {
                    store.prefs.set(prefs);
                    if mode == LeadMode::Legit {
                        store.legit_confirmed.set(true);
                    }
                }
                Err(err) => store.error.set(Some(error_text(&err))),
            }
            saving.set(false);
        });
    });
    rsx! {
        div { class: "lead-mode", role: "group", aria_label: "Lead mode",
            for (mode, label) in [(LeadMode::Manual, "Manual"), (LeadMode::Auto, "Auto"), (LeadMode::Legit, "LEG IT!")] {
                button {
                    key: "{label}", r#type: "button", class: "btn btn-quiet",
                    aria_pressed: if selected == mode { "true" } else { "false" },
                    disabled: saving(),
                    onclick: move |_| {
                        if mode == LeadMode::Legit && selected == mode {
                            save.call(LeadMode::Manual);
                        } else if mode == LeadMode::Legit && !*store.legit_confirmed.peek() {
                            confirming.set(true);
                        } else if selected != mode {
                            save.call(mode);
                        }
                    },
                    "{label}"
                }
            }
        }
        if confirming() {
            dialog {
                id: "lead-mode-confirm", class: "new-task lead-mode-confirm",
                aria_labelledby: "lead-mode-title",
                onmounted: move |_| {
                    if let Some(dialog) = web_sys::window()
                        .and_then(|window| window.document())
                        .and_then(|document| document.get_element_by_id("lead-mode-confirm"))
                        .and_then(|element| element.dyn_into::<web_sys::HtmlDialogElement>().ok())
                    {
                        let _ = dialog.show_modal();
                    }
                },
                onkeydown: move |event| {
                    if event.key() == Key::Escape {
                        event.prevent_default();
                        event.stop_propagation();
                        confirming.set(false);
                    }
                },
                h2 { id: "lead-mode-title", "Turn on LEG IT!?" }
                ul {
                    li { "The lead's plans start as soon as it proposes them. Nobody presses Run, up to five plans per message." }
                    li { "Jobs may get full access: they edit files and run commands, each in its own worktree." }
                    li { "Terminals you open skip every prompt (Claude with bypassPermissions, Cursor with --force), in the folder they open in." }
                    li { "The lead reports once, when a check shows the work done, not while it works." }
                }
                p { "Changes from jobs still wait in Changes until you merge them. Press LEG IT! again to turn it off." }
                div { class: "new-task-foot",
                    button { r#type: "button", class: "btn btn-quiet", autofocus: true, onclick: move |_| confirming.set(false), "Cancel" }
                    button { r#type: "button", class: "btn btn-primary",
                        onclick: move |_| {
                            confirming.set(false);
                            save.call(LeadMode::Legit);
                        },
                        "Turn on LEG IT!"
                    }
                }
            }
        }
    }
}

#[derive(Clone)]
struct LeadModels {
    plan: ProviderId,
    options: Vec<ModelOption>,
    value: Option<String>,
    /// The effort levels the plan's CLI lists; empty when it takes none.
    efforts: Vec<String>,
    effort: Option<String>,
}

/// The composer's state, passed to the functions that send or queue its message.
#[derive(Clone)]
struct Composer {
    store: state::Store,
    draft: Signal<String>,
    attached: Signal<Vec<api::Attached>>,
    send_error: Signal<Option<String>>,
    live: Signal<Vec<LeadMessage>>,
    queued: Signal<Vec<Queued>>,
    sending: Rc<Cell<bool>>,
    send_ticket: Rc<Cell<u64>>,
}

impl Composer {
    fn project(&self) -> String {
        self.store
            .project
            .peek()
            .as_ref()
            .map(|p| p.path.clone())
            .unwrap_or_default()
    }

    fn save_queue(&self) {
        crate::logic::project_workspace::write(&self.project(), "queue", &*self.queued.peek());
    }

    /// Put text and images back in the box, after what is typed there now.
    fn restore(&self, text: &str, images: Vec<api::Attached>) {
        let (mut draft, mut attached) = (self.draft, self.attached);
        let restored = crate::logic::project_workspace::restore_failed_draft(&draft.peek(), text);
        crate::logic::project_workspace::write(&self.project(), "draft", &restored);
        draft.set(restored);
        if attached.peek().is_empty() {
            attached.set(images);
        }
    }
}

fn to_attached(image: &QueuedImage) -> api::Attached {
    api::Attached {
        name: image.name.clone(),
        data: image.data.clone(),
    }
}

fn to_queued(image: &api::Attached) -> QueuedImage {
    QueuedImage {
        name: image.name.clone(),
        data: image.data.clone(),
    }
}

/// Send the box's message, or queue it while the Lead is replying.
fn launch_send(composer: &Composer, streaming: bool) {
    let (mut draft, mut attached, mut send_error) =
        (composer.draft, composer.attached, composer.send_error);
    let text = draft();
    let images = attached();
    if *composer.store.project_switching.read() || (text.trim().is_empty() && images.is_empty()) {
        return;
    }
    if streaming || composer.sending.get() {
        let saved = images.iter().map(to_queued).collect();
        let mut queued = composer.queued;
        if queued.with_mut(|list| lead_queue::push(list, &text, saved)) {
            composer.save_queue();
            draft.set(String::new());
            attached.set(Vec::new());
            crate::logic::project_workspace::write(&composer.project(), "draft", &String::new());
            send_error.set(None);
        }
        return;
    }
    draft.set(String::new());
    attached.set(Vec::new());
    crate::logic::project_workspace::write(&composer.project(), "draft", &String::new());
    send_text(composer, text, images, None);
}

/// Send `text` now. A message from the queue goes back to its front when the Lead turned out to
/// be busy; any other failure puts the text back in the box.
fn send_text(
    composer: &Composer,
    text: String,
    images: Vec<api::Attached>,
    from_queue: Option<Queued>,
) {
    let composer = composer.clone();
    let store = composer.store;
    let generation = *store.project_request.read();
    composer.sending.set(true);
    let ticket = composer.send_ticket.get().wrapping_add(1);
    composer.send_ticket.set(ticket);
    let mut send_error = composer.send_error;
    send_error.set(None);
    spawn(async move {
        let result = api::send_lead(&text, &images).await;
        if composer.send_ticket.get() != ticket {
            return;
        }
        // Canceling a folder chooser changes the request generation, but not this send.
        composer.sending.set(false);
        if *store.project_request.read() != generation {
            return;
        }
        match result {
            Ok(message) => {
                let mut live = composer.live;
                live.with_mut(|list| upsert_message(list, message));
            }
            Err(err) => match from_queue {
                Some(item) if lead_queue::lead_was_busy(&err) => {
                    let mut queued = composer.queued;
                    queued.with_mut(|list| lead_queue::put_back(list, item));
                    composer.save_queue();
                }
                _ => {
                    composer.restore(&text, images);
                    send_error.set(Some(error_text(&err)));
                }
            },
        }
    });
}

/// Messages waiting for the Lead, each with Edit (back into the box) and Remove.
fn queued_list(composer: &Composer) -> Element {
    let list = composer.queued.read().clone();
    rsx! {
        ul { class: "lead-queue", aria_label: "Queued messages",
            for item in list {
                {
                    let (edit, remove) = (composer.clone(), composer.clone());
                    let images = item.images.len();
                    let id = item.id;
                    rsx! {
                        li { class: "lead-queued", key: "{id}",
                            span { class: "lead-queued-tag", "Queued" }
                            span { class: "lead-queued-text", title: "{item.text}", "{item.text}" }
                            if images > 0 {
                                span { class: "lead-queued-images",
                                    if images == 1 { "1 image" } else { "{images} images" }
                                }
                            }
                            button {
                                class: "btn btn-quiet btn-compact",
                                r#type: "button",
                                onclick: move |_| {
                                    let mut queued = edit.queued;
                                    if let Some(item) = queued.with_mut(|list| lead_queue::remove(list, id)) {
                                        edit.save_queue();
                                        edit.restore(&item.text, item.images.iter().map(to_attached).collect());
                                    }
                                },
                                "Edit"
                            }
                            button {
                                class: "btn btn-quiet btn-compact",
                                r#type: "button",
                                aria_label: "Remove queued message",
                                onclick: move |_| {
                                    let mut queued = remove.queued;
                                    if queued.with_mut(|list| lead_queue::remove(list, id)).is_some() {
                                        remove.save_queue();
                                    }
                                },
                                "Remove"
                            }
                        }
                    }
                }
            }
        }
    }
}

fn new_chat_entries(
    plans: Option<&[PlanStatus]>,
    on_reset: Callback<Option<ProviderId>>,
    mode_live: Signal<Option<ProviderId>>,
    live: Signal<Vec<LeadMessage>>,
    resetting: Rc<Cell<bool>>,
    store: state::Store,
) -> Vec<MenuEntry> {
    let lead_resetting = resetting.clone();
    let mut entries = vec![menu_entry(
        "Lead chat",
        "The lead splits the work across your plans",
        false,
        Callback::new(move |_| {
            start_chat(
                None,
                on_reset,
                mode_live,
                live,
                lead_resetting.clone(),
                store,
            );
        }),
    )];
    for id in PROVIDERS {
        let ready = plan_available(plans, plan_of(id));
        let title = format!("Talk straight to {}: read only, no delegation", id.as_str());
        let resetting = resetting.clone();
        entries.push(menu_entry(
            &format!("Just {}", id.as_str()),
            &title,
            !ready,
            Callback::new(move |_| {
                start_chat(
                    Some(id),
                    on_reset,
                    mode_live,
                    live,
                    resetting.clone(),
                    store,
                );
            }),
        ));
    }
    entries
}

fn start_chat(
    direct: Option<ProviderId>,
    on_reset: Callback<Option<ProviderId>>,
    mut mode_live: Signal<Option<ProviderId>>,
    mut live: Signal<Vec<LeadMessage>>,
    resetting: Rc<Cell<bool>>,
    mut store: state::Store,
) {
    if resetting.get() {
        return;
    }
    resetting.set(true);
    spawn(async move {
        if let Err(err) = api::reset_lead(direct).await {
            let _ = err;
            resetting.set(false);
            return;
        }
        mode_live.set(direct);
        if let Ok(list) = api::list_lead_messages().await {
            live.set(list);
        } else {
            live.set(Vec::new());
        }
        if let Ok(chats) = api::list_lead_chats().await {
            store.chats.set(chats);
        }
        on_reset.call(direct);
        resetting.set(false);
    });
}

fn menu_entry(label: &str, title: &str, disabled: bool, on_select: Callback) -> MenuEntry {
    MenuEntry {
        label: label.into(),
        on_select: Some(on_select),
        disabled,
        danger: false,
        checked: false,
        shows_check: false,
        heading: false,
        separator: false,
        title: title.into(),
    }
}

#[allow(clippy::too_many_arguments)]
fn message_row(
    message: LeadMessage,
    jobs: Vec<JobRecord>,
    waiting_changes: &[String],
    on_show_job: Callback<String>,
    on_run_plan: Callback<(String, Vec<ProposedJob>)>,
    on_review_plan: Callback<String>,
    mut action_error: Signal<Option<(String, String)>>,
) -> Element {
    let is_user = message.role == LeadRole::User;
    let show_dots = !is_user && message.status == LeadStatus::Streaming && message.text.is_empty();
    let delegated: Vec<JobRecord> = jobs
        .into_iter()
        .filter(|job| job.lead_message.as_deref() == Some(message.id.as_str()))
        .collect();
    let waiting_jobs = delegated
        .iter()
        .filter(|job| job.status == JobStatus::Queued || job.status == JobStatus::Running)
        .count();
    let together = crate::logic::plan_review::plan_changes(&delegated, waiting_changes).len();
    let row_class = if is_user {
        "lead-row lead-row-user"
    } else {
        "lead-row"
    };
    let msg_class = if message.status == LeadStatus::Error {
        "lead-msg lead-msg-error"
    } else if is_user {
        "lead-msg lead-msg-user"
    } else {
        "lead-msg"
    };
    let meta = lead_meta(&message);
    let text = message.text.clone();
    let proposal = message.proposal.clone();
    let show_plan = !is_user
        && proposal
            .as_ref()
            .is_some_and(|item| item.status == ProposalStatus::Waiting)
        && message.status != LeadStatus::Streaming;
    let dismissed = !is_user
        && proposal
            .as_ref()
            .is_some_and(|item| item.status == ProposalStatus::Dismissed);
    let message_id = message.id.clone();
    let images = message
        .extra
        .get(legate_core::images::IMAGES_KEY)
        .and_then(|value| value.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|path| path.as_str().map(str::to_string))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let activity = message
        .extra
        .get("activity")
        .and_then(|value| value.as_str())
        .map(str::to_string);
    let approvals = message.approvals();
    let saved_context = message.saved_context();
    let live = message.status == LeadStatus::Streaming;
    let problem = action_error
        .read()
        .clone()
        .filter(|(id, _)| id == &message_id)
        .map(|(_, text)| text);

    rsx! {
        div { key: "{message_id}", id: "lead-message-{message_id}", class: "{row_class}",
            div { class: "{msg_class}",
                span { class: "lead-meta",
                    if is_user { "You" } else { {meta_line(&meta)} }
                }
                if !images.is_empty() {
                    div { class: "lead-images",
                        for path in images.iter().cloned() {
                            AttachedImage { key: "{path}", path }
                        }
                    }
                }
                div { class: "lead-body",
                    if is_user {
                        "{text}"
                    } else if show_dots {
                        span { class: "dots", aria_hidden: "true",
                            span { class: "dot" }
                            span { class: "dot" }
                            span { class: "dot" }
                        }
                    } else if text.trim() == "Working." {
                        span { class: "lead-working", "Still working…" }
                    } else {
                        RichText { text: text.clone() }
                    }
                }
                if live && !is_user {
                    LeadProgress { key: "progress-{message_id}", activity: activity.clone() }
                }
                for approval in approvals {
                    {approval_card(&message_id, approval, live, action_error)}
                }
                for saved in saved_context {
                    {saved_context_line(&message_id, saved, action_error)}
                }
                if show_plan {
                    if let Some(proposal) = proposal.clone() {
                        LeadPlan {
                            key: "{message_id}",
                            proposal,
                            on_run: Callback::new({
                                let message_id = message_id.clone();
                                move |planned: Vec<ProposedJob>| {
                                    let id = message_id.clone();
                                    on_run_plan.call((id.clone(), planned.clone()));
                                    spawn(async move {
                                        if let Err(err) = api::run_lead_proposal(&id, Some(&planned)).await {
                                            action_error.set(Some((id, error_text(&err))));
                                        }
                                    });
                                }
                            }),
                            on_dismiss: Callback::new({
                                let message_id = message_id.clone();
                                move |_| {
                                    let id = message_id.clone();
                                    spawn(async move {
                                        if let Err(err) = api::dismiss_lead_proposal(&id).await {
                                            action_error.set(Some((id, error_text(&err))));
                                        }
                                    });
                                }
                            }),
                        }
                    }
                }
                if let Some(problem) = problem {
                    p { class: "error-text", role: "alert", "{problem}" }
                }
                if dismissed {
                    p { class: "lead-wait hint", "Plan dismissed. Nothing ran." }
                }
                if proposal.as_ref().is_some_and(|plan| plan.status == ProposalStatus::Stopped) {
                    p { class: "lead-wait hint", "Stopped. Edit your message and send it again." }
                }
                if !is_user && waiting_jobs > 0 && message.status != LeadStatus::Streaming {
                    p { class: "lead-wait hint",
                        "Waiting for {waiting_jobs} job"
                        if waiting_jobs != 1 { "s" }
                        ". The lead will report when they finish."
                    }
                }
                if !delegated.is_empty() {
                    div { class: "lead-delegated",
                        h3 { class: "lead-delegated-title", "Delegated" }
                        div { class: "lead-delegated-list",
                            for job in delegated {
                                {delegated_card(job, on_show_job)}
                            }
                        }
                        if together > 1 && waiting_jobs == 0 {
                            button {
                                r#type: "button",
                                class: "btn btn-primary btn-compact lead-review-plan",
                                onclick: {
                                    let id = message_id.clone();
                                    move |_| on_review_plan.call(id.clone())
                                },
                                "Review {together} worktrees together"
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A decision the turn saved to the project's context, with Undo.
fn saved_context_line(
    message_id: &str,
    saved: legate_core::SavedContext,
    mut action_error: Signal<Option<(String, String)>>,
) -> Element {
    let message_id = message_id.to_string();
    let slug = saved.slug.clone();
    rsx! {
        p { class: "lead-saved-context", key: "{saved.slug}",
            span { "Saved to context: {saved.title}" }
            button {
                r#type: "button",
                class: "btn btn-compact",
                onclick: move |_| {
                    let (id, slug) = (message_id.clone(), slug.clone());
                    spawn(async move {
                        if let Err(err) = api::context_undo(&id, &slug).await {
                            action_error.set(Some((id, error_text(&err))));
                        }
                    });
                },
                "Undo"
            }
        }
    }
}

/// The Lead's CLI asking before it uses a tool (Manual), with Allow and Deny while it waits.
fn approval_card(
    message_id: &str,
    approval: LeadApproval,
    live: bool,
    mut action_error: Signal<Option<(String, String)>>,
) -> Element {
    let waiting = live && approval.status == ApprovalStatus::Waiting;
    let outcome = match approval.status {
        ApprovalStatus::Allowed => "Allowed",
        ApprovalStatus::Denied => "Denied",
        ApprovalStatus::Waiting => "Not answered",
    };
    let approval_id = approval.id.clone();
    let message_id = message_id.to_string();
    let answer = move |allow: bool| {
        let (message_id, approval_id) = (message_id.clone(), approval_id.clone());
        move |_| {
            let (message_id, approval_id) = (message_id.clone(), approval_id.clone());
            spawn(async move {
                if let Err(err) = api::answer_lead_approval(&message_id, &approval_id, allow).await
                {
                    action_error.set(Some((message_id, error_text(&err))));
                }
            });
        }
    };
    rsx! {
        div { key: "{approval.id}", class: "lead-plan-card lead-approval", role: "group",
            aria_label: "Permission request",
            div { class: "lead-plan-row",
                span { class: "lead-plan-title", "Allow {approval.tool}?" }
            }
            p { class: "lead-approval-detail", "{approval.detail}" }
            if waiting {
                div { class: "lead-plan-actions",
                    button { r#type: "button", class: "btn btn-primary", onclick: answer(true), "Allow" }
                    button { r#type: "button", class: "btn btn-quiet", onclick: answer(false), "Deny" }
                }
            } else {
                p { class: "hint", "{outcome}" }
            }
        }
    }
}

fn delegated_card(job: JobRecord, on_show_job: Callback<String>) -> Element {
    let label = format!(
        "Show conversation: {}",
        job.prompt.chars().take(60).collect::<String>()
    );
    let step_title = latest_step_title(&job);
    let edits = edited_files_summary(&job);
    let prompt = job.prompt.clone();
    let provider = job.provider;
    let status = status_name(job.status);
    let id = job.id.clone();
    let meta = delegated_meta(&job);
    let running = job.status == JobStatus::Running;
    rsx! {
        button {
            key: "{id}",
            r#type: "button",
            class: "lead-job-card",
            aria_label: "{label}",
            onclick: move |_| on_show_job.call(id.clone()),
            div { class: "lead-job-card-main",
                if let Some(provider) = provider {
                    BotAvatar {
                        bot: BotName::Plan(provider),
                        state: job_avatar(job.status),
                        size: 20.0,
                        title: Some(provider.as_str().to_string()),
                    }
                }
                span { class: "lead-job-plan",
                    if let Some(provider) = provider { "{worker_name(provider)}" } else { "waiting for a worker" }
                }
                span { class: "status status-{status}",
                    span { class: "status-dot", aria_hidden: "true" }
                    "{status}"
                }
            }
            div { class: "lead-job-card-meta", {meta_line(&meta)} }
            if running {
                if let Some(step_title) = step_title {
                    p { class: "lead-job-step", title: "{step_title}", "{step_title}" }
                }
            }
            if let Some(edits) = edits {
                p { class: "lead-job-edits",
                    {file_sentence(edits.files)}
                    " "
                    span { class: "stat-add", "+{edits.added}" }
                    " "
                    span { class: "stat-del", "−{edits.removed}" }
                }
            }
            p { class: "lead-job-prompt", title: "{prompt}", "{prompt}" }
        }
    }
}

fn file_sentence(files: usize) -> String {
    if files == 1 {
        "Edited 1 file".into()
    } else {
        format!("Edited {files} files")
    }
}

fn lead_meta(message: &LeadMessage) -> Vec<String> {
    let mut parts = Vec::new();
    if message.kind == Some(LeadMessageKind::Report) {
        parts.push("Report".into());
    }
    parts.push("Lead".into());
    if let Some(provider) = message.provider {
        parts.push(provider.as_str().into());
    }
    if let Some(model) = &message.model {
        parts.push(model.clone());
    }
    if message.status == LeadStatus::Streaming {
        parts.push("working…".into());
    }
    parts
}

fn delegated_meta(job: &JobRecord) -> Vec<String> {
    let mut parts = vec![job.job_type.as_str().to_string()];
    if let Some(mark) = access_mark(job) {
        parts.push(mark.into());
    }
    if let Some(reason) = job.reason.as_ref().filter(|reason| !reason.is_empty()) {
        parts.push(reason.clone());
    }
    parts
}

fn access_mark(job: &JobRecord) -> Option<&'static str> {
    if job.access == Some(JobAccess::Full) {
        Some("FULL")
    } else if job.edit == Some(true) || job.access == Some(JobAccess::Edit) {
        Some("EDIT")
    } else {
        None
    }
}

fn meta_line(parts: &[String]) -> Element {
    rsx! {
        for (index, part) in parts.iter().cloned().enumerate() {
            span { key: "{index}", style: "display: contents;",
                if index > 0 {
                    span { class: "meta-sep", " / " }
                }
                span { "{part}" }
            }
        }
    }
}

fn job_avatar(status: JobStatus) -> BotState {
    match status {
        JobStatus::Running => BotState::Working,
        JobStatus::Failed => BotState::Error,
        JobStatus::Queued => BotState::Resting,
        JobStatus::Done => BotState::Idle,
    }
}

fn plan_available(plans: Option<&[PlanStatus]>, id: ProviderId) -> bool {
    plans.is_some_and(|list| list.iter().any(|plan| plan.id == id && plan.available))
}

fn plan_options(plans: Option<&[PlanStatus]>) -> Vec<SelectOption> {
    let mut options = vec![SelectOption::new("auto", "auto")];
    for id in PROVIDERS {
        options.push(
            SelectOption::new(id.as_str(), id.as_str())
                .disabled(!plan_available(plans, plan_of(id))),
        );
    }
    options
}

fn model_options(
    model: Option<&LeadModels>,
    choice: &str,
    show: CursorModels,
) -> Vec<SelectOption> {
    let Some(model) = model else {
        return Vec::new();
    };
    if model.plan.as_str() != choice {
        return Vec::new();
    }
    let mut listed = visible_models(&model.options, model.plan, show);
    if let Some(value) = &model.value
        && !listed.iter().any(|option| &option.id == value)
    {
        listed.push(ModelOption {
            id: value.clone(),
            label: value.clone(),
        });
    }
    let mut options = vec![SelectOption::new("", "as its jobs")];
    for option in listed {
        options.push(SelectOption::new(option.id.clone(), option.label));
    }
    options
}

fn visible_models(
    models: &[ModelOption],
    plan: ProviderId,
    show: CursorModels,
) -> Vec<ModelOption> {
    if plan != ProviderId::Cursor || show == CursorModels::All {
        return models.to_vec();
    }
    models
        .iter()
        .filter(|model| is_cursor_own(&model.id))
        .cloned()
        .collect()
}

fn is_cursor_own(id: &str) -> bool {
    id == "auto"
        || id.starts_with("composer-")
        || id.starts_with("grok-")
        || id.starts_with("cursor-grok-")
}

async fn load_lead_models(provider: ProviderId) -> Result<LeadModels, String> {
    Ok(LeadModels {
        plan: provider,
        options: api::list_models(provider).await?,
        value: api::get_lead_model(provider).await?,
        efforts: api::list_efforts(provider).await?,
        effort: api::get_lead_effort(provider).await?,
    })
}

/// The Effort picker: the CLI's own default, then each level it lists, and a saved one it no
/// longer lists so the choice still shows.
fn effort_options(model: &LeadModels) -> Vec<SelectOption> {
    let mut levels = model.efforts.clone();
    if let Some(saved) = &model.effort
        && !levels.contains(saved)
    {
        levels.push(saved.clone());
    }
    std::iter::once(SelectOption::new("", "CLI default"))
        .chain(
            levels
                .into_iter()
                .map(|level| SelectOption::new(level.clone(), level)),
        )
        .collect()
}

fn upsert_message(list: &mut Vec<LeadMessage>, message: LeadMessage) {
    if let Some(slot) = list.iter_mut().find(|item| item.id == message.id) {
        *slot = message;
    } else {
        list.push(message);
    }
}

fn message_stamp(messages: &[LeadMessage]) -> String {
    let Some(last) = messages.last() else {
        return "0".into();
    };
    format!(
        "{}:{}:{}:{:?}",
        messages.len(),
        last.id,
        last.text.len(),
        last.status
    )
}

/// The pictures the Lead message box takes, as the backend does.
const IMAGE_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];
/// The most images one message carries, and the largest one, as the backend allows.
const MAX_ATTACHED: usize = 6;
const MAX_IMAGE_BYTES: f64 = 10.0 * 1024.0 * 1024.0;

fn image_files(list: &web_sys::FileList) -> Vec<web_sys::File> {
    (0..list.length())
        .filter_map(|index| list.get(index))
        .filter(|file| IMAGE_TYPES.contains(&file.type_().as_str()))
        .collect()
}

/// Reads the pictures among `files` and adds them to the message being written. Says why
/// when something can't come along.
fn take_images(
    files: Option<web_sys::FileList>,
    mut attached: Signal<Vec<api::Attached>>,
    mut send_error: Signal<Option<String>>,
) {
    let Some(list) = files else {
        return;
    };
    let images = image_files(&list);
    if images.is_empty() {
        if list.length() > 0 {
            send_error.set(Some(
                "Only PNG, JPEG, GIF and WebP pictures can be attached.".to_string(),
            ));
        }
        return;
    }
    spawn(async move {
        for file in images {
            if attached.peek().len() >= MAX_ATTACHED {
                send_error.set(Some(format!(
                    "At most {MAX_ATTACHED} images go with one message."
                )));
                break;
            }
            let name = file.name();
            if file.size() > MAX_IMAGE_BYTES {
                send_error.set(Some(format!("{name} is larger than 10 MB.")));
                continue;
            }
            match read_data_url(&file).await {
                Some(data) => attached.with_mut(|list| list.push(api::Attached { name, data })),
                None => send_error.set(Some(format!("{name} could not be read."))),
            }
        }
    });
}

async fn read_data_url(file: &web_sys::File) -> Option<String> {
    let reader = web_sys::FileReader::new().ok()?;
    let loaded = js_sys::Promise::new(&mut |resolve, reject| {
        reader.set_onload(Some(&resolve));
        reader.set_onerror(Some(&reject));
    });
    reader.read_as_data_url(file).ok()?;
    wasm_bindgen_futures::JsFuture::from(loaded).await.ok()?;
    reader.result().ok()?.as_string()
}

/// Under a reply that is still coming: how long it has been running and the step it is on
/// ("Read src/app.rs"), so a turn busy with tools does not look stuck.
#[component]
fn LeadProgress(activity: Option<String>) -> Element {
    let started = use_hook(js_sys::Date::now);
    let mut now = use_signal(js_sys::Date::now);
    use_future(move || async move {
        loop {
            gloo_timers::future::TimeoutFuture::new(1_000).await;
            now.set(js_sys::Date::now());
        }
    });
    let seconds = ((now() - started) / 1000.0).max(0.0) as u64;
    let elapsed = format!("{}:{:02}", seconds / 60, seconds % 60);
    rsx! {
        div { class: "lead-progress", role: "status", aria_live: "off",
            span { class: "lead-progress-spinner", aria_hidden: "true" }
            span { class: "lead-progress-time", "Working · {elapsed}" }
            if let Some(step) = activity {
                span { class: "lead-progress-step", title: "{step}", "{step}" }
            }
        }
    }
}

/// An image attached to a sent message, loaded from Legate's attachments.
#[component]
fn AttachedImage(path: String) -> Element {
    let shown = path.clone();
    let url = use_resource(move || {
        let path = shown.clone();
        async move { api::read_attachment(&path).await }
    });
    let name = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path.as_str())
        .to_string();
    match url.read().as_ref() {
        Some(Ok(src)) => rsx! {
            img { class: "lead-image", src: "{src}", alt: "Attached image {name}", title: "{name}" }
        },
        Some(Err(_)) => rsx! {
            span { class: "lead-image is-missing", title: "{path}", "Image no longer there" }
        },
        None => rsx! {
            span { class: "lead-image is-loading", aria_label: "Loading image" }
        },
    }
}

/// Remembers, in this computer's storage, that the Claude app note was dismissed.
const APP_NOTE_KEY: &str = "orch.claudeAppNote";

fn app_note_dismissed() -> bool {
    web_sys::window()
        .and_then(|window| window.local_storage().ok().flatten())
        .and_then(|storage| storage.get_item(APP_NOTE_KEY).ok().flatten())
        .as_deref()
        == Some("dismissed")
}

fn hide_app_note() {
    if let Some(storage) =
        web_sys::window().and_then(|window| window.local_storage().ok().flatten())
    {
        let _ = storage.set_item(APP_NOTE_KEY, "dismissed");
    }
}

fn scroll_bottom(id: &str) {
    let Some(element) = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.get_element_by_id(id))
    else {
        return;
    };
    element.set_scroll_top(element.scroll_height());
}

/// Where the reader is in the Lead log: at the end, or with `anchor` (the first message in
/// view) `offset` px below the log's top edge.
struct LogPlace {
    pinned: Cell<bool>,
    size: Cell<(i32, i32)>,
    anchor: RefCell<Option<(web_sys::Element, f64)>>,
}

/// Keeps the Lead log's place when its box changes size. Dragging the window across monitors
/// with different scaling resizes the page many times a second, a panel moves to a dock, the
/// window is resized: each reflow moved the text under the reader. Now a log at its end stays
/// at its end, and one scrolled back keeps the same message at the same height.
///
/// Two triggers put the reader back: the window's own resize event, which arrives while a
/// window is still being dragged, and a resize observer on the log for changes that are not
/// the window's (a panel moved or resized). The observer alone only ran once the drag ended.
struct LogKeeper {
    log: web_sys::Element,
    observer: super::flow_view::JsResizeObserver,
    on_resize: Closure<dyn FnMut()>,
    on_scroll: Closure<dyn FnMut()>,
}

impl Drop for LogKeeper {
    fn drop(&mut self) {
        self.observer.disconnect();
        let _ = self
            .log
            .remove_event_listener_with_callback("scroll", self.on_scroll.as_ref().unchecked_ref());
        if let Some(window) = web_sys::window() {
            let _ = window.remove_event_listener_with_callback(
                "resize",
                self.on_resize.as_ref().unchecked_ref(),
            );
        }
    }
}

fn log_size(log: &web_sys::Element) -> (i32, i32) {
    (log.client_width(), log.client_height())
}

/// Notes where the reader is after a scroll. A scroll the browser made while the box was
/// changing size (it clamps the position) is not the reader's, so it is skipped until the
/// resize has been handled.
fn note_place(log: &web_sys::Element, place: &LogPlace) {
    if log_size(log) != place.size.get() {
        return;
    }
    let pinned = crate::logic::log_place::at_end(
        f64::from(log.scroll_top()),
        f64::from(log.scroll_height()),
        f64::from(log.client_height()),
    );
    place.pinned.set(pinned);
    if pinned {
        *place.anchor.borrow_mut() = None;
        return;
    }
    let top = log.get_bounding_client_rect().top();
    let anchor = std::iter::successors(log.first_element_child(), |child| {
        child.next_element_sibling()
    })
    .find(|child| child.get_bounding_client_rect().bottom() > top)
    .map(|child| {
        let offset = child.get_bounding_client_rect().top() - top;
        (child, offset)
    });
    *place.anchor.borrow_mut() = anchor;
}

/// Puts the reader back after the log's box changed size.
fn restore_place(log: &web_sys::Element, place: &LogPlace) {
    place.size.set(log_size(log));
    if place.pinned.get() {
        log.set_scroll_top(log.scroll_height());
        return;
    }
    if let Some((anchor, offset)) = place.anchor.borrow().as_ref()
        && anchor.is_connected()
    {
        let now = anchor.get_bounding_client_rect().top() - log.get_bounding_client_rect().top();
        log.set_scroll_top(log.scroll_top() + (now - offset).round() as i32);
    }
}

fn keep_log_place(id: &str) -> Option<LogKeeper> {
    let log = web_sys::window()?.document()?.get_element_by_id(id)?;
    let place = Rc::new(LogPlace {
        pinned: Cell::new(true),
        size: Cell::new(log_size(&log)),
        anchor: RefCell::new(None),
    });
    let on_scroll = {
        let log = log.clone();
        let place = place.clone();
        Closure::wrap(Box::new(move || note_place(&log, &place)) as Box<dyn FnMut()>)
    };
    let on_resize = {
        let log = log.clone();
        let place = place.clone();
        Closure::wrap(Box::new(move || restore_place(&log, &place)) as Box<dyn FnMut()>)
    };
    log.add_event_listener_with_callback("scroll", on_scroll.as_ref().unchecked_ref())
        .ok()?;
    web_sys::window()?
        .add_event_listener_with_callback("resize", on_resize.as_ref().unchecked_ref())
        .ok()?;
    let observer = super::flow_view::JsResizeObserver::new(on_resize.as_ref().unchecked_ref());
    observer.observe(&log);
    Some(LogKeeper {
        log,
        observer,
        on_resize,
        on_scroll,
    })
}

fn element_rect(id: &str) -> Option<web_sys::DomRect> {
    let element = web_sys::window()?.document()?.get_element_by_id(id)?;
    Some(element.get_bounding_client_rect())
}
