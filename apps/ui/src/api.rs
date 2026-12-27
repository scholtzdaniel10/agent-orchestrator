//! Typed calls into the Tauri shell. Every command and every event the shell emits.

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

use legate_core::{
    AppInfo, BranchStatus, ChangeSet, FileContent, FileList, JobAccess, JobRecord, JobType,
    LeadChat, LeadMessage, ModelOption, PlanStatus, Prefs, ProjectEntry, ProjectInfo, ProposedJob,
    ProviderId, SkillsState, TerminalInfo,
};

use crate::wire::{
    CliUpdate, CommitDetail, CommitPage, Goal, GoalInput, MergeOutcome, OpenedPr, Requirement,
    Routine, Trigger, TriggerInput, UsageOutcome,
};

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeadUpdate {
    pub message: LeadMessage,
    pub chat_id: Option<String>,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct TerminalData {
    pub id: String,
    pub data: String,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct TerminalUpdate {
    pub info: TerminalInfo,
    pub removed: bool,
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "core"], js_name = invoke, catch)]
    async fn tauri_invoke(cmd: &str, args: JsValue) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "event"], js_name = listen, catch)]
    async fn tauri_listen(name: &str, cb: &js_sys::Function) -> Result<JsValue, JsValue>;
}

fn js_error(value: JsValue) -> String {
    if let Some(text) = value.as_string() {
        return text;
    }
    js_sys::Reflect::get(&value, &JsValue::from_str("message"))
        .ok()
        .and_then(|message| message.as_string())
        .unwrap_or_else(|| "The desktop bridge rejected the call.".into())
}

async fn call<T: DeserializeOwned>(cmd: &str, args: &impl Serialize) -> Result<T, String> {
    let args = serde_wasm_bindgen::to_value(args).map_err(|err| err.to_string())?;
    let value = tauri_invoke(cmd, args).await.map_err(js_error)?;
    serde_wasm_bindgen::from_value(value).map_err(|err| err.to_string())
}

/// A Tauri event subscription. Dropping it stops the events and frees the callback, so a
/// component's callback never touches its signals after the component is gone.
#[must_use = "dropping a Subscription ends it at once"]
pub struct Subscription {
    unlisten: js_sys::Function,
    _callback: Closure<dyn FnMut(JsValue)>,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        let _ = self.unlisten.call0(&JsValue::NULL);
    }
}

async fn subscribe<T, F>(name: &str, mut on_event: F) -> Result<Subscription, String>
where
    T: DeserializeOwned + 'static,
    F: FnMut(T) + 'static,
{
    let callback = Closure::wrap(Box::new(move |event: JsValue| {
        let Ok(payload) = js_sys::Reflect::get(&event, &JsValue::from_str("payload")) else {
            return;
        };
        if let Ok(value) = serde_wasm_bindgen::from_value(payload) {
            on_event(value);
        }
    }) as Box<dyn FnMut(JsValue)>);
    let function: &js_sys::Function = callback.as_ref().unchecked_ref();
    let unlisten = tauri_listen(name, function).await.map_err(js_error)?;
    let unlisten = unlisten
        .dyn_into::<js_sys::Function>()
        .map_err(|_| "The desktop bridge gave no way to stop listening.".to_string())?;
    Ok(Subscription {
        unlisten,
        _callback: callback,
    })
}

/// Listens for the life of the window. Only for callbacks that write app-wide state; a
/// component uses a `watch_*` call held in `use_subscriptions` instead.
pub async fn listen<T, F>(name: &str, on_event: F) -> Result<(), String>
where
    T: DeserializeOwned + 'static,
    F: FnMut(T) + 'static,
{
    std::mem::forget(subscribe(name, on_event).await?);
    Ok(())
}

pub async fn submit_job(
    job_type: JobType,
    prompt: &str,
    provider: Option<ProviderId>,
    access: Option<JobAccess>,
    group: Option<&str>,
) -> Result<JobRecord, String> {
    call("submit_job", &json!({ "type": job_type, "prompt": prompt, "provider": provider, "access": access, "group": group })).await
}

