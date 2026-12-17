//! The Proof card: what Legate itself found about a change. Shown above the diff in Changes
//! and Review.

use dioxus::prelude::*;
use legate_core::{
    ChangeSet, ChecksState, Proof, ProofCheck, ReviewState, SecondOpinionMode, guard_line,
};

use crate::api;
use crate::components::history_panel::copy_text;
use crate::components::rich_text::RichText;
use crate::state::use_store;

/// Whether merging `change` should ask once first: its tests were deleted, skipped or edited
/// unasked.
pub fn guard_flagged(change: &ChangeSet) -> bool {
    change
        .proof
        .as_ref()
        .is_some_and(|proof| proof.guard.flagged())
}

#[component]
pub fn ProofCard(change: ChangeSet) -> Element {
    let store = use_store();
    let mode = store.prefs.read().second_opinion;
    let notice = use_signal(|| None::<String>);
    let mut copied = use_signal(|| None::<String>);
    let id = change.id.clone();
    let Some(proof) = change.proof.clone() else {
        let run_id = id.clone();
        return rsx! {
            section { class: "proof-card is-empty", aria_label: "Proof",
                div { class: "proof-head",
                    h3 { class: "proof-title", "Proof" }
                    span { class: "proof-quiet", "Built when an editing job finishes." }
                    button {
                        r#type: "button",
                        class: "btn btn-quiet btn-compact",
                        onclick: move |_| run_checks(run_id.clone(), notice),
                        "Run checks"
                    }
                }
                if let Some(text) = notice.read().as_ref() {
                    p { class: "field-error", role: "alert", "{text}" }
                }
            }
        };
    };
    let running = proof.checks_state == ChecksState::Running;
    let flagged = proof.guard.flagged();
    let run_id = id.clone();
    let copy_id = id.clone();
    let markdown = proof.markdown();
    let tests_line = guard_line(&proof.guard);
    let marked = copied.read().as_deref() == Some(id.as_str());
    let reviewing = proof
        .review
        .as_ref()
        .is_some_and(|review| review.state == ReviewState::Running);
    let review_id = id.clone();
    let show_review_button = mode != SecondOpinionMode::Off && !reviewing && !running;
    let review_label = if proof.review.is_some() {
        "Ask again"
    } else {
        "Second opinion"
    };

    rsx! {
        section { class: "proof-card", aria_label: "Proof",
            div { class: "proof-head",
                h3 { class: "proof-title", "Proof" }
                span { class: "proof-quiet", "Found by Legate, not reported by the agent." }
                button {
                    r#type: "button",
                    class: "btn btn-quiet btn-compact",
                    disabled: running,
                    onclick: move |_| run_checks(run_id.clone(), notice),
                    if running { "Checking\u{2026}" } else { "Run checks" }
                }
                button {
                    r#type: "button",
                    class: "btn btn-quiet btn-compact",
                    onclick: move |_| {
                        copy_text(&markdown);
                        copied.set(Some(copy_id.clone()));
                    },
                    if marked { "Copied" } else { "Copy proof" }
                }
                if show_review_button {
                    button {
                        r#type: "button",
                        class: "btn btn-quiet btn-compact",
                        title: "A plan from another vendor reads the change and reports problems. Read-only.",
                        onclick: move |_| ask_review(review_id.clone(), notice),
                        "{review_label}"
                    }
                }
            }
            dl { class: "proof-rows",
                if !proof.request.trim().is_empty() {
                    dt { "Asked" }
                    dd { class: "proof-asked", "{proof.request}" }
                }
                dt { "Checks" }
                dd { ProofChecks { proof: proof.clone() } }
                dt { "Tests" }
                dd {
                    class: if flagged { "proof-flag" } else { "proof-ok" },
                    if flagged { "\u{26a0} " } else { "\u{2713} " }
                    "{tests_line}"
                    if !proof.guard.deleted.is_empty() || !proof.guard.skips_added.is_empty() {
                        ul { class: "proof-list",
                            for path in proof.guard.deleted.iter() {
                                li { key: "del-{path}", "deleted " code { "{path}" } }
                            }
                            for (n, skip) in proof.guard.skips_added.iter().enumerate() {
                                li { key: "skip-{n}", code { "{skip.path}" } ": " code { "{skip.line}" } }
                            }
                        }
                    }
                }
                if !proof.big_files.is_empty() {
                    dt { "Size" }
                    dd { class: "proof-flag",
                        title: "These files were already big and grew a lot. Splitting them keeps agents' context small.",
                        for file in proof.big_files.iter() {
                            div { key: "big-{file.path}",
                                "\u{26a0} "
                                code { "{file.path}" }
                                " grew from {file.before} to {file.after} lines (+{file.after - file.before})"
                            }
                        }
                    }
                }
                if proof.review.is_some() {
                    dt { "Review" }
                    dd { ReviewRow { proof: proof.clone() } }
                }
            }
            if let Some(text) = notice.read().as_ref() {
                p { class: "field-error", role: "alert", "{text}" }
            }
        }
    }
}

