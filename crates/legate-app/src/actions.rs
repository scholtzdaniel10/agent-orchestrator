//! One method per `OrchestratorApi` call. Each future is `'static` so it can be
//! spawned on the local set from a `Send` command.

use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use legate_core::{
    BranchStatus, FileContent, FileList, JobAccess, JobRecord, JobStatus, JobType, LeadChat,
    LeadMessage, ModelOption, PlanStatus, Prefs, ProjectEntry, ProjectInfo, ProjectWorktree,
    ProviderId, SkillsState, TerminalInfo, plan_of,
};
use legate_git::{
    CommitDetail, CommitPage, GitError, GuardJob, ListedName, MergeOutcome, OpenedPr, PAGE,
    SourceControl, Worktrees, assert_worktree_idle, parse_setup_commands, parse_worktree_name,
    require_hash,
};
use legate_lead::{
    Firing, Goal, GoalSource, LeadError, NewGoal, NewTrigger, PlannedJob, QuickJob, Trigger,
    fresh_firings, github_facts, is_scheduled, is_trigger_kind, new_trigger,
};
use legate_pty::{OpenOptions, ShellOptions};
use legate_router::{SubmitAccess, SubmitExtra, system_now_ms};
use legate_store::WorktreeNameRow;
use serde_json::Value;

use crate::error::AppError;
use crate::event::AppEvent;
use crate::options::{GoalInput, TerminalKind, TriggerInput, UsageOutcome, WorktreePick};
use crate::paths::is_folder;
use crate::session::{
    Task, World, fail, mirror_project, publish_plans, ready, skills_state, sync_models,
};
use crate::usage::UsageTrigger;

const GONE: &str = "That worktree folder is gone. It may have been merged or discarded.";
const NOT_A_REPO: &str = "This folder is not a git repository, so it cannot have worktrees.";
/// The most worktrees one plan review compares.
const MAX_PLAN_CHANGES: usize = 16;

fn lead_err(err: LeadError) -> AppError {
    AppError::message(err.to_string())
}

fn git_err(err: GitError) -> AppError {
    AppError::message(err.to_string())
}

fn job_status(status: JobStatus) -> &'static str {
    match status {
        JobStatus::Queued => "queued",
        JobStatus::Running => "running",
        JobStatus::Done => "done",
        JobStatus::Failed => "failed",
    }
}

fn guard_of(job: &JobRecord) -> GuardJob {
    GuardJob {
        status: job_status(job.status).to_string(),
        change: job.change.clone(),
        owner_id: job.owner_id.clone(),
        heartbeat_at: job.heartbeat_at,
    }
}

impl World {
    fn refuse_pr(&self) -> Result<(), AppError> {
        let busy = self
            .orch
            .list()
            .iter()
            .any(|job| matches!(job.status, JobStatus::Queued | JobStatus::Running));
        if busy {
            return Err(AppError::message(
                "Wait for running jobs to finish, or stop them, before opening a pull request.",
            ));
        }
        Ok(())
    }

    pub fn submit_job(
        &self,
        job_type: JobType,
        prompt: String,
        provider: Option<ProviderId>,
        access: Option<JobAccess>,
        group: Option<String>,
    ) -> Task<JobRecord> {
        if prompt.trim().is_empty() {
            return fail("empty prompt");
        }
        let orch = Rc::clone(&self.orch);
        Box::pin(async move {
            let group = group.filter(|value| !value.is_empty() && value.len() <= 64);
            Ok(orch.submit(
                job_type,
                &prompt,
                provider,
                access.map(SubmitAccess::Level),
                SubmitExtra {
                    group,
                    ..SubmitExtra::default()
                },
            ))
        })
    }

    /// A job that works on a screen.
    pub fn submit_computer_job(
        &self,
        job_type: JobType,
        prompt: String,
        provider: Option<ProviderId>,
        access: Option<JobAccess>,
        computer: legate_core::ComputerUse,
    ) -> Task<JobRecord> {
        if prompt.trim().is_empty() {
            return fail("empty prompt");
        }
        let orch = Rc::clone(&self.orch);
        Box::pin(async move {
            Ok(orch.submit(
                job_type,
                &prompt,
                provider,
                access.map(SubmitAccess::Level),
                SubmitExtra {
                    computer: Some(computer),
                    ..SubmitExtra::default()
                },
            ))
        })
    }

    /// A job held until a plan is about to reset with allowance left over.
    pub fn submit_spare_job(
        &self,
        job_type: JobType,
        prompt: String,
        provider: Option<ProviderId>,
        access: Option<JobAccess>,
        computer: Option<legate_core::ComputerUse>,
    ) -> Task<JobRecord> {
        if prompt.trim().is_empty() {
            return fail("empty prompt");
        }
        let orch = Rc::clone(&self.orch);
        Box::pin(async move {
            Ok(orch.submit(
                job_type,
                &prompt,
                provider,
                access.map(SubmitAccess::Level),
                SubmitExtra {
                    computer,
                    when_spare: true,
                    ..SubmitExtra::default()
                },
            ))
        })
    }

    pub fn list_screens(&self) -> Task<Vec<legate_core::ScreenInfo>> {
        ready(Ok(self.screens.list()))
    }

    /// The person opens a screen themselves, for example to sign in to a site once so later
    /// jobs find it signed in.
    pub fn open_screen(
        &self,
        kind: legate_core::ScreenKind,
        mode: Option<legate_core::ScreenMode>,
        url: Option<String>,
    ) -> Task<legate_core::ScreenInfo> {
        let hub = Arc::clone(&self.screens);
        Box::pin(async move {
            let title = match kind {
                legate_core::ScreenKind::Browser => "Your browser session",
                legate_core::ScreenKind::Virtual => "Virtual desktop",
                legate_core::ScreenKind::Desktop => "Your desktop",
            };
            let request = legate_computer::OpenRequest {
                kind,
                mode,
                url,
                title: title.to_string(),
                job: None,
                access: JobAccess::Read,
            };
            let opened = tokio::spawn(async move { hub.open(request).await })
                .await
                .map_err(|err| AppError::message(err.to_string()))?;
            let (info, _) = opened.map_err(|err| AppError::message(err.to_string()))?;
            Ok(info)
        })
    }

    pub fn close_screen(&self, id: String) -> Task<()> {
        let hub = Arc::clone(&self.screens);
        Box::pin(async move {
            let _ = tokio::spawn(async move { hub.close(&id).await }).await;
            Ok(())
        })
    }

    pub fn dismiss_screen(&self, id: String) -> Task<()> {
        self.screens.dismiss(&id);
        ready(Ok(()))
    }

    pub fn take_over_screen(&self, id: String) -> Task<()> {
        ready(
            self.screens
                .take_over(&id)
                .map_err(|err| AppError::message(err.to_string())),
        )
    }

    pub fn hand_back_screen(&self, id: String) -> Task<()> {
        ready(
            self.screens
                .hand_back(&id)
                .map_err(|err| AppError::message(err.to_string())),
        )
    }

    pub fn set_screen_mode(&self, id: String, mode: legate_core::ScreenMode) -> Task<()> {
        let hub = Arc::clone(&self.screens);
        Box::pin(async move {
            let changed = tokio::spawn(async move { hub.set_mode(&id, mode).await })
                .await
                .map_err(|err| AppError::message(err.to_string()))?;
            changed.map_err(|err| AppError::message(err.to_string()))
        })
    }

    pub fn screen_input(&self, id: String, input: legate_core::PersonInput) -> Task<()> {
        let hub = Arc::clone(&self.screens);
        Box::pin(async move {
            let done = tokio::spawn(async move { hub.person_input(&id, input).await })
                .await
                .map_err(|err| AppError::message(err.to_string()))?;
            done.map_err(|err| AppError::message(err.to_string()))
        })
    }

    /// What computer use can do on this machine, for Settings.
    pub fn computer_status(&self) -> Task<Value> {
        let prefs = self.settings.borrow().prefs().computer;
        Box::pin(async move {
            let browser = legate_computer::browser::find_browser(&prefs.browser)
                .map(|path| path.display().to_string());
            let distro = Some(prefs.wsl_distro.clone()).filter(|distro| !distro.is_empty());
            let host = legate_computer::virtual_display::Host::default_for_platform(distro);
            let virtual_desktop =
                tokio::spawn(async move { legate_computer::virtual_display::check(&host).await })
                    .await
                    .map_err(|err| AppError::message(err.to_string()))?;
            Ok(serde_json::json!({
                "browser": browser,
                "virtual": {
                    "ready": virtual_desktop.ready,
                    "missing": virtual_desktop.missing,
                    "install": virtual_desktop.install,
                    "note": virtual_desktop.note,
                },
                "desktop": cfg!(windows),
            }))
        })
    }

    pub fn list_jobs(&self) -> Task<Vec<JobRecord>> {
        let jobs = self.orch.list();
        ready(Ok(jobs))
    }

    pub fn search_history(
        &self,
        query: String,
        limit: Option<usize>,
    ) -> Task<Vec<legate_core::SearchHit>> {
        ready(
            self.store
                .search(
                    &self.project.borrow(),
                    &query,
                    limit.unwrap_or(legate_core::DEFAULT_SEARCH_LIMIT),
                )
                .map_err(|err| AppError::message(err.to_string())),
        )
    }

    pub fn get_job(&self, id: String) -> Task<Option<JobRecord>> {
        ready(
            self.store
                .get_job(&id)
                .map_err(|err| AppError::message(err.to_string())),
        )
    }

    pub fn cancel_job(&self, id: String) -> Task<JobRecord> {
        if id.is_empty() || id.len() > 64 {
            return fail("invalid job id");
        }
        let orch = Rc::clone(&self.orch);
        Box::pin(async move {
            orch.cancel(&id)
                .map_err(|err| AppError::message(err.to_string()))
        })
    }

    pub fn refresh_usage(&self) -> Task<UsageOutcome> {
        self.begin_usage(UsageTrigger::Manual)
    }