pub async fn list_jobs() -> Result<Vec<JobRecord>, String> {
    call("list_jobs", &json!({})).await
}

pub async fn proof_studies() -> Result<Vec<legate_core::studies::Study>, String> {
    call("proof_studies", &json!({})).await
}

pub async fn search_history(
    query: &str,
    limit: Option<usize>,
) -> Result<Vec<legate_core::SearchHit>, String> {
    call("search_history", &json!({ "query": query, "limit": limit })).await
}

pub async fn get_job(id: &str) -> Result<Option<JobRecord>, String> {
    call("get_job", &json!({ "id": id })).await
}

pub async fn cancel_job(id: &str) -> Result<JobRecord, String> {
    call("cancel_job", &json!({ "id": id })).await
}
pub async fn refresh_usage() -> Result<UsageOutcome, String> {
    call("refresh_usage", &json!({})).await
}
pub async fn set_cursor_reading(used_percent: f64, resets_at: f64) -> Result<UsageOutcome, String> {
    call(
        "set_cursor_reading",
        &json!({ "usedPercent": used_percent, "resetsAt": resets_at }),
    )
    .await
}
pub async fn clear_cursor_reading() -> Result<(), String> {
    call("clear_cursor_reading", &json!({})).await
}
pub async fn take_over_job(id: &str, cols: f64, rows: f64) -> Result<TerminalInfo, String> {
    call(
        "take_over_job",
        &json!({ "id": id, "cols": cols, "rows": rows }),
    )
    .await
}
pub async fn list_plans() -> Result<Vec<PlanStatus>, String> {
    call("list_plans", &json!({})).await
}
pub async fn recheck_plans() -> Result<Vec<PlanStatus>, String> {
    call("recheck_plans", &json!({})).await
}

pub async fn wake_plan(id: ProviderId) -> Result<Vec<PlanStatus>, String> {
    call("wake_plan", &json!({ "id": id })).await
}
pub async fn list_models(provider: ProviderId) -> Result<Vec<ModelOption>, String> {
    call("list_models", &json!({ "provider": provider })).await
}
pub async fn set_model(provider: ProviderId, model: Option<&str>) -> Result<(), String> {
    call(
        "set_model",
        &json!({ "provider": provider, "model": model }),
    )
    .await
}
pub async fn get_project() -> Result<ProjectInfo, String> {
    call("get_project", &json!({})).await
}
pub async fn list_projects() -> Result<Vec<ProjectEntry>, String> {
    call("list_projects", &json!({})).await
}
pub async fn choose_project() -> Result<Option<ProjectInfo>, String> {
    call("choose_project", &json!({})).await
}
pub async fn switch_project(path: &str) -> Result<ProjectInfo, String> {
    call("switch_project", &json!({ "path": path })).await
}
pub async fn remove_project(path: &str) -> Result<(), String> {
    call("remove_project", &json!({ "path": path })).await
}
pub async fn github_available() -> Result<bool, String> {
    call("github_available", &json!({})).await
}
pub async fn github_repos() -> Result<Vec<legate_core::GithubRepo>, String> {
    call("github_repos", &json!({})).await
}
pub async fn github_clone(name_with_owner: &str) -> Result<Option<ProjectInfo>, String> {
    call("github_clone", &json!({ "nameWithOwner": name_with_owner })).await
}
pub async fn github_open_pr(title: &str, body: &str) -> Result<OpenedPr, String> {
    call("github_open_pr", &json!({ "title": title, "body": body })).await
}
pub async fn setup_status() -> Result<Vec<Requirement>, String> {
    call("setup_status", &json!({})).await
}
pub async fn setup_sign_in(id: &str) -> Result<TerminalInfo, String> {
    call("setup_sign_in", &json!({ "id": id })).await
}
/// Each CLI's installed version and its latest release, for Settings → Updates.
pub async fn cli_updates() -> Result<Vec<CliUpdate>, String> {
    call("cli_updates", &json!({})).await
}
/// Runs the chosen CLIs' own updaters: a PowerShell window on Windows (resolves when it
/// closes), a Legate terminal tab elsewhere (returned).
pub async fn run_cli_updates(ids: &[String]) -> Result<Option<TerminalInfo>, String> {
    call("run_cli_updates", &json!({ "ids": ids })).await
}
pub async fn skills_get() -> Result<SkillsState, String> {
    call("skills_get", &json!({})).await
}
pub async fn skills_add() -> Result<SkillsState, String> {
    call("skills_add", &json!({})).await
}
pub async fn skills_remove(folder: &str) -> Result<SkillsState, String> {
    call("skills_remove", &json!({ "folder": folder })).await
}
pub async fn skills_reload() -> Result<SkillsState, String> {
    call("skills_reload", &json!({})).await
}
pub async fn list_changes() -> Result<Vec<ChangeSet>, String> {
    call("list_changes", &json!({})).await
}
pub async fn change_diff(id: &str) -> Result<String, String> {
    call("change_diff", &json!({ "id": id })).await
}
pub async fn plan_coupling(ids: &[String]) -> Result<legate_core::Coupling, String> {
    call("plan_coupling", &json!({ "ids": ids })).await
}

