//! Settings → Project context and the setup step: the person's private context repos, and the
//! open project's repo, extra folders and scans.

use std::future::Future;

use dioxus::prelude::*;
use legate_core::{ContextStatus, GithubRepo, ProjectContextSettings};

use super::bot_avatar::{FieldSelect, SelectOption, error_text};
use super::settings_page::Row;
use crate::api;
use crate::logic::context_repo::{default_repo_name, entries_line, sync_line, unlinked_private};

/// The status both parts read, loaded once when shown.
pub fn use_context_status() -> Signal<Option<ContextStatus>> {
    let mut status = use_signal(|| None::<ContextStatus>);
    use_hook(move || {
        spawn(async move {
            if let Ok(found) = api::context_status().await {
                status.set(Some(found));
            }
        });
    });
    status
}

/// Run a command that answers with the new status, showing its error.
async fn apply(
    mut status: Signal<Option<ContextStatus>>,
    mut error: Signal<Option<String>>,
    mut busy: Signal<bool>,
    action: impl Future<Output = Result<ContextStatus, String>>,
) {
    busy.set(true);
    error.set(None);
    match action.await {
        Ok(next) => status.set(Some(next)),
        Err(text) => error.set(Some(error_text(&text))),
    }
    busy.set(false);
}

/// Settings → Project context.
#[component]
pub fn ProjectContextSection() -> Element {
    let status = use_context_status();
    rsx! {
        Row { label: "Repos".to_string(), help: "Your private repos for context. The first is the default; each person links their own.".to_string(),
            ContextRepoSetup { status }
        }
        ProjectContextRows { status }
    }
}