    pub fn set_cursor_reading(&self, used_percent: f64, resets_at: i64) -> Task<UsageOutcome> {
        let now = system_now_ms();
        let reading =
            match legate_router::dashboard_reading(Some(used_percent), Some(resets_at), now) {
                Ok(reading) => reading,
                Err(message) => return ready(Ok(UsageOutcome::failure(message))),
            };
        let store = Rc::clone(&self.store);
        let events = self.events.clone();
        let orch = Rc::clone(&self.orch);
        let settings = Rc::clone(&self.settings);
        Box::pin(async move {
            store
                .save_windows(
                    "cursor",
                    &[legate_store::NewWindow {
                        name: reading.name.to_string(),
                        utilization: reading.utilization,
                        resets_at: Some(reading.resets_at),
                    }],
                    now,
                )
                .map_err(|err| AppError::message(err.to_string()))?;
            let plans = crate::session::plan_list(&orch, &settings.borrow(), &store);
            let _ = events.send(AppEvent::Plans(plans));
            Ok(UsageOutcome::success())
        })
    }

    pub fn clear_cursor_reading(&self) -> Task<()> {
        let store = Rc::clone(&self.store);
        let orch = Rc::clone(&self.orch);
        let settings = Rc::clone(&self.settings);
        let events = self.events.clone();
        Box::pin(async move {
            store
                .delete_window("cursor", legate_router::DASHBOARD_WINDOW)
                .map_err(|err| AppError::message(err.to_string()))?;
            let plans = crate::session::plan_list(&orch, &settings.borrow(), &store);
            let _ = events.send(AppEvent::Plans(plans));
            Ok(())
        })
    }

    pub fn take_over_job(&self, id: String, cols: i64, rows: i64) -> Task<TerminalInfo> {
        if id.is_empty() || id.len() > 64 {
            return fail("invalid job id");
        }
        let orch = Rc::clone(&self.orch);
        let terms = self.terms.clone();
        let trees = Worktrees::new(&self.worktrees_dir);
        let project = self.project.borrow().clone();
        let push = self.change_push.clone();
        Box::pin(async move {
            let job = orch
                .get(&id)
                .ok_or_else(|| AppError::message("That job is gone."))?;
            let (provider, session) = match (job.provider, job.session_id.clone()) {
                (Some(provider), Some(session)) => (provider, session),
                _ => {
                    return Err(AppError::message(
                        "This job has not started a session yet. Try again in a moment.",
                    ));
                }
            };
            let mut opts = OpenOptions {
                resume: Some(session),
                cwd: Some(orch.project_of(&job.id).unwrap_or(project)),
                ..OpenOptions::default()
            };
            if let Some(change) = job.change.clone() {
                let folder = trees.folder(&change).map_err(git_err)?;
                if !is_folder(&folder) {
                    return Err(AppError::message(GONE));
                }
                opts.cwd = Some(folder.to_string_lossy().into_owned());
                opts.change = Some(change);
            }
            if matches!(job.status, JobStatus::Running | JobStatus::Queued) {
                let _ = orch.cancel(&job.id);
            }
            let info = terms
                .open(provider, cols as f64, rows as f64, opts)
                .await
                .map_err(|err| AppError::message(err.to_string()))?;
            if job.change.is_some() {
                push.spawn();
            }
            Ok(info)
        })
    }

    pub fn list_plans(&self) -> Task<Vec<PlanStatus>> {
        let plans = crate::session::plan_list(&self.orch, &self.settings.borrow(), &self.store);
        ready(Ok(plans))
    }

    pub fn recheck_plans(&self) -> Task<Vec<PlanStatus>> {
        let orch = Rc::clone(&self.orch);
        let lead = self.current_lead();
        let settings = Rc::clone(&self.settings);
        let store = Rc::clone(&self.store);
        let events = self.events.clone();
        Box::pin(async move {
            orch.recheck().await;
            lead.recheck().await.map_err(lead_err)?;
            let plans = crate::session::plan_list(&orch, &settings.borrow(), &store);
            let _ = events.send(AppEvent::Plans(plans.clone()));
            Ok(plans)
        })
    }

    fn wake(&self, provider: ProviderId) -> Result<(), AppError> {
        let plan = plan_of(provider);
        self.store
            .clear_resting(plan.as_str())
            .map_err(|err| AppError::message(err.to_string()))?;
        self.orch.wake(plan);
        Ok(())
    }

    pub fn wake_plan(&self, provider: ProviderId) -> Task<Vec<PlanStatus>> {
        if let Err(err) = self.wake(provider) {
            return ready(Err(err));
        }
        let plans = crate::session::plan_list(&self.orch, &self.settings.borrow(), &self.store);
        let _ = self.events.send(AppEvent::Plans(plans.clone()));
        ready(Ok(plans))
    }

    pub fn list_models(&self, provider: ProviderId) -> Task<Vec<ModelOption>> {
        let claude = Rc::new(self.claude.clone());
        let codex = self.codex.clone();
        let cursor = self.cursor.clone();
        let grok = self.grok.clone();
        let local = self.local.clone();
        Box::pin(async move {
            let models = match provider {
                ProviderId::Claude => claude.list_models().await,
                ProviderId::Codex => codex.list_models().await,
                ProviderId::Grok => grok.list_models().await,
                ProviderId::Local => local.list_models().await,
                ProviderId::Cursor => cursor.list_models().await,
            };
            Ok(models)
        })
    }

    /// The effort levels a plan's CLI lists; empty when it takes none.
    pub fn list_efforts(&self, provider: ProviderId) -> Task<Vec<String>> {
        let claude = Rc::new(self.claude.clone());
        let codex = self.codex.clone();
        Box::pin(async move {
            Ok(match provider {
                ProviderId::Claude => claude.list_efforts().await,
                ProviderId::Codex => codex.list_efforts().await,
                ProviderId::Cursor | ProviderId::Grok | ProviderId::Local => Vec::new(),
            })
        })
    }

    pub fn set_model(&self, provider: ProviderId, model: Option<String>) -> Task<()> {
        if let Some(model) = &model
            && !legate_core::is_valid_model(model)
        {
            return fail("invalid model name");
        }
        let settings = Rc::clone(&self.settings);
        let models = std::sync::Arc::clone(&self.models);
        let orch = Rc::clone(&self.orch);
        let store = Rc::clone(&self.store);
        let events = self.events.clone();
        Box::pin(async move {
            settings
                .borrow_mut()
                .set_model(provider, model.as_deref())
                .map_err(|err| AppError::message(err.to_string()))?;
            sync_models(&settings.borrow(), &models);
            let plans = crate::session::plan_list(&orch, &settings.borrow(), &store);
            let _ = events.send(AppEvent::Plans(plans));
            Ok(())
        })
    }

    pub fn get_project(&self) -> Task<ProjectInfo> {
        let trees = Worktrees::new(&self.worktrees_dir);
        let project = self.project.borrow().clone();
        Box::pin(async move { Ok(trees.info(Path::new(&project)).await) })
    }

    pub fn list_projects(&self) -> Task<Vec<ProjectEntry>> {
        let active = self.project.borrow().clone();
        let mut paths = self
            .settings
            .borrow()
            .projects()
            .into_iter()
            .filter(|path| is_folder(Path::new(path)))
            .collect::<Vec<_>>();
        if paths.is_empty() {
            paths.push(active.clone());
        }
        let orch = Rc::clone(&self.orch);
        let store = Rc::clone(&self.store);
        let tracker = Rc::clone(&self.setup_tracker);
        let root = self.worktrees_dir.clone();
        Box::pin(async move {
            let mut entries = Vec::new();
            for path in paths {
                entries.push(describe(&orch, &store, &tracker, &root, &path, path == active).await);
            }
            Ok(entries)
        })
    }

    pub fn choose_project(&self, path: String) -> Task<ProjectInfo> {
        if !is_folder(Path::new(&path)) {
            return fail("unknown project");
        }
        self.finish_activate(path)
    }

    pub fn switch_project(&self, path: String) -> Task<ProjectInfo> {
        if !self
            .settings
            .borrow()
            .projects()
            .iter()
            .any(|item| item == &path)
            || !is_folder(Path::new(&path))
        {
            return fail("unknown project");
        }
        self.finish_activate(path)
    }

    pub fn finish_activate(&self, path: String) -> Task<ProjectInfo> {
        let world = self.this.borrow().upgrade().expect("service owns world");
        let generation = self.switch_generation.get().wrapping_add(1);
        self.switch_generation.set(generation);
        Box::pin(async move {
            let lead = world.prepare_lead(&path).await?;
            if world.switch_generation.get() != generation {
                return Err(AppError::message(
                    "Project switch superseded by a newer request",
                ));
            }
            world
                .settings
                .borrow_mut()
                .set_project(&path)
                .map_err(|err| AppError::message(err.to_string()))?;
            mirror_project(&world, &path);
            world.reload();
            world.change_push.spawn();
            for job in world.orch.list() {
                let _ = world.events.send(AppEvent::Job(job));
            }
            for message in lead.messages() {
                let _ = world.events.send(AppEvent::Lead {
                    message,
                    chat_id: lead.view_chat(),
                });
            }
            publish_plans(&world);
            Ok(Worktrees::new(&world.worktrees_dir)
                .info(Path::new(&path))
                .await)
        })
    }

    pub fn remove_project(&self, path: String) -> Task<()> {
        if path.is_empty() {
            return fail("unknown project");
        }
        match self.settings.borrow_mut().remove_project(&path) {
            Ok(()) => ready(Ok(())),
            Err(err) => ready(Err(AppError::message(err.to_string()))),
        }
    }

    pub fn github_available(&self) -> Task<bool> {
        let client = clone_github();
        Box::pin(async move { Ok(client.available().await) })
    }

    pub fn github_repos(&self) -> Task<Vec<legate_core::GithubRepo>> {
        let client = clone_github();
        Box::pin(async move { Ok(client.repos().await) })
    }

    pub fn github_clone(&self, name: String, parent: String) -> Task<ProjectInfo> {
        if !valid_repo(&name) {
            return fail("invalid repository name");
        }
        if !is_folder(Path::new(&parent)) {
            return fail("unknown project");
        }
        let client = clone_github();
        let world = self.this.borrow().upgrade().expect("service owns world");
        Box::pin(async move {
            let cloned = client
                .clone(&name, Path::new(&parent))
                .await
                .map_err(git_err)?;
            world
                .finish_activate(cloned.to_string_lossy().into_owned())
                .await
        })
    }