pub async fn pick_folder() -> Result<Option<String>, String> {
    call("pick_folder", &json!({})).await
}

pub async fn context_status() -> Result<legate_core::ContextStatus, String> {
    call("context_status", &json!({})).await
}

pub async fn context_link(
    name_with_owner: &str,
    create: bool,
) -> Result<legate_core::ContextStatus, String> {
    call(
        "context_link",
        &json!({ "nameWithOwner": name_with_owner, "create": create }),
    )
    .await
}

pub async fn context_unlink(name_with_owner: &str) -> Result<legate_core::ContextStatus, String> {
    call(
        "context_unlink",
        &json!({ "nameWithOwner": name_with_owner }),
    )
    .await
}

pub async fn context_make_default(
    name_with_owner: &str,
) -> Result<legate_core::ContextStatus, String> {
    call(
        "context_make_default",
        &json!({ "nameWithOwner": name_with_owner }),
    )
    .await
}

pub async fn context_set_project(
    settings: &legate_core::ProjectContextSettings,
) -> Result<legate_core::ContextStatus, String> {
    call("context_set_project", &json!({ "settings": settings })).await
}

pub async fn context_rescan() -> Result<(), String> {
    call("context_rescan", &json!({})).await
}

pub async fn context_undo(message_id: &str, slug: &str) -> Result<(), String> {
    call(
        "context_undo",
        &json!({ "messageId": message_id, "slug": slug }),
    )
    .await
}
pub async fn merge_change(id: &str) -> Result<MergeOutcome, String> {
    call("merge_change", &json!({ "id": id })).await
}
pub async fn discard_change(id: &str) -> Result<(), String> {
    call("discard_change", &json!({ "id": id })).await
}
pub async fn create_worktree(name: Option<&str>) -> Result<ChangeSet, String> {
    call("create_worktree", &json!({ "name": name })).await
}
pub async fn rename_worktree(id: &str, name: &str) -> Result<(), String> {
    call("rename_worktree", &json!({ "id": id, "name": name })).await
}
pub async fn list_files(where_id: Option<&str>) -> Result<FileList, String> {
    call("list_files", &json!({ "where": where_id })).await
}
pub async fn read_file(where_id: Option<&str>, path: &str) -> Result<FileContent, String> {
    call("read_file", &json!({ "where": where_id, "path": path })).await
}
pub async fn write_file(
    where_id: Option<&str>,
    path: &str,
    text: &str,
    base: Option<&str>,
) -> Result<(), String> {
    call(
        "write_file",
        &json!({ "where": where_id, "path": path, "text": text, "base": base }),
    )
    .await
}
pub async fn file_diff(where_id: Option<&str>, path: &str) -> Result<String, String> {
    call("file_diff", &json!({ "where": where_id, "path": path })).await
}
pub async fn resolve_file(where_id: Option<&str>, path: &str) -> Result<String, String> {
    call("resolve_file", &json!({ "where": where_id, "path": path })).await
}
pub async fn resolve_folder(where_id: Option<&str>) -> Result<String, String> {
    call("resolve_folder", &json!({ "where": where_id })).await
}
pub async fn list_goals() -> Result<Vec<Goal>, String> {
    call("list_goals", &json!({})).await
}
pub async fn create_goal(input: &GoalInput) -> Result<Goal, String> {
    call("create_goal", &json!({ "input": input })).await
}
pub async fn approve_goal(
    id: &str,
    jobs: Option<&[crate::wire::PlannedJob]>,
) -> Result<Goal, String> {
    call("approve_goal", &json!({ "id": id, "jobs": jobs })).await
}
pub async fn answer_goal(id: &str, text: &str) -> Result<Goal, String> {
    call("answer_goal", &json!({ "id": id, "text": text })).await
}
pub async fn stop_goal(id: &str) -> Result<Goal, String> {
    call("stop_goal", &json!({ "id": id })).await
}
pub async fn remove_goal(id: &str) -> Result<(), String> {
    call("remove_goal", &json!({ "id": id })).await
}
pub async fn list_triggers() -> Result<Vec<Trigger>, String> {
    call("list_triggers", &json!({})).await
}
pub async fn add_trigger(input: &TriggerInput) -> Result<Trigger, String> {
    call("add_trigger", &json!({ "input": input })).await
}
pub async fn toggle_trigger(id: &str, enabled: bool) -> Result<Trigger, String> {
    call("toggle_trigger", &json!({ "id": id, "enabled": enabled })).await
}
pub async fn remove_trigger(id: &str) -> Result<(), String> {
    call("remove_trigger", &json!({ "id": id })).await
}
pub async fn run_trigger(id: &str) -> Result<(), String> {
    call("run_trigger", &json!({ "id": id })).await
}
pub async fn branch_status(where_id: Option<&str>) -> Result<BranchStatus, String> {
    call("branch_status", &json!({ "where": where_id })).await
}
pub async fn commit_all(where_id: Option<&str>, message: &str) -> Result<(), String> {
    call(
        "commit_all",
        &json!({ "where": where_id, "message": message }),
    )
    .await
}
pub async fn push_branch(where_id: Option<&str>) -> Result<(), String> {
    call("push_branch", &json!({ "where": where_id })).await
}
pub async fn open_branch_pr(where_id: Option<&str>) -> Result<String, String> {
    call("open_branch_pr", &json!({ "where": where_id })).await
}
pub async fn commit_log(where_id: Option<&str>, skip: f64) -> Result<CommitPage, String> {
    call("commit_log", &json!({ "where": where_id, "skip": skip })).await
}
pub async fn commit_detail(where_id: Option<&str>, hash: &str) -> Result<CommitDetail, String> {
    call("commit_detail", &json!({ "where": where_id, "hash": hash })).await
}
pub async fn commit_file_diff(
    where_id: Option<&str>,
    hash: &str,
    path: &str,
) -> Result<String, String> {
    call(
        "commit_file_diff",
        &json!({ "where": where_id, "hash": hash, "path": path }),
    )
    .await
}
pub async fn get_prefs() -> Result<Prefs, String> {
    call("get_prefs", &json!({})).await
}
pub async fn set_prefs(patch: &Value) -> Result<Prefs, String> {
    call("set_prefs", &json!({ "patch": patch })).await
}
pub async fn choose_clone_dir() -> Result<Option<Prefs>, String> {
    call("choose_clone_dir", &json!({})).await
}
pub async fn get_app_info() -> Result<AppInfo, String> {
    call("get_app_info", &json!({})).await
}
pub async fn get_project_setup() -> Result<Vec<String>, String> {
    call("get_project_setup", &json!({})).await
}
pub async fn set_project_setup(commands: &[String]) -> Result<(), String> {
    call("set_project_setup", &json!({ "commands": commands })).await
}
pub async fn get_project_checks() -> Result<legate_core::ProjectChecks, String> {
    call("get_project_checks", &json!({})).await
}
pub async fn set_project_checks(commands: &[String]) -> Result<(), String> {
    call("set_project_checks", &json!({ "commands": commands })).await
}
pub async fn request_review(id: &str) -> Result<legate_core::ProviderId, String> {
    call("request_review", &json!({ "id": id })).await
}
pub async fn prove_change(id: &str) -> Result<(), String> {
    call("prove_change", &json!({ "id": id })).await
}
pub async fn list_routines() -> Result<Vec<Routine>, String> {
    call("list_routines", &json!({})).await
}
pub async fn save_routine(routine: &Value) -> Result<(), String> {
    call("save_routine", &json!({ "routine": routine })).await
}
pub async fn remove_routine(id: &str) -> Result<(), String> {
    call("remove_routine", &json!({ "id": id })).await
}
pub async fn run_routine(id: &str) -> Result<JobRecord, String> {
    call("run_routine", &json!({ "id": id })).await
}
/// The Lead picked for the open project: "auto", a plan's id, or `None` before the first pick.
pub async fn get_project_lead() -> Result<Option<String>, String> {
    call("get_project_lead", &json!({})).await
}
/// Who leads the open project: its own pick, else the default from Settings.
pub async fn lead_choice() -> Result<Option<ProviderId>, String> {
    match get_project_lead().await? {
        Some(id) => Ok(ProviderId::parse(&id)),
        None => get_lead_plan().await,
    }
}
pub async fn set_project_lead(plan: Option<ProviderId>) -> Result<(), String> {
    call("set_project_lead", &json!({ "plan": plan })).await
}
pub async fn get_lead_plan() -> Result<Option<ProviderId>, String> {
    call("get_lead_plan", &json!({})).await
}
pub async fn set_lead_plan(plan: Option<ProviderId>) -> Result<(), String> {
    call("set_lead_plan", &json!({ "plan": plan })).await
}
pub async fn get_lead_model(provider: ProviderId) -> Result<Option<String>, String> {
    call("get_lead_model", &json!({ "provider": provider })).await
}
pub async fn set_lead_model(provider: ProviderId, model: Option<&str>) -> Result<(), String> {
    call(
        "set_lead_model",
        &json!({ "provider": provider, "model": model }),
    )
    .await
}
pub async fn list_efforts(provider: ProviderId) -> Result<Vec<String>, String> {
    call("list_efforts", &json!({ "provider": provider })).await
}
pub async fn lead_commands() -> Result<Vec<String>, String> {
    call("lead_commands", &json!({})).await
}
pub async fn get_lead_effort(provider: ProviderId) -> Result<Option<String>, String> {
    call("get_lead_effort", &json!({ "provider": provider })).await
}
pub async fn set_lead_effort(provider: ProviderId, effort: Option<&str>) -> Result<(), String> {
    call(
        "set_lead_effort",
        &json!({ "provider": provider, "effort": effort }),
    )
    .await
}
pub async fn get_lead_access() -> Result<JobAccess, String> {
    call("get_lead_access", &json!({})).await
}
pub async fn set_lead_access(access: JobAccess) -> Result<(), String> {
    call("set_lead_access", &json!({ "access": access })).await
}
/// An image picked for a Lead message: its file name and its bytes as a `data:` URL.
#[derive(Debug, Clone, PartialEq)]
pub struct Attached {
    pub name: String,
    pub data: String,
}