#[component]
fn ProofChecks(proof: Proof) -> Element {
    match proof.checks_state {
        ChecksState::None => rsx! {
            span { class: "proof-quiet", "None set for this project. Add them on the Routines tab." }
        },
        ChecksState::Stopped => rsx! {
            span { class: "proof-flag", "Stopped before they finished. Press Run checks." }
        },
        ChecksState::Running | ChecksState::Done => {
            let running = proof.checks_state == ChecksState::Running;
            rsx! {
                ul { class: "proof-list",
                    for (n, check) in proof.checks.iter().cloned().enumerate() {
                        CheckRow { key: "{n}", check }
                    }
                    if running {
                        li { class: "proof-quiet", "Running\u{2026}" }
                    }
                }
            }
        }
    }
}

#[component]
fn CheckRow(check: ProofCheck) -> Element {
    let passed = check.passed();
    let secs = (check.duration_ms.max(0) + 500) / 1000;
    let how = if check.timed_out {
        "timed out".to_string()
    } else {
        match check.code {
            Some(0) => "passed".to_string(),
            Some(code) => format!("failed, exit {code}"),
            None => "did not run".to_string(),
        }
    };
    rsx! {
        li { class: if passed { "proof-ok" } else { "proof-flag" },
            if passed { "\u{2713} " } else { "\u{2717} " }
            code { "{check.command}" }
            span { class: "proof-quiet", " {how}, Legate ran it in {secs} s" }
            if !passed && !check.output_tail.is_empty() {
                details { class: "proof-output",
                    summary { "Output" }
                    pre { "{check.output_tail}" }
                }
            }
        }
    }
}

#[component]
fn ReviewRow(proof: Proof) -> Element {
    let Some(review) = proof.review.clone() else {
        return rsx! {};
    };
    let who = review.reviewer.label();
    let older = if proof.review_outdated() {
        " (on an earlier version)"
    } else {
        ""
    };
    match review.state {
        ReviewState::Running => rsx! {
            span { class: "proof-quiet", "{who} is reading the change\u{2026}" }
        },
        ReviewState::Failed => rsx! {
            span { class: "proof-flag", "\u{26a0} {who} could not finish a review{older}." }
            if !review.text.is_empty() {
                span { class: "proof-quiet", " {review.text}" }
            }
        },
        ReviewState::Done if review.lgtm => rsx! {
            span { class: "proof-ok", "\u{2713} {who} found nothing to fix{older}" }
        },
        ReviewState::Done => rsx! {
            span { class: "proof-flag", "\u{2717} {who} found problems{older}" }
            if !review.text.is_empty() {
                details { class: "proof-output", open: true,
                    summary { "What {who} said" }
                    div { class: "proof-review", RichText { text: review.text.clone() } }
                }
            }
        },
    }
}

fn ask_review(id: String, mut notice: Signal<Option<String>>) {
    spawn(async move {
        match api::request_review(&id).await {
            Ok(_) => notice.set(None),
            Err(text) => notice.set(Some(text)),
        }
    });
}

fn run_checks(id: String, mut notice: Signal<Option<String>>) {
    spawn(async move {
        match api::prove_change(&id).await {
            Ok(()) => notice.set(None),
            Err(text) => notice.set(Some(text)),
        }
    });
}