    pub fn github_open_pr(&self, title: String, body: String) -> Task<OpenedPr> {
        if title.trim().is_empty()
            || title.len() > 120
            || title.contains('\n')
            || title.contains('\r')
        {
            return fail("invalid title");
        }
        if body.len() > 4000 {
            return fail("invalid description");
        }
        if let Err(err) = self.refuse_pr() {
            return ready(Err(err));
        }
        let client = clone_github();
        let project = self.project.borrow().clone();
        let push = self.change_push.clone();
        Box::pin(async move {
            let opened = client
                .open_pr(Path::new(&project), &title, &body)
                .await
                .map_err(git_err)?;
            push.spawn();
            Ok(opened)
        })
    }

    pub fn setup_status(&self) -> Task<Vec<legate_lead::Requirement>> {
        let setup = SetupHold {
            codex: self.codex.clone(),
            claude: self.claude.clone(),
            cursor: self.cursor.clone(),
        };
        Box::pin(async move { Ok(setup.run().await) })
    }

    pub fn setup_sign_in(&self, id: String) -> Task<TerminalInfo> {
        let label = match id.as_str() {
            "claude" => "Claude Code CLI",
            "codex" => "Codex CLI",
            "cursor" => "Cursor CLI",
            "gh" => "GitHub CLI",
            _ => return fail("unknown setup tool"),
        };
        let line = sign_in_line(&id, &self.claude, &self.cursor, &self.codex);
        let terms = self.terms.clone();
        let sign_in = Rc::clone(&self.sign_in);
        let home = home_dir();
        Box::pin(async move {
            let info = terms
                .open_shell(ShellOptions {
                    cwd: home,
                    change: None,
                    title: format!("sign in · {label}"),
                    commands: vec![line],
                    cols: 100.0,
                    rows: 28.0,
                })
                .map_err(|err| AppError::message(err.to_string()))?;
            sign_in.borrow_mut().insert(info.id.clone());
            Ok(info)
        })
    }

    /// Settings → Updates: each CLI's installed version (from Setup) and its latest release.
    pub fn cli_updates(&self) -> Task<Vec<legate_lead::CliUpdate>> {
        let setup = SetupHold {
            codex: self.codex.clone(),
            claude: self.claude.clone(),
            cursor: self.cursor.clone(),
        };
        Box::pin(async move {
            let rows = setup.run().await;
            Ok(legate_lead::check_updates(&rows).await)
        })
    }

    /// Runs each chosen CLI's own updater. On Windows that is a PowerShell window of its own,
    /// and this resolves when the window closes so the caller can check again; elsewhere it is
    /// a Legate terminal tab, returned as soon as it opens.
    pub fn run_cli_updates(&self, ids: Vec<String>) -> Task<Option<TerminalInfo>> {
        let steps: Vec<(String, String)> = ids
            .iter()
            .filter_map(|id| update_step(id, &self.claude, &self.cursor))
            .collect();
        if steps.is_empty() {
            return fail("Nothing to update.");
        }
        if cfg!(windows) {
            let script = legate_lead::update_script(&steps);
            return Box::pin(async move {
                run_update_window(&script).await.map_err(|err| {
                    AppError::message(format!("Could not open PowerShell: {err}"))
                })?;
                Ok(None)
            });
        }
        let terms = self.terms.clone();
        let home = home_dir();
        Box::pin(async move {
            let info = terms
                .open_shell(ShellOptions {
                    cwd: home,
                    change: None,
                    title: "update CLIs".to_string(),
                    commands: steps.into_iter().map(|(_, line)| line).collect(),
                    cols: 100.0,
                    rows: 28.0,
                })
                .map_err(|err| AppError::message(err.to_string()))?;
            Ok(Some(info))
        })
    }

    pub fn skills_get(&self) -> Task<SkillsState> {
        ready(Ok(skills_state(self)))
    }

    pub fn skills_add(&self, folder: String) -> Task<SkillsState> {
        if !is_folder(Path::new(&folder)) {
            return fail("Folder not found.");
        }
        let mut folders = self.settings.borrow().skill_folders();
        folders.push(folder);
        self.write_skills(folders)
    }

    pub fn skills_remove(&self, folder: String) -> Task<SkillsState> {
        let folders = self
            .settings
            .borrow()
            .skill_folders()
            .into_iter()
            .filter(|entry| entry != &folder)
            .collect::<Vec<_>>();
        self.write_skills(folders)
    }

    pub fn skills_reload(&self) -> Task<SkillsState> {
        let folders = self.settings.borrow().skill_folders();
        self.write_skills(folders)
    }

    fn write_skills(&self, folders: Vec<String>) -> Task<SkillsState> {
        let refs = folders.iter().map(String::as_str).collect::<Vec<_>>();
        if let Err(err) = self.settings.borrow_mut().set_skill_folders(&refs) {
            return ready(Err(AppError::message(err.to_string())));
        }
        self.reapply_skills();
        ready(Ok(skills_state(self)))
    }

    pub fn list_changes(&self) -> Task<Vec<legate_core::ChangeSet>> {
        let push = self.change_push.clone();
        Box::pin(async move { Ok(push.collect_pub().await) })
    }

    pub fn change_diff(&self, id: String) -> Task<String> {
        if !is_change_id(&id) {
            return fail("invalid change id");
        }
        let trees = Worktrees::new(&self.worktrees_dir);
        let project = self.project.borrow().clone();
        Box::pin(async move { trees.diff(Path::new(&project), &id).await.map_err(git_err) })
    }

    pub fn context_status(&self) -> Task<legate_core::ContextStatus> {
        let context = Rc::clone(&self.context);
        let project = self.project.borrow().clone();
        Box::pin(async move { Ok(context.status(&project).await) })
    }

    /// Create or check a private repo, clone it and link it.
    pub fn context_link(
        &self,
        name_with_owner: String,
        create: bool,
    ) -> Task<legate_core::ContextStatus> {
        if !legate_core::context::is_repo_name(&name_with_owner) {
            return fail("Use owner/name for the repo.");
        }
        let context = Rc::clone(&self.context);
        let project = self.project.borrow().clone();
        Box::pin(async move {
            context.link(&name_with_owner, create, &project).await?;
            Ok(context.status(&project).await)
        })
    }

    /// Forget a repo and delete its clone on this computer.
    pub fn context_unlink(&self, name_with_owner: String) -> Task<legate_core::ContextStatus> {
        if !legate_core::context::is_repo_name(&name_with_owner) {
            return fail("Use owner/name for the repo.");
        }
        if let Err(err) = self.context.unlink(&name_with_owner) {
            return ready(Err(err));
        }
        let context = Rc::clone(&self.context);
        let project = self.project.borrow().clone();
        Box::pin(async move {
            context.refresh(&project).await;
            Ok(context.status(&project).await)
        })
    }

    pub fn context_make_default(
        &self,
        name_with_owner: String,
    ) -> Task<legate_core::ContextStatus> {
        if !legate_core::context::is_repo_name(&name_with_owner) {
            return fail("Use owner/name for the repo.");
        }
        if let Err(err) = self.context.make_default(&name_with_owner) {
            return ready(Err(err));
        }
        let context = Rc::clone(&self.context);
        let project = self.project.borrow().clone();
        Box::pin(async move {
            context.refresh(&project).await;
            Ok(context.status(&project).await)
        })
    }

    /// Save the open project's context settings: its repo, extra folders and automatic scans.
    pub fn context_set_project(
        &self,
        settings: legate_core::ProjectContextSettings,
    ) -> Task<legate_core::ContextStatus> {
        let context = Rc::clone(&self.context);
        let project = self.project.borrow().clone();
        Box::pin(async move {
            context.set_project(&project, settings).await?;
            Ok(context.status(&project).await)
        })
    }

    /// Scout every file of the open project again.
    pub fn context_rescan(&self) -> Task<()> {
        let context = Rc::clone(&self.context);
        let project = self.project.borrow().clone();
        Box::pin(async move {
            context.rescan(&project).await;
            Ok(())
        })
    }

    /// Undo a decision the Lead saved, and take it off its message.
    pub fn context_undo(&self, message_id: String, slug: String) -> Task<()> {
        if !legate_core::context::is_slug(&slug) {
            return fail("That is not a context entry.");
        }
        let context = Rc::clone(&self.context);
        let project = self.project.borrow().clone();
        let lead = self.current_lead();
        Box::pin(async move {
            context.undo(&project, &slug).await?;
            lead.forget_saved_context(&message_id, &slug);
            Ok(())
        })
    }

    /// How the worktrees `ids` (one plan's) touch each other.
    pub fn plan_coupling(&self, ids: Vec<String>) -> Task<legate_core::Coupling> {
        if ids.len() > MAX_PLAN_CHANGES || !ids.iter().all(|id| is_change_id(id)) {
            return fail("invalid change ids");
        }
        let trees = Worktrees::new(&self.worktrees_dir);
        let project = self.project.borrow().clone();
        Box::pin(async move { Ok(trees.coupling(Path::new(&project), &ids).await) })
    }

    pub fn merge_change(&self, id: String) -> Task<MergeOutcome> {
        if !is_change_id(&id) {
            return fail("invalid change id");
        }
        if let Err(err) = self.idle_worktree(&id) {
            return ready(Err(err));
        }
        let terms = self.terms.clone();
        let trees = Worktrees::new(&self.worktrees_dir);
        let store = Rc::clone(&self.store);
        let tracker = Rc::clone(&self.setup_tracker);
        let project = self.project.borrow().clone();
        let push = self.change_push.clone();
        push.stop_proving(&id);
        Box::pin(async move {
            terms.close_change(&id).await;
            let result = trees
                .merge(Path::new(&project), &id)
                .await
                .map_err(git_err)?;
            if result.ok {
                let _ = store.delete_worktree_name(&id);
                let _ = store.delete_proof(&id);
                tracker.borrow_mut().clear(&id);
            }
            push.spawn();
            Ok(result)
        })
    }