pub async fn send_lead(text: &str, images: &[Attached]) -> Result<LeadMessage, String> {
    let images = images
        .iter()
        .map(|image| json!({ "name": image.name, "data": image.data }))
        .collect::<Vec<_>>();
    call("send_lead", &json!({ "text": text, "images": images })).await
}

/// A job that works on a screen.
pub async fn submit_computer_job(
    job_type: JobType,
    prompt: &str,
    provider: Option<ProviderId>,
    access: Option<JobAccess>,
    computer: &legate_core::ComputerUse,
) -> Result<JobRecord, String> {
    call(
        "submit_computer_job",
        &json!({ "type": job_type, "prompt": prompt, "provider": provider, "access": access, "computer": computer }),
    )
    .await
}

/// A job held until a plan is about to reset with allowance left over.
pub async fn submit_spare_job(
    job_type: JobType,
    prompt: &str,
    provider: Option<ProviderId>,
    access: Option<JobAccess>,
    computer: Option<&legate_core::ComputerUse>,
) -> Result<JobRecord, String> {
    call(
        "submit_spare_job",
        &json!({ "type": job_type, "prompt": prompt, "provider": provider, "access": access, "computer": computer }),
    )
    .await
}

pub async fn list_screens() -> Result<Vec<legate_core::ScreenInfo>, String> {
    call("list_screens", &json!({})).await
}