/// The repo field with Create and Use, the person's other private repos, and the linked ones.
#[component]
pub fn ContextRepoSetup(status: Signal<Option<ContextStatus>>) -> Element {
    let mut name = use_signal(String::new);
    let error = use_signal(|| None::<String>);
    let busy = use_signal(|| false);
    let mut private = use_signal(Vec::<GithubRepo>::new);
    let mut listed = use_signal(|| false);
    let mut confirm = use_signal(|| None::<String>);

    use_effect(move || {
        let Some((github, login)) = status
            .read()
            .as_ref()
            .map(|found| (found.github, found.login.clone()))
        else {
            return;
        };
        if name.peek().is_empty() {
            name.set(default_repo_name(login.as_deref()));
        }
        if github && !*listed.peek() {
            listed.set(true);
            spawn(async move {
                if let Ok(repos) = api::github_repos().await {
                    private.set(repos);
                }
            });
        }
    });

    let Some(current) = status() else {
        return rsx! { p { class: "settings-muted", "Checking…" } };
    };
    if !current.github {
        return rsx! { p { class: "settings-muted", "Needs the GitHub CLI, signed in." } };
    }
    let linked: Vec<String> = current
        .repos
        .iter()
        .map(|repo| repo.name_with_owner.clone())
        .collect();
    let offer = unlinked_private(&private.read(), &linked);
    let now = js_sys::Date::now() as i64;
    let link = move |create: bool| {
        move |_| {
            let typed = name.peek().trim().to_string();
            spawn(apply(status, error, busy, async move {
                api::context_link(&typed, create).await
            }));
        }
    };

    rsx! {
        div { class: "context-setup",
            div { class: "settings-inline",
                input {
                    class: "settings-select context-name",
                    r#type: "text",
                    aria_label: "Repo, as owner/name",
                    placeholder: "owner/name",
                    spellcheck: "false",
                    value: "{name}",
                    oninput: move |event| name.set(event.value()),
                }
                button { class: "btn btn-primary btn-compact", r#type: "button", disabled: busy(), onclick: link(true), "Create" }
                button { class: "btn btn-quiet btn-compact", r#type: "button", disabled: busy(), onclick: link(false), "Use" }
            }
            if !offer.is_empty() {
                ul { class: "settings-projects context-repos", aria_label: "Your private repos",
                    for repo in offer {
                        li { class: "settings-project context-repo", key: "{repo}",
                            span { class: "settings-path", "{repo}" }
                            button {
                                class: "btn btn-quiet btn-compact",
                                r#type: "button",
                                disabled: busy(),
                                onclick: {
                                    let repo = repo.clone();
                                    move |_| {
                                        let repo = repo.clone();
                                        spawn(apply(status, error, busy, async move { api::context_link(&repo, false).await }));
                                    }
                                },
                                "Use"
                            }
                        }
                    }
                }
            }
            if !current.repos.is_empty() {
                ul { class: "settings-projects context-repos", aria_label: "Linked repos",
                    for repo in current.repos.iter().cloned() {
                        {
                            let repo_name = repo.name_with_owner.clone();
                            let asking = confirm.read().as_deref() == Some(repo_name.as_str());
                            let line = sync_line(&repo, now);
                            rsx! {
                                li { class: if repo.is_default { "settings-project context-repo is-default" } else { "settings-project context-repo" }, key: "{repo_name}",
                                    span { class: "settings-project-text",
                                        span { class: "settings-project-name",
                                            "{repo_name}"
                                            if repo.is_default {
                                                span { class: "settings-tag", "default" }
                                            }
                                        }
                                        span { class: if repo.last_error.is_some() { "settings-bad" } else { "settings-muted" }, "{line}" }
                                        if asking {
                                            span { class: "settings-muted", role: "alert",
                                                "Unlink {repo_name}? This deletes Legate's local copy only. The repo stays on GitHub."
                                            }
                                        }
                                    }
                                    span { class: "settings-inline",
                                        if asking {
                                            button {
                                                class: "btn btn-quiet btn-compact is-danger-label",
                                                r#type: "button",
                                                disabled: busy(),
                                                onclick: {
                                                    let repo_name = repo_name.clone();
                                                    move |_| {
                                                        confirm.set(None);
                                                        let repo_name = repo_name.clone();
                                                        spawn(apply(status, error, busy, async move { api::context_unlink(&repo_name).await }));
                                                    }
                                                },
                                                "Unlink"
                                            }
                                            button { class: "btn btn-quiet btn-compact", r#type: "button", onclick: move |_| confirm.set(None), "Cancel" }
                                        } else {
                                            if !repo.is_default {
                                                button {
                                                    class: "btn btn-quiet btn-compact",
                                                    r#type: "button",
                                                    disabled: busy(),
                                                    onclick: {
                                                        let repo_name = repo_name.clone();
                                                        move |_| {
                                                            let repo_name = repo_name.clone();
                                                            spawn(apply(status, error, busy, async move { api::context_make_default(&repo_name).await }));
                                                        }
                                                    },
                                                    "Make default"
                                                }
                                            }
                                            button {
                                                class: "btn btn-quiet btn-compact",
                                                r#type: "button",
                                                disabled: busy(),
                                                onclick: {
                                                    let repo_name = repo_name.clone();
                                                    move |_| confirm.set(Some(repo_name.clone()))
                                                },
                                                "Unlink"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if let Some(text) = error() {
                p { class: "error-text", role: "alert", "{text}" }
            }
        }
    }
}

/// The open project's repo, extra folders, scans and entries. Nothing without an open project.
#[component]
pub fn ProjectContextRows(status: Signal<Option<ContextStatus>>) -> Element {
    let mut error = use_signal(|| None::<String>);
    let busy = use_signal(|| false);
    let mut polling = use_signal(|| false);

    // While a scout runs, check every few seconds so the count and the button catch up.
    use_effect(move || {
        let scanning = status
            .read()
            .as_ref()
            .and_then(|found| found.project.as_ref())
            .is_some_and(|project| project.scanning);
        if scanning && !*polling.peek() {
            polling.set(true);
            spawn(async move {
                let mut status = status;
                loop {
                    gloo_timers::future::TimeoutFuture::new(3_000).await;
                    let Ok(next) = api::context_status().await else {
                        break;
                    };
                    let still = next
                        .project
                        .as_ref()
                        .is_some_and(|project| project.scanning);
                    status.set(Some(next));
                    if !still {
                        break;
                    }
                }
                polling.set(false);
            });
        }
    });

    let Some(current) = status() else {
        return rsx! {};
    };
    let Some(project) = current.project.clone() else {
        return rsx! {};
    };
    let settings = project.settings.clone();
    let save = move |next: ProjectContextSettings| {
        spawn(apply(status, error, busy, async move {
            api::context_set_project(&next).await
        }));
    };
    let mut options = vec![SelectOption::new("", "Default")];
    options.extend(
        current.repos.iter().map(|repo| {
            SelectOption::new(repo.name_with_owner.clone(), repo.name_with_owner.clone())
        }),
    );
    let dir = project.dir.clone();

    rsx! {
        Row { label: "This project".to_string(), help: "Its folder in the context repo.".to_string(),
            span { class: "settings-path", "{project.key}" }
        }
        Row { label: "Repo".to_string(), help: "Where this project's context goes. Switching starts empty; the old notes stay where they are.".to_string(),
            FieldSelect {
                class: "settings-select".to_string(),
                aria_label: "Context repo for this project".to_string(),
                disabled: current.repos.is_empty(),
                value: settings.repo.clone().unwrap_or_default(),
                options,
                on_change: Callback::new({
                    let settings = settings.clone();
                    move |value: String| {
                        let mut next = settings.clone();
                        next.repo = (!value.is_empty()).then_some(value);
                        save(next);
                    }
                }),
            }
        }
        Row { label: "Extra folders".to_string(), help: "Docs outside the project that scouts also read.".to_string(),
            div { class: "settings-setup",
                if !settings.folders.is_empty() {
                    ul { class: "settings-projects context-folders",
                        for folder in settings.folders.iter().cloned() {
                            li { class: "settings-project", key: "{folder}",
                                span { class: "settings-path", "{folder}" }
                                button {
                                    class: "btn btn-quiet btn-compact",
                                    r#type: "button",
                                    disabled: busy(),
                                    onclick: {
                                        let settings = settings.clone();
                                        move |_| {
                                            let mut next = settings.clone();
                                            next.folders.retain(|item| item != &folder);
                                            save(next);
                                        }
                                    },
                                    "Remove"
                                }
                            }
                        }
                    }
                }
                button {
                    class: "btn btn-quiet btn-compact",
                    r#type: "button",
                    disabled: busy(),
                    onclick: {
                        let settings = settings.clone();
                        move |_| {
                            let settings = settings.clone();
                            spawn(async move {
                                match api::pick_folder().await {
                                    Ok(Some(folder)) if !settings.folders.contains(&folder) => {
                                        let mut next = settings.clone();
                                        next.folders.push(folder);
                                        save(next);
                                    }
                                    Ok(_) => {}
                                    Err(text) => error.set(Some(error_text(&text))),
                                }
                            });
                        }
                    },
                    "Add folder"
                }
            }
        }
        Row { label: "Scan automatically".to_string(), help: "When the project opens, scouts read new and changed files.".to_string(),
            label { class: "settings-check",
                input {
                    r#type: "checkbox",
                    checked: settings.auto_scan,
                    disabled: busy(),
                    onchange: {
                        let settings = settings.clone();
                        move |event: FormEvent| {
                            let mut next = settings.clone();
                            next.auto_scan = event.checked();
                            save(next);
                        }
                    },
                }
                "On"
            }
        }
        Row { label: "Entries".to_string(), help: "What scouts and the Lead have noted for this project.".to_string(),
            span { class: "settings-inline",
                span { class: "settings-muted", "{entries_line(project.entries)}" }
                button {
                    class: "btn btn-quiet btn-compact",
                    r#type: "button",
                    disabled: project.scanning || busy() || current.repos.is_empty(),
                    onclick: move |_| {
                        spawn(async move {
                            if let Err(text) = api::context_rescan().await {
                                error.set(Some(error_text(&text)));
                            }
                            if let Ok(next) = api::context_status().await {
                                let mut status = status;
                                status.set(Some(next));
                            }
                        });
                    },
                    if project.scanning { "Scanning…" } else { "Rescan" }
                }
                button {
                    class: "btn btn-quiet btn-compact",
                    r#type: "button",
                    disabled: project.entries == 0,
                    onclick: move |_| {
                        let dir = dir.clone();
                        spawn(async move {
                            if let Err(text) = api::reveal_project(&dir).await {
                                error.set(Some(error_text(&text)));
                            }
                        });
                    },
                    "Open context folder"
                }
            }
        }
        if let Some(text) = error() {
            p { class: "error-text", role: "alert", "{text}" }
        }
    }
}