    pub fn discard_change(&self, id: String) -> Task<()> {
        if !is_change_id(&id) {
            return fail("invalid change id");
        }
        if let Err(err) = self.idle_worktree(&id) {
            return ready(Err(err));
        }
        let terms = self.terms.clone();
        let trees = Worktrees::new(&self.worktrees_dir);
        let store = Rc::clone(&self.store);
        let tracker = Rc::clone(&self.setup_tracker);
        let project = self.project.borrow().clone();
        let push = self.change_push.clone();
        push.stop_proving(&id);
        Box::pin(async move {
            terms.close_change(&id).await;
            trees
                .discard(Path::new(&project), &id)
                .await
                .map_err(git_err)?;
            let _ = store.delete_worktree_name(&id);
            let _ = store.delete_proof(&id);
            tracker.borrow_mut().clear(&id);
            push.spawn();
            Ok(())
        })
    }

    fn idle_worktree(&self, id: &str) -> Result<(), AppError> {
        let mut jobs = self.orch.list().iter().map(guard_of).collect::<Vec<_>>();
        if let Ok(saved) = self.store.jobs(&self.project.borrow(), 200) {
            jobs.extend(saved.iter().map(guard_of));
        }
        assert_worktree_idle(&jobs, id, system_now_ms()).map_err(git_err)
    }

    pub fn create_worktree(&self, name: Option<String>) -> Task<legate_core::ChangeSet> {
        let label = match parse_worktree_name(name.as_deref(), false) {
            Ok(label) => label.unwrap_or_default(),
            Err(err) => return ready(Err(git_err(err))),
        };
        let trees = Worktrees::new(&self.worktrees_dir);
        let project = self.project.borrow().clone();
        let store = Rc::clone(&self.store);
        let terms = self.terms.clone();
        let tracker = Rc::clone(&self.setup_tracker);
        let push = self.change_push.clone();
        Box::pin(async move {
            let about = trees.info(Path::new(&project)).await;
            if !about.is_repo {
                return Err(AppError::message(NOT_A_REPO));
            }
            let id = uuid::Uuid::new_v4().to_string();
            let created = trees
                .create(Path::new(&project), &id, None)
                .await
                .map_err(git_err)?;
            let _ = store.set_worktree_name(&WorktreeNameRow {
                id: created.id.clone(),
                project: project.clone(),
                name: label.clone(),
                created_at: system_now_ms(),
            });
            let commands = store.get_project_setup(&project).unwrap_or_default();
            if !commands.is_empty() {
                let title = if label.is_empty() {
                    format!("setup · {}", created.id)
                } else {
                    format!("setup · {label}")
                };
                match terms.open_shell(ShellOptions {
                    cwd: created.path.to_string_lossy().into_owned(),
                    change: Some(created.id.clone()),
                    title,
                    commands,
                    cols: 100.0,
                    rows: 30.0,
                }) {
                    Ok(_) => tracker.borrow_mut().begin(&created.id, true),
                    Err(err) => {
                        tracing::error!("{err}");
                        tracker.borrow_mut().begin(&created.id, false);
                    }
                }
            }
            let list = push.collect_pub().await;
            push.spawn();
            list.into_iter()
                .find(|change| change.id == created.id)
                .ok_or_else(|| {
                    AppError::message(
                        "The worktree was created, but it did not appear in the list. Try again.",
                    )
                })
        })
    }

    pub fn rename_worktree(&self, id: String, name: String) -> Task<()> {
        if !is_change_id(&id) {
            return fail("invalid change id");
        }
        let label = match parse_worktree_name(Some(&name), true) {
            Ok(Some(label)) => label,
            Ok(None) | Err(_) => {
                return fail("Name must be 1 to 40 characters on one line.");
            }
        };
        let trees = Worktrees::new(&self.worktrees_dir);
        let folder = match trees.folder(&id) {
            Ok(folder) if is_folder(&folder) => folder,
            _ => return fail(GONE),
        };
        let _ = folder;
        let existing = self
            .store
            .worktree_names(&self.project.borrow())
            .unwrap_or_default()
            .into_iter()
            .find(|row| row.id == id);
        let project = self.project.borrow().clone();
        let store = Rc::clone(&self.store);
        let push = self.change_push.clone();
        Box::pin(async move {
            store
                .set_worktree_name(&WorktreeNameRow {
                    id,
                    project,
                    name: label,
                    created_at: existing
                        .map(|row| row.created_at)
                        .unwrap_or_else(system_now_ms),
                })
                .map_err(|err| AppError::message(err.to_string()))?;
            push.spawn();
            Ok(())
        })
    }

    pub fn list_files(&self, where_id: Option<String>) -> Task<FileList> {
        let root = match self.files_root(where_id) {
            Ok(root) => root,
            Err(err) => return ready(Err(err)),
        };
        let files = clone_files();
        Box::pin(async move { Ok(files.list(Path::new(&root)).await) })
    }

    pub fn read_file(&self, where_id: Option<String>, path: String) -> Task<FileContent> {
        if !valid_file_path(&path) {
            return fail("invalid path");
        }
        let root = match self.files_root(where_id) {
            Ok(root) => root,
            Err(err) => return ready(Err(err)),
        };
        let files = clone_files();
        Box::pin(async move { files.read(Path::new(&root), &path).await.map_err(git_err) })
    }

    pub fn write_file(
        &self,
        where_id: Option<String>,
        path: String,
        text: String,
        base: Option<String>,
    ) -> Task<()> {
        if !valid_file_path(&path) {
            return fail("invalid path");
        }
        let root = match self.files_root(where_id) {
            Ok(root) => root,
            Err(err) => return ready(Err(err)),
        };
        let files = clone_files();
        Box::pin(async move {
            files
                .write(Path::new(&root), &path, &text, base.as_deref())
                .await
                .map_err(git_err)
        })
    }

    /// Absolute path of a project or worktree file, after the same checks as opening it.
    pub fn resolve_file(&self, where_id: Option<String>, path: String) -> Task<String> {
        if !valid_file_path(&path) {
            return fail("invalid path");
        }
        let root = match self.files_root(where_id) {
            Ok(root) => root,
            Err(err) => return ready(Err(err)),
        };
        let files = clone_files();
        match files.resolve(Path::new(&root), &path) {
            Ok(abs) if abs.is_file() => ready(Ok(abs.to_string_lossy().into_owned())),
            Ok(abs) if !abs.exists() => fail("That file is missing."),
            Ok(_) => fail("That is not a file."),
            Err(err) => ready(Err(git_err(err))),
        }
    }

    /// Folder of the active project (`where_id` none) or a worktree.
    pub fn resolve_folder(&self, where_id: Option<String>) -> Task<String> {
        match self.files_root(where_id) {
            Ok(root) => ready(Ok(root)),
            Err(err) => ready(Err(err)),
        }
    }

    pub fn file_diff(&self, where_id: Option<String>, path: String) -> Task<String> {
        if !valid_file_path(&path) {
            return fail("invalid path");
        }
        let root = match self.files_root(where_id) {
            Ok(root) => root,
            Err(err) => return ready(Err(err)),
        };
        let files = clone_files();
        Box::pin(async move { files.diff(Path::new(&root), &path).await.map_err(git_err) })
    }

    fn files_root(&self, where_id: Option<String>) -> Result<String, AppError> {
        let Some(id) = where_id else {
            return Ok(self.project.borrow().clone());
        };
        if !is_change_id(&id) {
            return Err(AppError::message("invalid change id"));
        }
        let folder = Worktrees::new(&self.worktrees_dir)
            .folder(&id)
            .map_err(git_err)?;
        if !is_folder(&folder) {
            return Err(AppError::message(GONE));
        }
        Ok(folder.to_string_lossy().into_owned())
    }

    pub fn branch_status(&self, where_id: Option<String>) -> Task<BranchStatus> {
        let root = match self.files_root(where_id) {
            Ok(root) => root,
            Err(err) => return ready(Err(err)),
        };
        Box::pin(async move {
            SourceControl::new()
                .status(Path::new(&root))
                .await
                .map_err(git_err)
        })
    }

    pub fn commit_all(&self, where_id: Option<String>, message: String) -> Task<()> {
        if let Some(id) = where_id.as_deref()
            && let Err(err) = self.idle_worktree(id)
        {
            return ready(Err(err));
        }
        let root = match self.files_root(where_id) {
            Ok(root) => root,
            Err(err) => return ready(Err(err)),
        };
        let push = self.change_push.clone();
        Box::pin(async move {
            SourceControl::new()
                .commit_all(Path::new(&root), &message)
                .await
                .map_err(git_err)?;
            push.spawn();
            Ok(())
        })
    }

    pub fn push_branch(&self, where_id: Option<String>) -> Task<()> {
        let root = match self.files_root(where_id) {
            Ok(root) => root,
            Err(err) => return ready(Err(err)),
        };
        Box::pin(async move {
            SourceControl::new()
                .push(Path::new(&root))
                .await
                .map_err(git_err)
        })
    }

    pub fn open_branch_pr(&self, where_id: Option<String>) -> Task<String> {
        let root = match self.files_root(where_id) {
            Ok(root) => root,
            Err(err) => return ready(Err(err)),
        };
        Box::pin(async move {
            let dir = Path::new(&root);
            let target = SourceControl::new().pr_target(dir).await.map_err(git_err)?;
            clone_github()
                .create_pr(
                    dir,
                    &target.title,
                    "",
                    Some(&target.base),
                    Some(&target.head),
                )
                .await
                .map_err(git_err)
        })
    }

    pub fn list_goals(&self) -> Task<Vec<Goal>> {
        let project = self.project.borrow().clone();
        match self.goals.list(&project) {
            Ok(goals) => ready(Ok(goals)),
            Err(err) => ready(Err(lead_err(err))),
        }
    }

    pub fn create_goal(&self, input: GoalInput) -> Task<Goal> {
        if input.text.is_empty() || input.text.len() > 20_000 {
            return fail("Say what the goal is.");
        }
        let check = input.check.filter(|value| value.len() <= 2000);
        let quick = match (input.quick_type, input.quick_access) {
            (Some(job_type), Some(access)) => Some(QuickJob { job_type, access }),
            _ => None,
        };
        let goals = Rc::clone(&self.goals);
        let project = self.project.borrow().clone();
        Box::pin(async move {
            goals
                .create(NewGoal {
                    project,
                    text: input.text,
                    check,
                    max_rounds: input.max_rounds,
                    quick,
                    source: None,
                })
                .await
                .map_err(lead_err)
        })
    }

