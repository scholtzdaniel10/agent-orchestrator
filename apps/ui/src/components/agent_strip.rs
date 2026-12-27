use dioxus::prelude::*;

use super::agent_pane::{agent_avatar, by_provider};
use super::bot_avatar::{BotAvatar, BotName};
use crate::logic::agent_deck::{AgentCard, checks_word, is_live};
use crate::logic::agent_tabs::status_name;
use crate::state::{edit_deck, use_store};

/// The Lead's folded agents, one chip each: what it did, and a click to read the conversation.
#[component]
pub fn AgentStrip(
    cards: Vec<AgentCard>,
    active: Option<String>,
    on_open: Callback<AgentCard>,
) -> Element {
    let store = use_store();
    let clear = move |ids: Vec<String>| edit_deck(store, |memory| memory.cleared.extend(ids));
    let done: Vec<String> = cards
        .iter()
        .filter(|card| !is_live(card.status))
        .map(|card| card.id.clone())
        .collect();
    rsx! {
        div { class: "agent-strip", role: "group", aria_label: "Folded agents",
            div { class: "agent-strip-scroll",
                for (index, card) in cards.into_iter().enumerate() {
                    {
                        let on = active.as_deref() == Some(card.id.as_str());
                        let checks = card.change.as_ref().and_then(|id| {
                            store.changes.read().iter().find(|change| &change.id == id).and_then(checks_word)
                        });
                        let clear_id = card.id.clone();
                        let title = card.title.clone();
                        let live = is_live(card.status);
                        let hint = if live { "Open its pane again" } else { "Read the conversation" };
                        let open = card.clone();
                        rsx! {
                            div {
                                key: "{card.id}",
                                class: format!(
                                    "agent-chip is-{} {}{}",
                                    status_name(card.status),
                                    by_provider(card.provider),
                                    if on { " is-selected" } else { "" },
                                ),
                                style: "--seat: {index.min(8)};",
                                button {
                                    r#type: "button",
                                    class: "agent-chip-open",
                                    title: "{title} · {hint}",
                                    aria_pressed: "{on}",
                                    onclick: move |_| on_open.call(open.clone()),
                                    if let Some(provider) = card.provider {
                                        BotAvatar { bot: BotName::Plan(provider), state: agent_avatar(card.status), size: 16.0, title: None }
                                    }
                                    span { class: "agent-chip-title", "{title}" }
                                    if let Some(edits) = card.edits {
                                        span { class: "agent-chip-edits",
                                            span { class: "stat-add", "+{edits.added}" }
                                            " "
                                            span { class: "stat-del", "−{edits.removed}" }
                                        }
                                    }
                                    if let Some((word, bad)) = checks {
                                        span { class: if bad { "agent-chip-word is-bad" } else { "agent-chip-word" }, "{word}" }
                                    } else {
                                        span { class: "agent-chip-word", "{card.label}" }
                                    }
                                }
                                if !live {
                                    button {
                                        r#type: "button",
                                        class: "tab-close",
                                        title: "Clear from this strip. The job stays in Jobs.",
                                        aria_label: "Clear {title}",
                                        onclick: move |_| clear(vec![clear_id.clone()]),
                                        "×"
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if done.len() > 1 {
                button {
                    r#type: "button",
                    class: "btn btn-quiet btn-compact",
                    title: "Clear finished agents from this strip. The jobs stay in Jobs.",
                    onclick: move |_| clear(done.clone()),
                    "Clear"
                }
            }
        }
    }
}