/// Open a screen yourself: a browser to sign in to sites, a virtual desktop, or your own.
pub async fn open_screen(
    kind: legate_core::ScreenKind,
    mode: Option<legate_core::ScreenMode>,
    url: Option<&str>,
) -> Result<legate_core::ScreenInfo, String> {
    call(
        "open_screen",
        &json!({ "kind": kind, "mode": mode, "url": url }),
    )
    .await
}

pub async fn close_screen(id: &str) -> Result<(), String> {
    call("close_screen", &json!({ "id": id })).await
}

pub async fn dismiss_screen(id: &str) -> Result<(), String> {
    call("dismiss_screen", &json!({ "id": id })).await
}

pub async fn take_over_screen(id: &str) -> Result<(), String> {
    call("take_over_screen", &json!({ "id": id })).await
}

pub async fn hand_back_screen(id: &str) -> Result<(), String> {
    call("hand_back_screen", &json!({ "id": id })).await
}

pub async fn set_screen_mode(id: &str, mode: legate_core::ScreenMode) -> Result<(), String> {
    call("set_screen_mode", &json!({ "id": id, "mode": mode })).await
}

pub async fn screen_input(id: &str, input: &legate_core::PersonInput) -> Result<(), String> {
    call("screen_input", &json!({ "id": id, "input": input })).await
}