    pub fn approve_goal(&self, id: String, jobs: Option<Vec<PlannedJob>>) -> Task<Goal> {
        if id.is_empty() {
            return fail("unknown goal");
        }
        let goals = Rc::clone(&self.goals);
        Box::pin(async move { goals.approve(&id, jobs).map_err(lead_err) })
    }

    pub fn answer_goal(&self, id: String, text: String) -> Task<Goal> {
        if id.is_empty() || text.len() > 20_000 {
            return fail("invalid answer");
        }
        let goals = Rc::clone(&self.goals);
        Box::pin(async move { goals.answer(&id, &text).map_err(lead_err) })
    }

    pub fn stop_goal(&self, id: String) -> Task<Goal> {
        if id.is_empty() {
            return fail("unknown goal");
        }
        let goals = Rc::clone(&self.goals);
        Box::pin(async move { goals.stop(&id).map_err(lead_err) })
    }

    pub fn remove_goal(&self, id: String) -> Task<()> {
        if id.is_empty() {
            return fail("unknown goal");
        }
        let goals = Rc::clone(&self.goals);
        let push = self.change_push.clone();
        Box::pin(async move {
            goals.remove(&id).await.map_err(lead_err)?;
            push.spawn();
            Ok(())
        })
    }

    pub fn list_triggers(&self) -> Task<Vec<Trigger>> {
        ready(Ok(self.triggers_here()))
    }

    pub fn add_trigger(&self, input: TriggerInput) -> Task<Trigger> {
        if !is_trigger_kind(&input.kind) {
            return fail("unknown trigger");
        }
        let kind = match legate_lead::TriggerKind::parse(&input.kind) {
            Some(kind) => kind,
            None => return fail("unknown trigger"),
        };
        let trigger = match new_trigger(NewTrigger {
            project: self.project.borrow().clone(),
            kind,
            at: input.at,
            hours: input.hours,
            text: input.text.map(|text| text.chars().take(20_000).collect()),
            check: input.check.map(|text| text.chars().take(2000).collect()),
            max_rounds: input.max_rounds,
            now: system_now_ms(),
        }) {
            Ok(trigger) => trigger,
            Err(err) => return ready(Err(lead_err(err))),
        };
        if let Err(err) = self.triggers.save(&trigger) {
            return ready(Err(lead_err(err)));
        }
        if !is_scheduled(trigger.kind) {
            let triggers = Rc::clone(&self.triggers);
            let goals = Rc::clone(&self.goals);
            let store = Rc::clone(&self.store);
            let project = trigger.project.clone();
            tokio::task::spawn_local(async move {
                force_github(&store, &triggers, &goals, &project).await;
            });
        }
        ready(Ok(trigger))
    }

    pub fn toggle_trigger(&self, id: String, enabled: bool) -> Task<Trigger> {
        let mut trigger = match self.find_trigger(&id) {
            Some(trigger) => trigger,
            None => return fail("unknown trigger"),
        };
        trigger.enabled = enabled;
        if let Err(err) = self.triggers.save(&trigger) {
            return ready(Err(lead_err(err)));
        }
        ready(Ok(trigger))
    }

    pub fn remove_trigger(&self, id: String) -> Task<()> {
        if self.find_trigger(&id).is_none() {
            return fail("unknown trigger");
        }
        if let Err(err) = self.store.delete_trigger(&id) {
            return ready(Err(AppError::message(err.to_string())));
        }
        self.triggers.poke();
        self.publish_triggers();
        ready(Ok(()))
    }

    pub fn run_trigger(&self, id: String) -> Task<()> {
        let Some(trigger) = self.find_trigger(&id) else {
            return fail("unknown trigger");
        };
        let goals = Rc::clone(&self.goals);
        let triggers = Rc::clone(&self.triggers);
        let store = Rc::clone(&self.store);
        Box::pin(async move {
            if is_scheduled(trigger.kind) {
                fire_one(&triggers, &goals, trigger, None).await;
            } else {
                let project = trigger.project.clone();
                force_github(&store, &triggers, &goals, &project).await;
            }
            Ok(())
        })
    }

    fn triggers_here(&self) -> Vec<Trigger> {
        let project = self.project.borrow().clone();
        let Ok(raw) = self.store.triggers() else {
            return Vec::new();
        };
        raw.into_iter()
            .filter_map(|item| crate::session::stored_trigger(&item))
            .filter(|trigger| trigger.project == project)
            .collect()
    }

    fn find_trigger(&self, id: &str) -> Option<Trigger> {
        self.triggers_here()
            .into_iter()
            .find(|trigger| trigger.id == id)
    }

    fn publish_triggers(&self) {
        let _ = self.events.send(AppEvent::Triggers(self.triggers_here()));
    }

    pub fn commit_log(&self, where_id: Option<String>, skip: i64) -> Task<CommitPage> {
        let root = match self.files_root(where_id) {
            Ok(root) => root,
            Err(err) => return ready(Err(err)),
        };
        let skip = if skip >= 0 { skip } else { 0 };
        let history = clone_history();
        Box::pin(async move {
            history
                .log(Path::new(&root), skip, PAGE)
                .await
                .map_err(git_err)
        })
    }

    pub fn commit_detail(&self, where_id: Option<String>, hash: String) -> Task<CommitDetail> {
        let hash = match require_hash(&hash) {
            Ok(hash) => hash,
            Err(err) => return ready(Err(git_err(err))),
        };
        let root = match self.files_root(where_id) {
            Ok(root) => root,
            Err(err) => return ready(Err(err)),
        };
        let history = clone_history();
        Box::pin(async move {
            history
                .detail(Path::new(&root), &hash)
                .await
                .map_err(git_err)
        })
    }

    pub fn commit_file_diff(
        &self,
        where_id: Option<String>,
        hash: String,
        path: String,
    ) -> Task<String> {
        if !valid_file_path(&path) {
            return fail("invalid path");
        }
        let hash = match require_hash(&hash) {
            Ok(hash) => hash,
            Err(err) => return ready(Err(git_err(err))),
        };
        let root = match self.files_root(where_id) {
            Ok(root) => root,
            Err(err) => return ready(Err(err)),
        };
        let history = clone_history();
        Box::pin(async move {
            history
                .file_diff(Path::new(&root), &hash, &path)
                .await
                .map_err(git_err)
        })
    }

    pub fn get_prefs(&self) -> Task<Prefs> {
        ready(Ok(self.settings.borrow().prefs()))
    }

    pub fn set_prefs(&self, patch: Value) -> Task<Prefs> {
        let previous = self.settings.borrow().prefs();
        let prefs = match self.settings.borrow_mut().set_prefs(&patch) {
            Ok(prefs) => prefs,
            Err(err) => return ready(Err(AppError::message(err.to_string()))),
        };
        self.local
            .set_config(legate_providers::LocalConfig::from_prefs(&prefs));
        sync_models(&self.settings.borrow(), &self.models);
        let off_plans_changed = previous.off_plans != prefs.off_plans;
        if off_plans_changed {
            self.orch.set_off_plans(prefs.off_plans.clone());
            self.current_lead().set_off_plans(prefs.off_plans.clone());
        }
        if previous.max_parallel != prefs.max_parallel {
            self.orch
                .set_max_parallel(prefs.max_parallel.unwrap_or(self.rules_max));
        }
        if previous.computer != prefs.computer {
            self.screens.set_prefs(prefs.computer.clone());
        }
        if previous.lead_mode != prefs.lead_mode {
            *self
                .terminal_lead_mode
                .write()
                .unwrap_or_else(|err| err.into_inner()) = prefs.lead_mode;
            self.current_lead().set_mode(prefs.lead_mode);
        }
        let _ = self.events.send(AppEvent::Prefs(prefs.clone()));
        if !off_plans_changed {
            return ready(Ok(prefs));
        }
        let mut wake_result = Ok(());
        for plan in previous.off_plans {
            if !prefs.off_plans.contains(&plan)
                && let Err(err) = self.wake(plan)
            {
                wake_result = Err(err);
            }
        }
        let recheck = self.recheck_plans();
        let settings = Rc::clone(&self.settings);
        Box::pin(async move {
            recheck.await?;
            wake_result?;
            Ok(settings.borrow().prefs())
        })
    }

    pub fn choose_clone_dir(&self, path: String) -> Task<Prefs> {
        if !is_folder(Path::new(&path)) {
            return fail("unknown project");
        }
        let patch = serde_json::json!({ "cloneDir": path });
        self.set_prefs(patch)
    }

    pub fn get_app_info(&self) -> Task<legate_core::AppInfo> {
        ready(Ok(self.app_info()))
    }

    pub fn get_project_setup(&self) -> Task<Vec<String>> {
        match self.store.get_project_setup(&self.project.borrow()) {
            Ok(commands) => ready(Ok(commands)),
            Err(err) => ready(Err(AppError::message(err.to_string()))),
        }
    }

    pub fn set_project_setup(&self, commands: Vec<String>) -> Task<()> {
        let value = Value::Array(commands.into_iter().map(Value::String).collect());
        let commands = match parse_setup_commands(&value) {
            Ok(commands) => commands,
            Err(err) => return ready(Err(git_err(err))),
        };
        match self
            .store
            .set_project_setup(&self.project.borrow(), &commands)
        {
            Ok(()) => ready(Ok(())),
            Err(err) => ready(Err(AppError::message(err.to_string()))),
        }
    }

    pub fn get_project_checks(&self) -> Task<legate_core::ProjectChecks> {
        let project = self.project.borrow().clone();
        match self.store.get_project_checks(&project) {
            Ok(Some(commands)) => ready(Ok(legate_core::ProjectChecks {
                commands,
                suggested: false,
            })),
            Ok(None) => ready(Ok(legate_core::ProjectChecks {
                commands: crate::proof::suggested_checks(&project),
                suggested: true,
            })),
            Err(err) => ready(Err(AppError::message(err.to_string()))),
        }
    }

