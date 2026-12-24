//! Proof studies of the open project: which agent wrote programs that the Rattle verifier accepts.

use dioxus::prelude::*;
use legate_core::studies::{Study, StudyRun};

use crate::api;
use crate::components::bot_avatar::{FieldSelect, SelectOption};
use crate::logic::proofs::{
    in_order, median, rounds_text, runs_of, score_text, time_text, verdict_text,
};

const REFRESH_MS: u32 = 5_000;

#[component]
pub fn ProofsPanel(project: String) -> Element {
    let mut studies = use_signal(|| None::<Result<Vec<Study>, String>>);
    let mut picked = use_signal(|| None::<String>);
    let mut open_run = use_signal(|| None::<(String, String)>);
    // Another project stops this loop, with any answer that it still waits for, and starts a new one.
    use_resource(use_reactive((&project,), move |_| async move {
        studies.set(None);
        picked.set(None);
        open_run.set(None);
        loop {
            let answer = api::proof_studies().await;
            if studies.peek().as_ref() != Some(&answer) {
                studies.set(Some(answer));
            }
            gloo_timers::future::TimeoutFuture::new(REFRESH_MS).await;
        }
    }));

    let list = match studies.read().clone() {
        None => return rsx! { p { class: "proofs-pane hint", role: "status", "Loading…" } },
        Some(Err(text)) => {
            return rsx! { p { class: "proofs-pane error", role: "alert", "{text}" } };
        }
        Some(Ok(list)) => list,
    };
    let chosen = picked.read().clone();
    let Some(study) = list
        .iter()
        .find(|study| Some(&study.name) == chosen.as_ref())
        .or(list.first())
        .cloned()
    else {
        return rsx! {
            div { class: "proofs-pane",
                h3 { class: "proofs-heading", "No benchmark studies yet" }
                p { class: "hint",
                    "A study gives each agent the same programs to write and prove, and the Rattle verifier judges them. Open the Rattlr project and run "
                    code { "python rattlr/run.py" }
                    ". Results show here as they come in."
                }
            }
        };
    };
    let tasks = in_order(
        study
            .runs
            .iter()
            .map(|run| &run.task)
            .chain(study.running.iter().map(|run| &run.task)),
    );
    let agents = in_order(
        study
            .runs
            .iter()
            .map(|run| &run.agent)
            .chain(study.running.iter().map(|run| &run.agent)),
    );
    let opened = open_run.read().clone();

    rsx! {
        div { class: "proofs-pane",
            div { class: "proofs-head",
                FieldSelect {
                    aria_label: "Study".to_string(),
                    value: study.name.clone(),
                    options: list.iter().map(|item| SelectOption::new(&item.name, &item.name)).collect::<Vec<_>>(),
                    on_change: Callback::new(move |name: String| {
                        picked.set(Some(name));
                        open_run.set(None);
                    }),
                }
                span { class: "hint", role: "status",
                    if study.running.is_empty() { "{study.runs.len()} runs" } else { "{study.runs.len()} runs, {study.running.len()} in progress" }
                }
            }
            table { class: "proofs-table",
                thead {
                    tr {
                        th { scope: "col", "Task" }
                        for agent in agents.iter() {
                            th { key: "{agent}", scope: "col", "{agent}" }
                        }
                    }
                }
                tbody {
                    for task in tasks.iter() {
                        tr { key: "{task}",
                            th { scope: "row", {task.replace('_', " ")} }
                            for agent in agents.iter() {
                                {cell(&study, task, agent, &opened, open_run)}
                            }
                        }
                    }
                }
            }
            if let Some((task, agent)) = opened {
                {details(&study, &task, &agent)}
            } else {
                p { class: "hint", "How many valid runs passed, with the median rounds and agent time. Choose a result to see its runs." }
            }
        }
    }
}

fn cell(
    study: &Study,
    task: &str,
    agent: &str,
    opened: &Option<(String, String)>,
    mut open_run: Signal<Option<(String, String)>>,
) -> Element {
    let runs = runs_of(study, task, agent);
    let live = study
        .running
        .iter()
        .find(|run| run.task == task && run.agent == agent);
    let counted: Vec<&StudyRun> = runs
        .iter()
        .copied()
        .filter(|run| run.verdict != "invalid")
        .collect();
    let passed = counted.iter().filter(|run| run.verdict == "pass").count();
    let here = Some((task.to_string(), agent.to_string()));
    let is_open = *opened == here;
    let tone = match (counted.len(), passed) {
        (0, _) => "none",
        (all, passed) if all == passed => "pass",
        (_, 0) => "fail",
        _ => "mixed",
    };
    let summary = if !counted.is_empty() {
        score_text(
            passed,
            counted.len(),
            median(&counted, |run| run.rounds),
            median(&counted, |run| run.agent_seconds),
        )
    } else if live.is_none() {
        "invalid".into()
    } else {
        String::new()
    };
    let summary = if let Some(live) = live {
        if summary.is_empty() {
            format!("round {} running", live.round)
        } else {
            format!("{summary}, round {} running", live.round)
        }
    } else {
        summary
    };
    let label = format!("{}, {agent}: {summary}", task.replace('_', " "));
    rsx! {
        td { key: "{agent}",
            if runs.is_empty() && live.is_none() {
                span { class: "hint", "not run" }
            } else {
                button {
                    class: "proofs-cell",
                    r#type: "button",
                    "data-tone": tone,
                    aria_expanded: is_open,
                    aria_label: "{label}",
                    onclick: move |_| {
                        let next = if is_open { None } else { here.clone() };
                        open_run.set(next);
                    },
                    if !counted.is_empty() {
                        strong { "{passed} of {counted.len()} passed" }
                        span { "{rounds_text(median(&counted, |run| run.rounds))}" }
                        span { "{time_text(median(&counted, |run| run.agent_seconds))}" }
                    } else if live.is_none() {
                        strong { "invalid" }
                    }
                    if let Some(live) = live {
                        span { class: "proofs-live", "round {live.round} running" }
                    }
                }
            }
        }
    }
}

fn details(study: &Study, task: &str, agent: &str) -> Element {
    rsx! {
        section { class: "proofs-details", aria_label: "Runs",
            h3 { class: "proofs-heading", {format!("{}, {agent}", task.replace('_', " "))} }
            ul {
                for (index, run) in runs_of(study, task, agent).into_iter().enumerate() {
                    li { key: "{index}",
                        strong { "Run {run.repeat}: {verdict_text(run)}" }
                        span { class: "hint", "{rounds_text(run.rounds)}, {time_text(run.agent_seconds)}, {run.model}" }
                        if !run.detail.is_empty() {
                            pre { "{run.detail}" }
                        }
                    }
                }
            }
        }
    }
}