/// What computer use can do on this machine: `{ browser, virtual: { ready, missing, install,
/// note }, desktop }`.
pub async fn computer_status() -> Result<Value, String> {
    call("computer_status", &json!({})).await
}

pub async fn on_screens(
    on_event: impl FnMut(Vec<legate_core::ScreenInfo>) + 'static,
) -> Result<(), String> {
    listen("screens:update", on_event).await
}

/// An image attached to a Lead message, as a `data:` URL to show.
pub async fn read_attachment(path: &str) -> Result<String, String> {
    call("read_attachment", &json!({ "path": path })).await
}
pub async fn run_lead_proposal(
    message_id: &str,
    jobs: Option<&[ProposedJob]>,
) -> Result<Vec<JobRecord>, String> {
    call(
        "run_lead_proposal",
        &json!({ "messageId": message_id, "jobs": jobs }),
    )
    .await
}
pub async fn dismiss_lead_proposal(message_id: &str) -> Result<(), String> {
    call("dismiss_lead_proposal", &json!({ "messageId": message_id })).await
}
pub async fn answer_lead_approval(
    message_id: &str,
    approval_id: &str,
    allow: bool,
) -> Result<(), String> {
    call(
        "answer_lead_approval",
        &json!({ "messageId": message_id, "approvalId": approval_id, "allow": allow }),
    )
    .await
}
pub async fn list_lead_messages() -> Result<Vec<LeadMessage>, String> {
    call("list_lead_messages", &json!({})).await
}
pub async fn list_lead_chats() -> Result<Vec<LeadChat>, String> {
    call("list_lead_chats", &json!({})).await
}
pub async fn open_lead_chat(id: &str) -> Result<Vec<LeadMessage>, String> {
    call("open_lead_chat", &json!({ "id": id })).await
}
pub async fn open_chat_in_claude_app(id: &str) -> Result<(), String> {
    call("open_chat_in_claude_app", &json!({ "id": id })).await
}
pub async fn open_chat_in_terminal(id: &str, cols: f64, rows: f64) -> Result<TerminalInfo, String> {
    call(
        "open_chat_in_terminal",
        &json!({ "id": id, "cols": cols, "rows": rows }),
    )
    .await
}
pub async fn stop_lead(chat_id: Option<&str>) -> Result<Option<String>, String> {
    call("stop_lead", &json!({ "chatId": chat_id })).await
}
pub async fn reset_lead(direct: Option<ProviderId>) -> Result<(), String> {
    call("reset_lead", &json!({ "direct": direct })).await
}
pub async fn get_lead_mode() -> Result<Option<ProviderId>, String> {
    call("get_lead_mode", &json!({})).await
}
pub async fn rename_lead_chat(id: &str, title: &str) -> Result<(), String> {
    call("rename_lead_chat", &json!({ "id": id, "title": title })).await
}
pub async fn remove_lead_chat(id: &str) -> Result<(), String> {
    call("remove_lead_chat", &json!({ "id": id })).await
}
pub async fn open_terminal(
    provider: &str,
    cols: f64,
    rows: f64,
    worktree: Option<&str>,
    prompt: Option<&str>,
) -> Result<TerminalInfo, String> {
    call("open_terminal", &json!({ "provider": provider, "cols": cols, "rows": rows, "worktree": worktree, "prompt": prompt })).await
}
pub async fn write_terminal(id: &str, data: &str) -> Result<(), String> {
    call("write_terminal", &json!({ "id": id, "data": data })).await
}
pub async fn claim_terminal(id: &str) -> Result<(), String> {
    call("claim_terminal", &json!({ "id": id })).await
}
pub async fn resize_terminal(id: &str, cols: f64, rows: f64) -> Result<(), String> {
    call(
        "resize_terminal",
        &json!({ "id": id, "cols": cols, "rows": rows }),
    )
    .await
}
pub async fn release_window() -> Result<(), String> {
    call("release_window", &json!({})).await
}
pub async fn close_terminal(id: &str) -> Result<(), String> {
    call("close_terminal", &json!({ "id": id })).await
}
pub async fn sleep_terminal(id: &str) -> Result<bool, String> {
    call("sleep_terminal", &json!({ "id": id })).await
}
pub async fn wake_terminal(id: &str, cols: f64, rows: f64) -> Result<Option<TerminalInfo>, String> {
    call(
        "wake_terminal",
        &json!({ "id": id, "cols": cols, "rows": rows }),
    )
    .await
}
pub async fn list_terminals() -> Result<Vec<TerminalInfo>, String> {
    call("list_terminals", &json!({})).await
}
pub async fn list_project_terminals() -> Result<Vec<TerminalInfo>, String> {
    call("list_project_terminals", &json!({})).await
}
pub async fn restore_terminals(cols: f64, rows: f64) -> Result<Vec<TerminalInfo>, String> {
    call("restore_terminals", &json!({ "cols": cols, "rows": rows })).await
}
pub async fn terminal_snapshot(id: &str) -> Result<String, String> {
    call("terminal_snapshot", &json!({ "id": id })).await
}
pub async fn note_window_focus() -> Result<(), String> {
    call("note_window_focus", &json!({})).await
}
pub async fn set_window_sight(focused: bool, visible: bool) -> Result<(), String> {
    call(
        "set_window_sight",
        &json!({ "focused": focused, "visible": visible }),
    )
    .await
}
/// `minimize`, `toggle_maximize`, `close`, `drag` or `state`. Answers whether the window is
/// now maximized.
pub async fn window_control(action: &str) -> Result<bool, String> {
    call("window_control", &json!({ "action": action })).await
}