    pub fn set_project_checks(&self, commands: Vec<String>) -> Task<()> {
        let value = Value::Array(commands.into_iter().map(Value::String).collect());
        let commands = match parse_setup_commands(&value) {
            Ok(commands) => commands,
            Err(err) => return ready(Err(git_err(err))),
        };
        match self
            .store
            .set_project_checks(&self.project.borrow(), &commands)
        {
            Ok(()) => ready(Ok(())),
            Err(err) => ready(Err(AppError::message(err.to_string()))),
        }
    }

    /// Build the change's proof again: read its diff and run the project's checks.
    pub fn prove_change(&self, id: String) -> Task<()> {
        if !is_change_id(&id) {
            return fail("invalid change id");
        }
        self.change_push.prove(id, None, None, None);
        ready(Ok(()))
    }

    /// Ask another vendor's plan to review the change. Returns the reviewer.
    pub fn request_review(&self, id: String) -> Task<ProviderId> {
        if !is_change_id(&id) {
            return fail("invalid change id");
        }
        let push = self.change_push.clone();
        Box::pin(async move { push.request_review(&id).await.map_err(AppError::message) })
    }

    pub fn list_routines(&self) -> Task<Vec<legate_lead::Routine>> {
        match self.routines.list() {
            Ok(routines) => ready(Ok(routines)),
            Err(err) => ready(Err(lead_err(err))),
        }
    }

    pub fn save_routine(&self, value: Value) -> Task<()> {
        match self.routines.save(&value) {
            Ok(_) => ready(Ok(())),
            Err(err) => ready(Err(lead_err(err))),
        }
    }

    pub fn remove_routine(&self, id: String) -> Task<()> {
        if id.is_empty() {
            return fail("invalid routine id");
        }
        match self.routines.remove(&id) {
            Ok(()) => ready(Ok(())),
            Err(err) => ready(Err(lead_err(err))),
        }
    }

    pub fn run_routine(&self, id: String) -> Task<JobRecord> {
        if id.is_empty() || id.len() > 64 {
            return fail("invalid routine id");
        }
        match self.routines.run(&id) {
            Ok(job) => ready(Ok(job)),
            Err(err) => ready(Err(lead_err(err))),
        }
    }

    pub fn get_lead_plan(&self) -> Task<Option<ProviderId>> {
        ready(Ok(self.settings.borrow().lead_plan()))
    }

    pub fn set_lead_plan(&self, plan: Option<ProviderId>) -> Task<()> {
        match self.settings.borrow_mut().set_lead_plan(plan) {
            Ok(()) => ready(Ok(())),
            Err(err) => ready(Err(AppError::message(err.to_string()))),
        }
    }

    pub fn get_lead_model(&self, provider: ProviderId) -> Task<Option<String>> {
        ready(Ok(self.settings.borrow().lead_model(provider)))
    }

    pub fn set_lead_model(&self, provider: ProviderId, model: Option<String>) -> Task<()> {
        if let Some(model) = &model
            && !legate_core::is_valid_model(model)
        {
            return fail("invalid model name");
        }
        match self
            .settings
            .borrow_mut()
            .set_lead_model(provider, model.as_deref())
        {
            Ok(()) => ready(Ok(())),
            Err(err) => ready(Err(AppError::message(err.to_string()))),
        }
    }

    pub fn get_lead_effort(&self, provider: ProviderId) -> Task<Option<String>> {
        ready(Ok(self.settings.borrow().lead_effort(provider)))
    }

    pub fn set_lead_effort(&self, provider: ProviderId, effort: Option<String>) -> Task<()> {
        match self
            .settings
            .borrow_mut()
            .set_lead_effort(provider, effort.as_deref())
        {
            Ok(()) => ready(Ok(())),
            Err(err) => ready(Err(AppError::message(err.to_string()))),
        }
    }

    pub fn get_lead_access(&self) -> Task<JobAccess> {
        ready(Ok(self.settings.borrow().lead_access()))
    }

    pub fn set_lead_access(&self, access: JobAccess) -> Task<()> {
        match self.settings.borrow_mut().set_lead_access(access) {
            Ok(()) => ready(Ok(())),
            Err(err) => ready(Err(AppError::message(err.to_string()))),
        }
    }

    pub fn send_lead(&self, text: String) -> Task<LeadMessage> {
        self.send_lead_with_images(text, Vec::new())
    }

    /// Sends a Lead message with images from the window, saved first as attachments.
    pub fn send_lead_with_images(
        &self,
        text: String,
        images: Vec<crate::attachments::ImageUpload>,
    ) -> Task<LeadMessage> {
        if text.is_empty() && images.is_empty() {
            return fail("empty message");
        }
        let images =
            match crate::attachments::save(&crate::attachments::folder(&self.data_dir), &images) {
                Ok(paths) => paths,
                Err(reason) => return fail(reason),
            };
        let lead = self.current_lead();
        if let Some(chat) = lead.chats().ok().and_then(|chats| {
            chats.into_iter().find(|chat| {
                chat.active
                    && (chat.claude_session == Some(true) || chat.cursor_session == Some(true))
            })
        }) {
            if let Some(reason) = self.chat_sync.busy_elsewhere(&chat.id) {
                return fail(reason);
            }
            // A long chat from another app costs a full re-read per send (see `LargeChats`).
            if self.settings.borrow().prefs().large_chats == legate_core::LargeChats::Readonly
                && self
                    .chat_sync
                    .mirrored_context(&chat.id)
                    .is_some_and(|tokens| tokens >= legate_core::LARGE_CHAT_TOKENS)
            {
                return fail(
                    "Large chats from other apps are read-only in Legate (Settings, General). \
                     Open it in its own app, or start a new chat here.",
                );
            }
            self.chat_sync.note_legate_turn(&chat.id);
        }
        Box::pin(async move {
            lead.send_with_images(&text, &images)
                .await
                .map_err(lead_err)
        })
    }

    /// An attached image as a `data:` URL, for the chat to show. Only Legate's attachments.
    pub fn read_attachment(&self, path: String) -> Task<String> {
        match crate::attachments::read_data_url(&crate::attachments::folder(&self.data_dir), &path)
        {
            Ok(url) => ready(Ok(url)),
            Err(reason) => fail(reason),
        }
    }

    /// Opens a direct chat's session as an interactive terminal (`cursor-agent --resume`,
    /// `claude --resume`) in the folder it ran in, so it can be continued by hand.
    pub fn open_chat_in_terminal(&self, id: String, cols: i64, rows: i64) -> Task<TerminalInfo> {
        if id.is_empty() || id.len() > 64 {
            return fail("invalid chat id");
        }
        let row = match self.store.chat(&id) {
            Ok(Some(row)) if row.project == *self.project.borrow() => row,
            Ok(_) => return fail("unknown chat"),
            Err(err) => return fail(err.to_string()),
        };
        let provider = match row.direct.as_deref() {
            Some("claude") => ProviderId::Claude,
            Some("cursor") => ProviderId::Cursor,
            _ => return fail("Only a direct Claude or Cursor chat opens in a terminal."),
        };
        let Some(session) = row
            .session_id
            .clone()
            .filter(|_| row.session_provider.as_deref() == row.direct.as_deref())
        else {
            return fail("This chat has no session yet. Send a message first.");
        };
        if let Some(reason) = self.chat_sync.busy_elsewhere(&id) {
            return fail(reason);
        }
        let cwd = row
            .cwd
            .clone()
            .filter(|dir| std::path::Path::new(dir).is_dir())
            .unwrap_or_else(|| row.project.clone());
        let terms = self.terms.clone();
        Box::pin(async move {
            let opts = OpenOptions {
                resume: Some(session),
                cwd: Some(cwd),
                ..OpenOptions::default()
            };
            terms
                .open(provider, cols as f64, rows as f64, opts)
                .await
                .map_err(|err| AppError::message(err.to_string()))
        })
    }

    /// Opens a direct Claude chat's session in the Claude app (`claude --desktop --resume`),
    /// which also adds it to the app's sidebar. Runs in a hidden terminal: `--desktop` refuses
    /// to run with redirected output.
    pub fn open_chat_in_claude_app(&self, id: String) -> Task<()> {
        if id.is_empty() || id.len() > 64 {
            return fail("invalid chat id");
        }
        let row = match self.store.chat(&id) {
            Ok(Some(row)) if row.project == *self.project.borrow() => row,
            Ok(_) => return fail("unknown chat"),
            Err(err) => return fail(err.to_string()),
        };
        let Some(session) = row
            .session_id
            .clone()
            .filter(|_| row.session_provider.as_deref() == Some("claude"))
        else {
            return fail("This chat has no Claude Code session yet. Send a message first.");
        };
        let cwd = row
            .cwd
            .clone()
            .filter(|dir| std::path::Path::new(dir).is_dir())
            .unwrap_or_else(|| row.project.clone());
        let bin = self.claude.resolved_bin();
        Box::pin(async move {
            let mut args = bin.args.clone();
            args.extend(["--desktop".to_string(), "--resume".to_string(), session]);
            let ran = tokio::task::spawn_blocking(move || {
                legate_pty::run_once(
                    &bin.command,
                    &args,
                    &cwd,
                    std::time::Duration::from_secs(30),
                )
            })
            .await
            .map_err(|err| AppError::message(err.to_string()))?
            .map_err(|err| AppError::message(err.to_string()))?;
            match ran.exit_code {
                Some(0) => Ok(()),
                Some(_) if !ran.output.is_empty() => Err(AppError::message(ran.output)),
                Some(code) => Err(AppError::message(format!("claude exited with {code}"))),
                None => Err(AppError::message("The Claude app did not answer in time.")),
            }
        })
    }

    pub fn stop_lead(&self, chat_id: Option<String>) -> Task<Option<String>> {
        if chat_id
            .as_ref()
            .is_some_and(|id| id.is_empty() || id.len() > 64)
        {
            return fail("invalid chat id");
        }
        let lead = self.current_lead();
        Box::pin(async move { lead.stop(chat_id.as_deref()).await.map_err(lead_err) })
    }

