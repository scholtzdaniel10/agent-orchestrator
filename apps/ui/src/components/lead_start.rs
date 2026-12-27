use dioxus::prelude::*;
use legate_core::{PROVIDERS, ProviderId};

use super::bot_avatar::{BotAvatar, BotName, BotState, error_text};
use super::star::Star;
use crate::api;
use crate::app::plan_bar_label;
use crate::logic::lead_pick::LeadPick;
use crate::state::use_store;

pub fn lead_name(plan: Option<ProviderId>) -> &'static str {
    match plan {
        None => "Auto",
        Some(ProviderId::Claude) => "Claude",
        Some(ProviderId::Codex) => "Codex",
        Some(ProviderId::Cursor) => "Cursor",
        Some(ProviderId::Grok) => "Grok",
        Some(ProviderId::Local) => "Local",
    }
}

/// Asks who leads this project. Shown over the map on a clean start, and again on "Change".
#[component]
pub fn LeadStart(on_picked: Callback) -> Element {
    let mut store = use_store();
    let mut busy = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let usual = use_resource(api::get_lead_plan);
    let current = match *store.lead_pick.read() {
        LeadPick::Picked(plan) => Some(plan),
        _ => None,
    };
    // Before the first pick, mark the default from Settings.
    let marked = current.or_else(|| usual.read().as_ref().and_then(|plan| plan.clone().ok()));
    let mut pick = move |plan: Option<ProviderId>| {
        if busy() {
            return;
        }
        busy.set(true);
        spawn(async move {
            match api::set_project_lead(plan).await {
                Ok(()) => {
                    store.lead_pick.set(LeadPick::Picked(plan));
                    store.lead_repick.set(false);
                    store.settings_nonce.with_mut(|nonce| *nonce += 1);
                    on_picked.call(());
                }
                Err(err) => {
                    error.set(Some(error_text(&err)));
                    busy.set(false);
                }
            }
        });
    };
    let plans = store.plans.read();
    let now = *store.now.read();
    let shows = store.prefs.read().usage_shows;
    let choices: Vec<(Option<ProviderId>, String, bool)> =
        std::iter::once((None, "best plan free".to_string(), true))
            .chain(PROVIDERS.into_iter().filter_map(|id| {
                let Some(plan) = plans
                    .as_ref()
                    .map(|list| list.iter().find(|plan| plan.id == id))
                else {
                    return (id != ProviderId::Local).then(|| (Some(id), "checking…".into(), true));
                };
                let ready = plan.is_some_and(|plan| plan.available);
                // The local model is optional: offer it only where it runs.
                if id == ProviderId::Local && !ready {
                    return None;
                }
                let note = plan.map_or_else(
                    || "not found".to_string(),
                    |plan| {
                        let (text, _) = plan_bar_label(plan, now, shows);
                        text.trim_start_matches(id.as_str()).trim().to_string()
                    },
                );
                Some((Some(id), note, ready))
            }))
            .collect();

    rsx! {
            h2 { class: "campaign-title", "Pick your Lead." }
            p { class: "workspace-empty-copy", "It plans the work and opens agents here, where you can watch, stop or take over each one. Change it any time." }
            div { class: "lead-start-choices", role: "group", aria_label: "Lead",
                for (index, (plan, note, ready)) in choices.into_iter().enumerate() {
                    button {
                        key: "{lead_name(plan)}",
                        r#type: "button",
                        class: format!(
                            "lead-choice {}{}{}",
                            super::agent_pane::by_provider(plan),
                            if marked == Some(plan) { " is-marked" } else { "" },
                            if ready { "" } else { " is-off" },
                        ),
                        style: "--seat: {index};",
                        disabled: busy(),
                        aria_pressed: "{current == Some(plan)}",
                        title: if ready { "Lead with {lead_name(plan)}" } else { "Set up {lead_name(plan)}" },
                        onclick: move |_| {
                            if ready {
                                pick(plan);
                            } else {
                                store.setup_open.set(true);
                            }
                        },
                        if let Some(id) = plan {
                            BotAvatar { bot: BotName::Plan(id), state: if ready { BotState::Idle } else { BotState::Resting }, size: 30.0, title: None }
                        } else {
                            span { class: "lead-choice-auto", aria_hidden: "true", Star { size: 26.0 } }
                        }
                        strong { "{lead_name(plan)}" }
                        span { class: "lead-choice-note", "{note}" }
                    }
                }
            }
            if let Some(message) = error.read().clone() {
                p { class: "error-text", role: "alert", "{message}" }
            }
            if current.is_some() {
                button {
                    r#type: "button",
                    class: "btn btn-quiet btn-compact",
                    onclick: move |_| store.lead_repick.set(false),
                    "Keep {lead_name(current.flatten())}"
                }
            }
    }
}