/// Cuts this window to `keep` minus `cut` (physical pixels from the page's corner); empty
/// `keep` gives back the plain rectangle.
pub async fn set_window_shape<T: Serialize>(keep: &[T], cut: &[T]) -> Result<(), String> {
    call("set_window_shape", &json!({ "keep": keep, "cut": cut })).await
}

/// True inside the desktop shell; false in a plain browser, which has its own frame.
pub fn in_desktop() -> bool {
    web_sys::window()
        .map(|window| {
            js_sys::Reflect::has(&window, &JsValue::from_str("__TAURI__")).unwrap_or(false)
        })
        .unwrap_or(false)
}

pub async fn new_window() -> Result<(), String> {
    call("new_window", &json!({})).await
}
pub async fn pop_out_terminal(id: &str) -> Result<(), String> {
    call("pop_out_terminal", &json!({ "id": id })).await
}
pub async fn popped_out() -> Result<Vec<String>, String> {
    call("popped_out", &json!({})).await
}
pub async fn pop_out_panel(tab: &str) -> Result<(), String> {
    call("pop_out_panel", &json!({ "tab": tab })).await
}
pub async fn close_panel(tab: &str) -> Result<(), String> {
    call("close_panel", &json!({ "tab": tab })).await
}
pub async fn popped_panels() -> Result<Vec<String>, String> {
    call("popped_panels", &json!({})).await
}
pub async fn open_file(where_id: Option<&str>, path: &str) -> Result<(), String> {
    call("open_file", &json!({ "where": where_id, "path": path })).await
}
pub async fn reveal_project(path: &str) -> Result<(), String> {
    call("reveal_project", &json!({ "path": path })).await
}
pub async fn reveal_folder(where_id: Option<&str>) -> Result<(), String> {
    call("reveal_folder", &json!({ "where": where_id })).await
}
pub async fn open_data_dir() -> Result<(), String> {
    call("open_data_dir", &json!({})).await
}