    pub fn run_lead_proposal(
        &self,
        message_id: String,
        jobs: Option<Vec<legate_core::ProposedJob>>,
    ) -> Task<Vec<JobRecord>> {
        if message_id.is_empty() || message_id.len() > 64 {
            return fail("invalid message id");
        }
        match self.current_lead().run_proposal(&message_id, jobs) {
            Ok(jobs) => ready(Ok(jobs)),
            Err(err) => ready(Err(lead_err(err))),
        }
    }

    pub fn dismiss_lead_proposal(&self, message_id: String) -> Task<()> {
        if message_id.is_empty() || message_id.len() > 64 {
            return fail("invalid message id");
        }
        match self.current_lead().dismiss_proposal(&message_id) {
            Ok(()) => ready(Ok(())),
            Err(err) => ready(Err(lead_err(err))),
        }
    }

    pub fn answer_lead_approval(
        &self,
        message_id: String,
        approval_id: String,
        allow: bool,
    ) -> Task<()> {
        if message_id.is_empty() || message_id.len() > 64 || approval_id.len() > 64 {
            return fail("invalid message id");
        }
        match self
            .current_lead()
            .answer_approval(&message_id, &approval_id, allow)
        {
            Ok(()) => ready(Ok(())),
            Err(err) => ready(Err(lead_err(err))),
        }
    }

    pub fn list_lead_messages(&self) -> Task<Vec<LeadMessage>> {
        ready(Ok(self.current_lead().messages()))
    }

    pub fn list_lead_chats(&self) -> Task<Vec<LeadChat>> {
        match self.current_lead().chats() {
            Ok(mut chats) => {
                for chat in chats
                    .iter_mut()
                    .filter(|chat| chat.claude_session == Some(true))
                {
                    chat.in_claude_app =
                        self.chat_sync.held_by_claude_app(&chat.id).then_some(true);
                    chat.context_tokens = self.chat_sync.mirrored_context(&chat.id);
                }
                ready(Ok(chats))
            }
            Err(err) => ready(Err(lead_err(err))),
        }
    }

    pub fn open_lead_chat(&self, id: String) -> Task<Vec<LeadMessage>> {
        if id.is_empty() || id.len() > 64 {
            return fail("invalid chat id");
        }
        if let Err(err) = self.current_lead().open(&id) {
            return ready(Err(lead_err(err)));
        }
        ready(Ok(self.current_lead().messages()))
    }

    pub fn reset_lead(&self, direct: Option<ProviderId>) -> Task<()> {
        match self.current_lead().reset(direct) {
            Ok(()) => ready(Ok(())),
            Err(err) => ready(Err(lead_err(err))),
        }
    }

    pub fn get_lead_mode(&self) -> Task<Option<ProviderId>> {
        ready(Ok(self.current_lead().mode()))
    }

    pub fn rename_lead_chat(&self, id: String, title: String) -> Task<()> {
        if id.is_empty() || id.len() > 64 {
            return fail("invalid chat id");
        }
        if title.len() > 80 {
            return fail("invalid title");
        }
        match self.current_lead().rename(&id, &title) {
            Ok(()) => ready(Ok(())),
            Err(err) => ready(Err(lead_err(err))),
        }
    }

    pub fn remove_lead_chat(&self, id: String) -> Task<()> {
        if id.is_empty() || id.len() > 64 {
            return fail("invalid chat id");
        }
        match self.current_lead().remove(&id) {
            Ok(()) => ready(Ok(())),
            Err(err) => ready(Err(lead_err(err))),
        }
    }

    pub fn open_terminal(
        &self,
        kind: TerminalKind,
        cols: f64,
        rows: f64,
        worktree: Option<WorktreePick>,
        prompt: Option<String>,
    ) -> Task<TerminalInfo> {
        let task = match prompt {
            None => None,
            Some(value) => {
                if value.contains('\0') {
                    return fail("invalid prompt");
                }
                let trimmed = value.trim();
                if trimmed.is_empty() || trimmed.len() > 8000 {
                    return fail("invalid prompt");
                }
                Some(trimmed.to_string())
            }
        };
        let terms = self.terms.clone();
        let trees = Worktrees::new(&self.worktrees_dir);
        let project = self.project.borrow().clone();
        let store = Rc::clone(&self.store);
        let tracker = Rc::clone(&self.setup_tracker);
        let push = self.change_push.clone();
        Box::pin(async move {
            let mut cwd = None;
            let mut change = None;
            if let Some(pick) = worktree {
                match pick {
                    WorktreePick::New => {
                        let about = trees.info(Path::new(&project)).await;
                        if !about.is_repo {
                            return Err(AppError::message(NOT_A_REPO));
                        }
                        let created = trees
                            .create(Path::new(&project), &uuid::Uuid::new_v4().to_string(), None)
                            .await
                            .map_err(git_err)?;
                        let _ = store.set_worktree_name(&WorktreeNameRow {
                            id: created.id.clone(),
                            project: project.clone(),
                            name: String::new(),
                            created_at: system_now_ms(),
                        });
                        let commands = store.get_project_setup(&project).unwrap_or_default();
                        if !commands.is_empty() {
                            match terms.open_shell(ShellOptions {
                                cwd: created.path.to_string_lossy().into_owned(),
                                change: Some(created.id.clone()),
                                title: format!("setup · {}", created.id),
                                commands,
                                cols,
                                rows,
                            }) {
                                Ok(_) => tracker.borrow_mut().begin(&created.id, true),
                                Err(err) => {
                                    tracing::error!("{err}");
                                    tracker.borrow_mut().begin(&created.id, false);
                                }
                            }
                        }
                        cwd = Some(created.path.to_string_lossy().into_owned());
                        change = Some(created.id);
                    }
                    WorktreePick::Existing(id) => {
                        if !is_change_id(&id) {
                            return Err(AppError::message("invalid change id"));
                        }
                        let folder = trees.folder(&id).map_err(git_err)?;
                        if !is_folder(&folder) {
                            return Err(AppError::message(GONE));
                        }
                        cwd = Some(folder.to_string_lossy().into_owned());
                        change = Some(id);
                    }
                }
            }
            let info = match kind {
                TerminalKind::Shell => {
                    let command = task.unwrap_or_else(shell_marker);
                    terms
                        .open_shell(ShellOptions {
                            cwd: cwd.unwrap_or(project),
                            change,
                            title: "shell".to_string(),
                            commands: vec![command],
                            cols,
                            rows,
                        })
                        .map_err(|err| AppError::message(err.to_string()))?
                }
                TerminalKind::Plan(provider) => {
                    let mut opts = OpenOptions {
                        cwd,
                        change,
                        prompt: task,
                        ..OpenOptions::default()
                    };
                    if opts.cwd.is_none() && opts.change.is_none() && opts.prompt.is_none() {
                        opts = OpenOptions::default();
                    }
                    terms
                        .open(provider, cols, rows, opts)
                        .await
                        .map_err(|err| AppError::message(err.to_string()))?
                }
            };
            if info.change.is_some() {
                push.spawn();
            }
            Ok(info)
        })
    }

    pub fn write_terminal(&self, id: String, data: String, window_id: u64) -> Task<()> {
        self.terms.claim_terminal(&id, window_id);
        self.terms.write(&id, &data);
        ready(Ok(()))
    }

    pub fn claim_terminal(&self, id: String, window_id: u64) -> Task<()> {
        if id.is_empty() || id.len() > 64 {
            return ready(Ok(()));
        }
        self.terms.claim_terminal(&id, window_id);
        ready(Ok(()))
    }

    pub fn resize_terminal(&self, id: String, cols: f64, rows: f64, window_id: u64) -> Task<()> {
        if !cols.is_finite() || !rows.is_finite() {
            return ready(Ok(()));
        }
        let _ = self.terms.resize_claimed(&id, window_id, cols, rows);
        ready(Ok(()))
    }

    /// Drop resize ownership for every terminal this window had claimed.
    pub fn release_window(&self, window_id: u64) -> Task<()> {
        self.terms.release_window(window_id);
        ready(Ok(()))
    }

    pub fn close_terminal(&self, id: String) -> Task<()> {
        self.terms.close(&id);
        ready(Ok(()))
    }

    pub fn sleep_terminal(&self, id: String) -> Task<bool> {
        if id.is_empty() || id.len() > 64 {
            return ready(Ok(false));
        }
        ready(Ok(self.terms.sleep(&id)))
    }

    pub fn wake_terminal(&self, id: String, cols: i64, rows: i64) -> Task<Option<TerminalInfo>> {
        if id.is_empty() || id.len() > 64 {
            return fail("invalid terminal id");
        }
        match self.terms.wake(&id, cols as f64, rows as f64) {
            Ok(info) => ready(Ok(info)),
            Err(err) => ready(Err(AppError::message(err.to_string()))),
        }
    }

    pub fn list_terminals(&self) -> Task<Vec<TerminalInfo>> {
        ready(Ok(self.terms.list()))
    }

    pub fn list_project_terminals(&self) -> Task<Vec<TerminalInfo>> {
        ready(Ok(self.terms.list_project(&self.project.borrow())))
    }

    pub fn restore_terminals(&self, cols: i64, rows: i64) -> Task<Vec<TerminalInfo>> {
        if !(2..=1000).contains(&cols) {
            return fail("invalid cols");
        }
        if !(2..=1000).contains(&rows) {
            return fail("invalid rows");
        }
        let project = self.project.borrow().clone();
        ready(Ok(self.terms.restore(&project, cols as f64, rows as f64)))
    }

    pub fn terminal_snapshot(&self, id: String) -> Task<String> {
        ready(Ok(self.terms.snapshot(&id)))
    }

    pub fn set_sight(&self, sight: crate::usage::WindowSight) -> Task<()> {
        self.sight.set(sight);
        if sight.focused {
            let usage = self.begin_usage(UsageTrigger::Focus);
            return Box::pin(async move {
                usage.await?;
                Ok(())
            });
        }
        ready(Ok(()))
    }
}

