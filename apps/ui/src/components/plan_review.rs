//! The worktrees one Lead plan left, reviewed together: the Lead's briefing, which of them
//! change the same files or conflict, each one's changes, and Merge all.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use dioxus::prelude::*;
use legate_core::{ChangeSet, Coupling, JobRecord};

use super::files_panel::{DiffBlock, bridge_error};
use super::review_pane::{FileStat, label_of};
use super::rich_text::RichText;
use crate::api;
use crate::logic::plan_review::{also_changed_by, briefing, conflicts_in, plan_changes};
use crate::state::use_store;

#[component]
pub fn PlanReview(plan: String, on_close: Callback) -> Element {
    let store = use_store();
    let (summary, brief) = {
        let messages = store.messages.read();
        let summary = messages
            .iter()
            .find(|message| message.id == plan)
            .and_then(|message| message.proposal.as_ref())
            .map(|proposal| proposal.summary.clone())
            .unwrap_or_default();
        (
            summary,
            briefing(&messages, &plan).map(|message| message.text.clone()),
        )
    };
    let jobs: Vec<JobRecord> = store
        .jobs
        .read()
        .iter()
        .filter(|job| job.lead_message.as_deref() == Some(plan.as_str()))
        .cloned()
        .collect();
    let all = store.changes.read().clone();
    let waiting: Vec<String> = all
        .iter()
        .filter(|change| !change.files.is_empty())
        .map(|change| change.id.clone())
        .collect();
    let ids = plan_changes(&jobs, &waiting);
    let changes: Vec<ChangeSet> = ids
        .iter()
        .filter_map(|id| all.iter().find(|change| &change.id == id).cloned())
        .collect();
    let names: HashMap<String, String> = changes
        .iter()
        .map(|change| (change.id.clone(), label_of(change)))
        .collect();

    // What links them, checked again whenever any of them changes.
    let shape: Vec<(String, i64, i64)> = changes
        .iter()
        .map(|change| (change.id.clone(), change.insertions, change.deletions))
        .collect();
    let mut coupling = use_signal(|| None::<Result<Coupling, String>>);
    let ticket = use_hook(|| Rc::new(Cell::new(0_u64)));
    use_effect(use_reactive((&shape,), move |(shape,)| {
        let n = ticket.get().wrapping_add(1);
        ticket.set(n);
        coupling.set(None);
        let ids: Vec<String> = shape.into_iter().map(|(id, _, _)| id).collect();
        if ids.len() < 2 {
            return;
        }
        let ticket = ticket.clone();
        spawn(async move {
            let found = api::plan_coupling(&ids)
                .await
                .map_err(|err| bridge_error(&err));
            if ticket.get() == n {
                coupling.set(Some(found));
            }
        });
    }));
    let linked = coupling.read().clone();
    let known = linked.clone().and_then(Result::ok).unwrap_or_default();
    let conflicted = !known.conflicts.is_empty();
    let name = {
        let names = names.clone();
        move |id: &str| names.get(id).cloned().unwrap_or_else(|| id.to_string())
    };

    let busy = use_signal(|| false);
    let notice = use_signal(|| None::<(bool, String)>);
    let mut open = use_signal(Vec::<String>::new);
    let everything: Vec<(String, String)> = changes
        .iter()
        .map(|change| (change.id.clone(), label_of(change)))
        .collect();
    let insertions: i64 = changes.iter().map(|change| change.insertions).sum();
    let deletions: i64 = changes.iter().map(|change| change.deletions).sum();
    let count = changes.len();

    rsx! {
        div { class: "review-pane plan-review", role: "region", aria_label: "Plan review",
            header { class: "review-head",
                div { class: "review-summary",
                    div { class: "review-title",
                        span { class: "change-branch", "Plan review" }
                        span { class: "review-branch", "{count} worktrees" }
                        span { class: "change-stats",
                            span { class: "stat-add", "+{insertions}" }
                            " "
                            span { class: "stat-del", "\u{2212}{deletions}" }
                        }
                    }
                    if !summary.is_empty() {
                        p { class: "plan-review-summary", "{summary}" }
                    }
                }
                div { class: "review-actions",
                    button {
                        r#type: "button",
                        class: "btn btn-primary",
                        disabled: busy() || count == 0 || conflicted,
                        title: if conflicted { "Some of these conflict. Merge them one at a time." } else { "Merge them one after another, stopping at the first that does not apply." },
                        onclick: move |_| merge(everything.clone(), busy, notice),
                        "Merge all"
                    }
                    button {
                        r#type: "button",
                        class: "btn btn-quiet",
                        onclick: move |_| on_close.call(()),
                        "Back to terminals"
                    }
                }
            }
            if let Some((ok, text)) = notice.read().clone() {
                p { class: if ok { "change-ok" } else { "error-text" }, role: if ok { "status" } else { "alert" }, "{text}" }
            }
            section { class: "plan-review-part", aria_label: "Briefing",
                h3 { class: "lead-delegated-title", "Briefing" }
                if let Some(text) = brief {
                    RichText { text }
                } else {
                    p { class: "hint", "The Lead's briefing shows here once it has reported on this plan." }
                }
            }
            section { class: "plan-review-part", aria_label: "What links them",
                h3 { class: "lead-delegated-title", "What links them" }
                match linked {
                    None if count > 1 => rsx! { p { class: "hint", "Checking which of them change the same files\u{2026}" } },
                    None => rsx! {},
                    Some(Err(text)) => rsx! { p { class: "error-text", role: "alert", "{text}" } },
                    Some(Ok(found)) if found.is_empty() => rsx! {
                        p { class: "hint", "No file is changed by more than one of them, so they can merge in any order." }
                    },
                    Some(Ok(found)) => rsx! {
                        ul { class: "plan-links",
                            for conflict in found.conflicts.iter().cloned() {
                                li { key: "c:{conflict.first}:{conflict.second}", class: "plan-link is-conflict",
                                    strong { "{name(&conflict.first)} and {name(&conflict.second)} conflict" }
                                    " in {conflict.files.join(\", \")}. Merge one, then have the other redone on top."
                                }
                            }
                            for file in found.shared.iter().cloned() {
                                li { key: "s:{file.path}", class: "plan-link",
                                    span { class: "change-path", "{file.path}" }
                                    " is changed by "
                                    "{file.changes.iter().map(|id| name(id)).collect::<Vec<_>>().join(\", \")}"
                                }
                            }
                        }
                    },
                }
            }
            if changes.is_empty() {
                p { class: "hint", "Nothing from this plan is waiting any more." }
            }
            for change in changes.iter().cloned() {
                {
                    let id = change.id.clone();
                    let shown = open.read().contains(&id);
                    let toggle_id = id.clone();
                    let single = vec![(id.clone(), label_of(&change))];
                    rsx! {
                        section { key: "{id}", class: "plan-review-part plan-change", aria_label: "{label_of(&change)}",
                            div { class: "review-title",
                                span { class: "change-branch", "{label_of(&change)}" }
                                span { class: "change-stats",
                                    span { class: "stat-add", "+{change.insertions}" }
                                    " "
                                    span { class: "stat-del", "\u{2212}{change.deletions}" }
                                }
                                span { class: "plan-change-actions",
                                    button {
                                        r#type: "button",
                                        class: "btn btn-quiet btn-compact",
                                        aria_expanded: if shown { "true" } else { "false" },
                                        onclick: move |_| {
                                            let mut list = open.read().clone();
                                            if let Some(at) = list.iter().position(|item| *item == toggle_id) {
                                                list.remove(at);
                                            } else {
                                                list.push(toggle_id.clone());
                                            }
                                            open.set(list);
                                        },
                                        if shown { "Hide changes" } else { "Show changes" }
                                    }
                                    button {
                                        r#type: "button",
                                        class: "btn btn-quiet btn-compact",
                                        disabled: busy(),
                                        onclick: move |_| merge(single.clone(), busy, notice),
                                        "Merge"
                                    }
                                }
                            }
                            ul { class: "change-files",
                                for file in change.files.iter().cloned() {
                                    {
                                        let others = also_changed_by(&known, &id, &file.path);
                                        let clash = conflicts_in(&known, &id, &file.path);
                                        let with = others.iter().map(|other| name(other)).collect::<Vec<_>>().join(", ");
                                        rsx! {
                                            li { key: "{file.path}", class: "change-file",
                                                span { class: "change-path", "{file.path}" }
                                                FileStat { file: file.clone() }
                                                if clash {
                                                    span { class: "plan-flag is-conflict", "conflicts with {with}" }
                                                } else if !others.is_empty() {
                                                    span { class: "plan-flag", "also changed by {with}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            if shown {
                                PlanDiff { id: id.clone() }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn PlanDiff(id: String) -> Element {
    let mut text = use_signal(|| None::<Result<String, String>>);
    use_effect(use_reactive((&id,), move |(id,)| {
        spawn(async move {
            text.set(Some(
                api::change_diff(&id)
                    .await
                    .map_err(|err| bridge_error(&err)),
            ));
        });
    }));
    match text.read().clone() {
        Some(Err(message)) => rsx! { p { class: "error-text", role: "alert", "{message}" } },
        loaded => rsx! {
            div { class: "review-diff",
                DiffBlock { text: loaded.and_then(Result::ok) }
            }
        },
    }
}

/// Merges `list` in order into the project, stopping at the first that does not apply.
fn merge(
    list: Vec<(String, String)>,
    mut busy: Signal<bool>,
    mut notice: Signal<Option<(bool, String)>>,
) {
    if *busy.peek() || list.is_empty() {
        return;
    }
    busy.set(true);
    notice.set(None);
    spawn(async move {
        let total = list.len();
        let mut merged = 0;
        let mut stopped = None;
        for (id, label) in &list {
            match api::merge_change(id).await {
                Ok(result) if result.ok => merged += 1,
                Ok(result) => {
                    stopped = Some(format!("{label}: {}", result.message));
                    break;
                }
                Err(err) => {
                    stopped = Some(format!("{label}: {}", bridge_error(&err)));
                    break;
                }
            }
        }
        notice.set(Some(match stopped {
            None if total == 1 => (
                true,
                "Merged as staged changes. Nothing is committed.".to_string(),
            ),
            None => (
                true,
                format!("Merged all {total} as staged changes. Nothing is committed."),
            ),
            Some(why) if total == 1 => (false, why),
            Some(why) => (
                false,
                format!("Merged {merged} of {total}. Stopped at {why}"),
            ),
        }));
        busy.set(false);
    });
}