pub async fn on_jobs(on_event: impl FnMut(JobRecord) + 'static) -> Result<(), String> {
    listen("jobs:update", on_event).await
}
pub async fn on_plans(on_event: impl FnMut(Vec<PlanStatus>) + 'static) -> Result<(), String> {
    listen("plans:update", on_event).await
}
pub async fn on_changes(on_event: impl FnMut(Vec<ChangeSet>) + 'static) -> Result<(), String> {
    listen("changes:update", on_event).await
}
pub async fn on_goals(on_event: impl FnMut(Goal) + 'static) -> Result<(), String> {
    listen("goals:update", on_event).await
}
pub async fn on_triggers(on_event: impl FnMut(Vec<Trigger>) + 'static) -> Result<(), String> {
    listen("triggers:update", on_event).await
}
pub async fn on_prefs(on_event: impl FnMut(Prefs) + 'static) -> Result<(), String> {
    listen("prefs:update", on_event).await
}
pub async fn on_lead(on_event: impl FnMut(LeadUpdate) + 'static) -> Result<(), String> {
    listen("lead:update", on_event).await
}
/// Chats the chat sync changed: mirrored from Claude Code sessions, or given new turns typed
/// in the Claude app or the CLI.
pub async fn on_chats(on_event: impl FnMut(Vec<String>) + 'static) -> Result<(), String> {
    listen("chats:update", on_event).await
}
pub async fn on_terminal_data(on_event: impl FnMut(TerminalData) + 'static) -> Result<(), String> {
    listen("terminals:data", on_event).await
}
pub async fn on_terminal_update(
    on_event: impl FnMut(TerminalUpdate) + 'static,
) -> Result<(), String> {
    listen("terminals:update", on_event).await
}
pub async fn on_popped_out(on_event: impl FnMut(Vec<String>) + 'static) -> Result<(), String> {
    listen("terminals:popped", on_event).await
}
pub async fn on_popped_panels(on_event: impl FnMut(Vec<String>) + 'static) -> Result<(), String> {
    listen("panels:popped", on_event).await
}

// Component-scoped versions of the events above: they end when the Subscription is dropped.

pub async fn watch_changes(
    on_event: impl FnMut(Vec<ChangeSet>) + 'static,
) -> Result<Subscription, String> {
    subscribe("changes:update", on_event).await
}

pub async fn watch_goals(on_event: impl FnMut(Goal) + 'static) -> Result<Subscription, String> {
    subscribe("goals:update", on_event).await
}
pub async fn watch_triggers(
    on_event: impl FnMut(Vec<Trigger>) + 'static,
) -> Result<Subscription, String> {
    subscribe("triggers:update", on_event).await
}
pub async fn watch_lead(
    on_event: impl FnMut(LeadUpdate) + 'static,
) -> Result<Subscription, String> {
    subscribe("lead:update", on_event).await
}
pub async fn watch_terminal_update(
    on_event: impl FnMut(TerminalUpdate) + 'static,
) -> Result<Subscription, String> {
    subscribe("terminals:update", on_event).await
}