fn is_change_id(id: &str) -> bool {
    id.len() == 8
        && id
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn valid_file_path(path: &str) -> bool {
    !path.is_empty() && path.len() <= 1024 && !path.contains('\0')
}

fn valid_repo(name: &str) -> bool {
    let Some((owner, repo)) = name.split_once('/') else {
        return false;
    };
    let part = |value: &str| {
        !value.is_empty()
            && value.bytes().all(
                |byte| matches!(byte, b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-'),
            )
    };
    part(owner) && part(repo) && !name.starts_with('-') && !name.contains("/-")
}

fn shell_marker() -> String {
    if cfg!(windows) {
        "Write-Output legate-shell-ok".to_string()
    } else {
        "echo legate-shell-ok".to_string()
    }
}

fn home_dir() -> String {
    std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_else(|_| ".".to_string())
}

fn sign_in_line(
    id: &str,
    claude: &legate_providers::ClaudeAdapter,
    cursor: &legate_providers::CursorAdapter,
    codex: &legate_providers::CodexAdapter,
) -> String {
    if id == "codex" {
        let spec = codex.interactive(&legate_providers::InteractiveOptions::default());
        let mut args = spec.args;
        args.push("login".into());
        return shell_line(&spec.command, &args);
    }
    if id == "gh" {
        return shell_line("gh", &["auth".to_string(), "login".to_string()]);
    }
    if id == "claude" {
        let spec = claude.interactive(&legate_providers::InteractiveOptions::default());
        let mut args = spec.args;
        args.push("auth".to_string());
        args.push("login".to_string());
        return shell_line(&spec.command, &args);
    }
    let spec = cursor.interactive(&legate_providers::InteractiveOptions::default());
    let mut args = spec.args;
    args.push("login".to_string());
    shell_line(&spec.command, &args)
}

/// The label and command line that update one CLI, using the same binary Setup and sign-in use.
/// `None` for an unknown id, or a tool with no updater on this system.
fn update_step(
    id: &str,
    claude: &legate_providers::ClaudeAdapter,
    cursor: &legate_providers::CursorAdapter,
) -> Option<(String, String)> {
    let own_updater = |bin: legate_providers::Bin| {
        let mut args = bin.args;
        args.push("update".to_string());
        shell_line(&bin.command, &args)
    };
    let package_manager = |winget: &str, brew: &str| {
        if cfg!(windows) {
            Some(format!("winget upgrade --id {winget} -e"))
        } else if cfg!(target_os = "macos") {
            Some(format!("brew upgrade {brew}"))
        } else {
            None
        }
    };
    let (label, line) = match id {
        "claude" => ("Claude Code CLI", own_updater(claude.resolved_bin())),
        "cursor" => ("Cursor CLI", own_updater(cursor.resolved_bin())),
        "codex" => (
            "Codex CLI",
            "npm install -g @openai/codex@latest".to_string(),
        ),
        "gh" => ("GitHub CLI", package_manager("GitHub.cli", "gh")?),
        "git" => ("Git", package_manager("Git.Git", "git")?),
        _ => return None,
    };
    Some((label.to_string(), line))
}

/// Writes the update script to a temporary file, runs it in a new PowerShell window, waits for
/// the window to close, then deletes the file.
async fn run_update_window(script: &str) -> std::io::Result<()> {
    let path = std::env::temp_dir().join(format!("legate-update-{}.ps1", uuid::Uuid::new_v4()));
    // A byte-order mark so Windows PowerShell 5.1 reads the file as UTF-8.
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(script.as_bytes());
    tokio::fs::write(&path, bytes).await?;
    let mut command = tokio::process::Command::new("powershell.exe");
    command
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&path);
    #[cfg(windows)]
    {
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        command.creation_flags(CREATE_NEW_CONSOLE);
    }
    let outcome = match command.spawn() {
        Ok(mut child) => child.wait().await.map(|_| ()),
        Err(err) => Err(err),
    };
    let _ = tokio::fs::remove_file(&path).await;
    outcome
}

fn shell_line(command: &str, args: &[String]) -> String {
    let mut parts = Vec::with_capacity(args.len() + 1);
    parts.push(quote_arg(command));
    for arg in args {
        parts.push(quote_arg(arg));
    }
    if cfg!(windows) {
        format!("& {}", parts.join(" "))
    } else {
        parts.join(" ")
    }
}

fn quote_arg(value: &str) -> String {
    if value
        .bytes()
        .all(|byte| matches!(byte, b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'/' | b'\\' | b':' | b'-'))
    {
        return value.to_string();
    }
    format!("'{}'", value.replace('\'', "''"))
}

async fn describe(
    orch: &legate_router::Orchestrator,
    store: &legate_store::Store,
    tracker: &std::cell::RefCell<legate_git::SetupTracker>,
    root: &Path,
    path: &str,
    active: bool,
) -> ProjectEntry {
    let chats = store.chat_count(path).unwrap_or(0);
    let running = i64::try_from(orch.active_in(path)).unwrap_or(i64::MAX);
    let names = store
        .worktree_names(path)
        .unwrap_or_default()
        .into_iter()
        .map(|row| ListedName {
            id: row.id,
            name: row.name,
            created_at: row.created_at,
        })
        .collect::<Vec<_>>();
    let working = orch.active_changes_in(path);
    let working_refs = working.iter().map(String::as_str).collect::<Vec<_>>();
    let counts = Worktrees::new(root)
        .project_git(Path::new(path), active, &names, &working_refs, |id| {
            tracker.borrow().get(id)
        })
        .await;
    ProjectEntry {
        path: path.to_string(),
        is_repo: counts.info.is_repo,
        branch: counts.info.branch,
        active,
        changes: counts.changes,
        insertions: counts.insertions,
        deletions: counts.deletions,
        dirty: counts.dirty,
        ahead: counts.ahead,
        behind: counts.behind,
        chats,
        running,
        worktrees: counts.worktrees.map(|items| {
            items
                .into_iter()
                .map(|item| ProjectWorktree {
                    id: item.id,
                    name: item.name,
                    branch: item.branch,
                    files: item.files,
                    insertions: item.insertions,
                    deletions: item.deletions,
                    working: item.working,
                })
                .collect()
        }),
    }
}

fn clone_github() -> legate_git::Github<legate_git::ProcessRun> {
    legate_git::Github::new()
}

fn clone_files() -> legate_git::Files<legate_git::ProcessRun, legate_git::OsFs> {
    legate_git::Files::new()
}

fn clone_history() -> legate_git::History<legate_git::ProcessRun> {
    legate_git::History::new()
}

struct SetupHold {
    codex: std::sync::Arc<legate_providers::CodexAdapter>,
    claude: std::sync::Arc<legate_providers::ClaudeAdapter>,
    cursor: std::sync::Arc<legate_providers::CursorAdapter>,
}

impl SetupHold {
    async fn run(self) -> Vec<legate_lead::Requirement> {
        // The whole environment, so registry entries like %USERPROFILE%\... expand.
        let mut env = legate_git::EnvMap::new();
        for (key, value) in std::env::vars_os() {
            if let (Some(key), Some(value)) = (key.to_str(), value.to_str()) {
                env.insert(key, value);
            }
        }
        legate_git::refresh_path(
            &legate_git::ProcessRun::command(),
            &mut env,
            legate_pty::host_platform(),
        )
        .await;
        if !env.path().is_empty() {
            // The setup probe's PATH is the one the person's shell would see.
            // `set_var` is process-global; only `setup_status` calls this.
            unsafe { std::env::set_var("PATH", env.path()) };
        }
        let setup = legate_lead::Setup::new(
            std::sync::Arc::new(legate_lead::SystemCommand),
            std::sync::Arc::new(legate_lead::ProviderSetup(self.claude)),
            std::sync::Arc::new(legate_lead::ProviderSetup(self.cursor)),
            legate_lead::Platform::current(),
        );
        setup
            .with_codex(std::sync::Arc::new(legate_lead::ProviderSetup(self.codex)))
            .status()
            .await
    }
}

async fn fire_one(
    triggers: &legate_lead::TriggerService,
    goals: &Rc<legate_lead::Goals>,
    mut trigger: Trigger,
    firing: Option<Firing>,
) {
    let text = firing
        .as_ref()
        .map(|item| item.text.clone())
        .unwrap_or_else(|| trigger.text.clone());
    trigger.last_fired = Some(system_now_ms());
    trigger.last_error = None;
    let _ = triggers.save(&trigger);
    let source = GoalSource {
        id: trigger.id.clone(),
        label: if is_scheduled(trigger.kind) {
            match trigger.kind {
                legate_lead::TriggerKind::Daily => {
                    format!("Every day at {}", trigger.at.as_deref().unwrap_or("?"))
                }
                _ => format!("Every {} hours", trigger.hours.unwrap_or(24)),
            }
        } else {
            "GitHub".to_string()
        },
    };
    if let Err(err) = goals
        .create(NewGoal {
            project: trigger.project.clone(),
            text,
            check: trigger.check.clone(),
            max_rounds: Some(trigger.max_rounds as f64),
            quick: None,
            source: Some(source),
        })
        .await
    {
        trigger.last_error = Some(err.to_string());
        let _ = triggers.save(&trigger);
    }
}

async fn force_github(
    store: &Rc<legate_store::Store>,
    triggers: &Rc<legate_lead::TriggerService>,
    goals: &Rc<legate_lead::Goals>,
    project: &str,
) {
    let Ok(raw) = store.triggers() else {
        return;
    };
    let list = raw
        .into_iter()
        .filter_map(|item| crate::session::stored_trigger(&item))
        .filter(|trigger| {
            trigger.project == project && trigger.enabled && !is_scheduled(trigger.kind)
        })
        .collect::<Vec<_>>();
    if list.is_empty() {
        return;
    }
    let kinds = list.iter().map(|trigger| trigger.kind).collect::<Vec<_>>();
    let facts = match github_facts(&legate_lead::SystemCommand, project, &kinds).await {
        Ok(facts) => facts,
        Err(err) => {
            for mut trigger in list {
                trigger.last_error = Some(err.clone());
                let _ = triggers.save(&trigger);
            }
            return;
        }
    };
    for mut trigger in list {
        let (fire, seen) = fresh_firings(&trigger, &facts);
        trigger.seen = seen;
        trigger.primed = true;
        trigger.last_error = None;
        let _ = triggers.save(&trigger);
        if let Some(first) = fire.into_iter().next() {
            fire_one(triggers, goals, trigger, Some(first)).await;
        }
    }
}
