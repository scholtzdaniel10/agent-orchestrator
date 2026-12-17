//! The person's context repos on this computer: their clones, which repo each project uses,
//! the note cache every agent's starting note reads, saved decisions, and sync.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, RwLock};

use legate_core::context::{
    LINE_MAX, SUMMARY_MAX, TITLE_MAX, index_lines, is_repo_name, is_slug, new_slug, note_text,
    parse_entry, project_key, render_entry,
};
use legate_core::context_scout::{
    PICK_LIST_MAX, READ_BATCH, Seen, SeenFile, by_priority, changed, parse_pick, parse_read,
    pick_prompt, read_prompt,
};
use legate_core::{
    ContextNote, ContextRepoStatus, ContextStatus, Entry, EntryKind, JobAccess, JobRecord,
    JobStatus, JobType, ProjectContextSettings, ProjectContextStatus, SavedContext, Settings,
};
use legate_git::{CmdRun, ContextGit, Github, ProcessRun};
use legate_lead::{JobRequest, JobSink};
use legate_store::Store;

use crate::error::AppError;

const NO_REPO: &str =
    "This project has no context repo. The person can set one up in Settings → Project context.";
const PUBLIC: &str = "That repo is public. Context can only go in a private repo.";
const BAD_NAME: &str = "Use owner/name for the repo.";
const FOLDERS_MAX: usize = 10;

const README: &str = "# Project context\n\nKept by Legate. Each folder under `projects/` holds \
one project's context: an `entries/` file per document, layout area or decision.\n";
const GITIGNORE: &str = "index.md\n.legate/\n";

const SCOUT_ROUTINE: &str = "Context scout";

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScoutStep {
    Pick,
    Read,
}

/// A scout job in flight. Kept in memory only: after a restart its files are simply still new.
struct PendingScout {
    project: String,
    repo: String,
    key: String,
    step: ScoutStep,
    files: Vec<String>,
    hashes: HashMap<String, String>,
    layout: bool,
}

/// The note cache, by project path.
pub(crate) type Notes = Arc<RwLock<HashMap<String, ContextNote>>>;

/// Reads a project's note from the cache, for run options.
pub(crate) fn note_for(notes: &Notes) -> legate_core::ContextFor {
    let notes = Arc::clone(notes);
    Rc::new(move |project| notes.read().ok()?.get(project).cloned())
}

/// Last sync result per linked repo, for this run of the app.
#[derive(Default, Clone)]
struct SyncState {
    last_sync: Option<i64>,
    last_error: Option<String>,
}

pub(crate) struct ContextService<G: CmdRun = ProcessRun> {
    data_dir: PathBuf,
    store: Rc<Store>,
    pub(crate) settings: Rc<RefCell<Settings>>,
    jobs: Rc<dyn JobSink>,
    git: ContextGit<ProcessRun>,
    github: Github<G>,
    notes: Notes,
    keys: RefCell<HashMap<String, String>>,
    sync: RefCell<HashMap<String, SyncState>>,
    locks: RefCell<HashMap<String, Rc<tokio::sync::Mutex<()>>>>,
    login: RefCell<Option<String>>,
    pending: RefCell<HashMap<String, PendingScout>>,
}

impl ContextService<ProcessRun> {
    pub fn new(
        data_dir: PathBuf,
        store: Rc<Store>,
        settings: Rc<RefCell<Settings>>,
        jobs: Rc<dyn JobSink>,
        notes: Notes,
    ) -> Self {
        let mut service = Self::with_github(data_dir, store, settings, jobs, Github::new());
        service.notes = notes;
        service
    }
}

impl<G: CmdRun> ContextService<G> {
    pub fn with_github(
        data_dir: PathBuf,
        store: Rc<Store>,
        settings: Rc<RefCell<Settings>>,
        jobs: Rc<dyn JobSink>,
        github: Github<G>,
    ) -> Self {
        Self {
            data_dir,
            store,
            settings,
            jobs,
            git: ContextGit::new(),
            github,
            notes: Arc::new(RwLock::new(HashMap::new())),
            keys: RefCell::new(HashMap::new()),
            sync: RefCell::new(HashMap::new()),
            locks: RefCell::new(HashMap::new()),
            login: RefCell::new(None),
            pending: RefCell::new(HashMap::new()),
        }
    }

    /// The note cache, by project path. Agents' run options read it.
    #[cfg(test)]
    pub fn notes(&self) -> Notes {
        Arc::clone(&self.notes)
    }

    fn context_root(&self) -> PathBuf {
        self.data_dir.join("context")
    }

    /// Where `repo`'s clone lives: `<data>/context/<owner>__<name>`.
    pub fn clone_dir(&self, repo: &str) -> PathBuf {
        self.context_root().join(repo.replacen('/', "__", 1))
    }

    fn repos(&self) -> Vec<String> {
        self.settings.borrow().prefs().context_repos
    }

    fn set_repos(&self, repos: Vec<String>) -> Result<(), AppError> {
        self.settings
            .borrow_mut()
            .set_prefs(&serde_json::json!({ "contextRepos": repos }))
            .map(drop)
            .map_err(|err| AppError::message(err.to_string()))
    }

    fn project_settings(&self, project: &str) -> ProjectContextSettings {
        self.store.get_project_context(project).unwrap_or_default()
    }

    /// The project's own linked repo, else the default.
    fn repo_for(&self, project: &str) -> Option<String> {
        let repos = self.repos();
        self.project_settings(project)
            .repo
            .filter(|repo| repos.contains(repo))
            .or_else(|| repos.first().cloned())
    }

    async fn key(&self, project: &str) -> String {
        if let Some(key) = self.keys.borrow().get(project) {
            return key.clone();
        }
        let origin = self.git.origin_url(Path::new(project)).await;
        let folder = Path::new(project)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let key = project_key(origin.as_deref(), &folder);
        self.keys
            .borrow_mut()
            .insert(project.to_string(), key.clone());
        key
    }

    fn dir_for(&self, repo: &str, key: &str) -> PathBuf {
        key.split('/')
            .fold(self.clone_dir(repo).join("projects"), |dir, part| {
                dir.join(part)
            })
    }

    /// The project's folder in its context repo's clone.
    pub async fn project_dir(&self, project: &str) -> Option<PathBuf> {
        let repo = self.repo_for(project)?;
        let key = self.key(project).await;
        Some(self.dir_for(&repo, &key))
    }

    fn lock(&self, repo: &str) -> Rc<tokio::sync::Mutex<()>> {
        Rc::clone(self.locks.borrow_mut().entry(repo.to_string()).or_default())
    }

    fn record(&self, repo: &str, result: Result<(), String>) {
        let mut sync = self.sync.borrow_mut();
        let state = sync.entry(repo.to_string()).or_default();
        match result {
            Ok(()) => {
                state.last_sync = Some(now_ms());
                state.last_error = None;
            }
            Err(err) => state.last_error = Some(err),
        }
    }

    /// Commit and push `repo`'s clone. The caller holds the repo's lock.
    async fn save_repo(&self, repo: &str, key: &str) {
        let clone = self.clone_dir(repo);
        scaffold(&clone);
        let result = self
            .git
            .save(&clone, &format!("Update context for {key}"))
            .await
            .map_err(|err| err.to_string());
        self.record(repo, result);
    }

    /// Re-read the project's entries: rewrite `index.md` and the note cache.
    pub async fn refresh(&self, project: &str) {
        let Some(dir) = self.project_dir(project).await else {
            self.drop_note(project);
            return;
        };
        let entries = read_entries(&dir);
        let index = dir.join("index.md");
        if entries.is_empty() {
            let _ = std::fs::remove_file(index);
        } else {
            let _ = std::fs::write(index, index_lines(&entries).join("\n") + "\n");
        }
        let text = note_text(&dir.to_string_lossy(), &entries);
        if text.is_empty() {
            self.drop_note(project);
            return;
        }
        let note = ContextNote {
            text,
            dir: dir.to_string_lossy().into_owned(),
            extra: self.project_settings(project).folders,
        };
        if let Ok(mut notes) = self.notes.write() {
            notes.insert(project.to_string(), note);
        }
    }

    fn drop_note(&self, project: &str) {
        if let Ok(mut notes) = self.notes.write() {
            notes.remove(project);
        }
    }

    /// Save a decision the Lead settled in chat `chat_id`; `replaces` overwrites that decision.
    pub async fn save_decision(
        &self,
        project: &str,
        chat_id: &str,
        title: &str,
        decision: &str,
        why: Option<&str>,
        replaces: Option<&str>,
    ) -> Result<SavedContext, AppError> {
        let title: String = title.trim().chars().take(TITLE_MAX).collect();
        let decision = decision.trim();
        if title.is_empty() || decision.is_empty() {
            return Err(AppError::message("A decision needs a title and its text."));
        }
        let repo = self
            .repo_for(project)
            .ok_or_else(|| AppError::message(NO_REPO))?;
        let key = self.key(project).await;
        let entries = self.dir_for(&repo, &key).join("entries");
        let lock = self.lock(&repo);
        let _guard = lock.lock().await;
        let slug = match replaces {
            Some(slug) => {
                let saved = is_slug(slug)
                    .then(|| std::fs::read_to_string(entries.join(format!("{slug}.md"))).ok())
                    .flatten()
                    .and_then(|text| parse_entry(slug, &text));
                if saved.is_none_or(|entry| entry.kind != EntryKind::Decision) {
                    return Err(AppError::message(
                        "replaces must be the slug of a saved decision.",
                    ));
                }
                slug.to_string()
            }
            None => new_slug(EntryKind::Decision, &title, |slug| {
                entries.join(format!("{slug}.md")).exists()
            }),
        };
        let mut summary = decision.to_string();
        if let Some(why) = why.map(str::trim).filter(|why| !why.is_empty()) {
            summary.push_str("\n\nWhy: ");
            summary.push_str(why);
        }
        let entry = Entry {
            slug: slug.clone(),
            kind: EntryKind::Decision,
            title: title.clone(),
            line: first_sentence(decision).chars().take(LINE_MAX).collect(),
            summary: summary.chars().take(SUMMARY_MAX).collect(),
            path: None,
            outside: None,
            computer: None,
            hash: None,
            source: format!("chat:{chat_id}"),
            updated: today(),
        };
        std::fs::create_dir_all(&entries).map_err(io)?;
        std::fs::write(entries.join(format!("{slug}.md")), render_entry(&entry)).map_err(io)?;
        self.save_repo(&repo, &key).await;
        drop(_guard);
        self.refresh(project).await;
        Ok(SavedContext { slug, title })
    }

    /// Delete one entry, for Undo.
    pub async fn undo(&self, project: &str, slug: &str) -> Result<(), AppError> {
        if !is_slug(slug) {
            return Err(AppError::message("That is not a context entry."));
        }
        let repo = self
            .repo_for(project)
            .ok_or_else(|| AppError::message(NO_REPO))?;
        let key = self.key(project).await;
        let file = self
            .dir_for(&repo, &key)
            .join("entries")
            .join(format!("{slug}.md"));
        let lock = self.lock(&repo);
        let guard = lock.lock().await;
        if file.is_file() {
            std::fs::remove_file(&file).map_err(io)?;
        }
        self.save_repo(&repo, &key).await;
        drop(guard);
        self.refresh(project).await;
        Ok(())
    }

    /// The open project's part of the status; `None` without a project.
    pub async fn project_status(&self, project: &str) -> Option<ProjectContextStatus> {
        if project.is_empty() {
            return None;
        }
        let key = self.key(project).await;
        let dir = self.project_dir(project).await;
        Some(ProjectContextStatus {
            key,
            entries: dir
                .as_deref()
                .map(read_entries)
                .map_or(0, |list| list.len()),
            dir: dir
                .map(|dir| dir.to_string_lossy().into_owned())
                .unwrap_or_default(),
            settings: self.project_settings(project),
            scanning: self.scanning(project),
        })
    }

    pub async fn status(&self, project: &str) -> ContextStatus {
        let github = self.github.available().await;
        if github && self.login.borrow().is_none() {
            let login = self.github.login().await;
            *self.login.borrow_mut() = login;
        }
        let project = self.project_status(project).await;
        let repos = self.repos();
        let sync = self.sync.borrow().clone();
        let login = self.login.borrow().clone();
        ContextStatus {
            github,
            login,
            repos: repos
                .iter()
                .enumerate()
                .map(|(index, repo)| {
                    let state = sync.get(repo).cloned().unwrap_or_default();
                    ContextRepoStatus {
                        name_with_owner: repo.clone(),
                        is_default: index == 0,
                        last_sync: state.last_sync,
                        last_error: state.last_error,
                    }
                })
                .collect(),
            project,
        }
    }

    /// Create a private repo, or check that an existing one is private, then clone and link it.
    /// The open `project` (empty for none) gets its note rebuilt and, if it scans on open, a scan.
    pub async fn link(
        &self,
        name_with_owner: &str,
        create: bool,
        project: &str,
    ) -> Result<(), AppError> {
        if !is_repo_name(name_with_owner) {
            return Err(AppError::message(BAD_NAME));
        }
        if create {
            self.github
                .create_private(name_with_owner)
                .await
                .map_err(|err| AppError::message(err.to_string()))?;
        } else if !self
            .github
            .is_private(name_with_owner)
            .await
            .map_err(|err| AppError::message(err.to_string()))?
        {
            return Err(AppError::message(PUBLIC));
        }
        let clone = self.clone_dir(name_with_owner);
        if !clone.exists() {
            std::fs::create_dir_all(self.context_root()).map_err(io)?;
            self.github
                .clone_to(name_with_owner, &clone)
                .await
                .map_err(|err| AppError::message(err.to_string()))?;
        }
        let mut repos = self.repos();
        if !repos.iter().any(|repo| repo == name_with_owner) {
            repos.push(name_with_owner.to_string());
            self.set_repos(repos)?;
        }
        let lock = self.lock(name_with_owner);
        let guard = lock.lock().await;
        self.save_repo(name_with_owner, "setup").await;
        drop(guard);
        if !project.is_empty() {
            self.refresh(project).await;
            self.on_project_open(project).await;
        }
        Ok(())
    }

    /// Forget a repo and delete its clone on this computer. The repo on GitHub stays.
    pub fn unlink(&self, name_with_owner: &str) -> Result<(), AppError> {
        if !is_repo_name(name_with_owner) {
            return Err(AppError::message(BAD_NAME));
        }
        let mut repos = self.repos();
        repos.retain(|repo| repo != name_with_owner);
        self.set_repos(repos)?;
        let clone = self.clone_dir(name_with_owner);
        if clone.exists() {
            let root = self.context_root().canonicalize().map_err(io)?;
            let target = clone.canonicalize().map_err(io)?;
            if target == root || !target.starts_with(&root) {
                return Err(AppError::message(
                    "That clone is not in Legate's context folder.",
                ));
            }
            std::fs::remove_dir_all(&target).map_err(io)?;
        }
        if let Ok(mut notes) = self.notes.write() {
            notes.clear();
        }
        Ok(())
    }

    /// Put a linked repo first, so projects without their own choice use it.
    pub fn make_default(&self, name_with_owner: &str) -> Result<(), AppError> {
        let mut repos = self.repos();
        let Some(at) = repos.iter().position(|repo| repo == name_with_owner) else {
            return Err(AppError::message("That repo is not linked."));
        };
        let repo = repos.remove(at);
        repos.insert(0, repo);
        self.set_repos(repos)
    }

    /// Save the project's context settings and rebuild its note.
    pub async fn set_project(
        &self,
        project: &str,
        mut settings: ProjectContextSettings,
    ) -> Result<(), AppError> {
        if project.is_empty() {
            return Err(AppError::message("Open a project first."));
        }
        if let Some(repo) = &settings.repo
            && !self.repos().contains(repo)
        {
            return Err(AppError::message("That repo is not linked."));
        }
        let mut kept = std::collections::HashSet::new();
        settings
            .folders
            .retain(|folder| kept.insert(folder.clone()));
        if settings.folders.len() > FOLDERS_MAX {
            return Err(AppError::message(format!(
                "A project can have at most {FOLDERS_MAX} extra folders."
            )));
        }
        if let Some(missing) = settings
            .folders
            .iter()
            .find(|folder| !Path::new(folder).is_dir())
        {
            return Err(AppError::message(format!("{missing} is not a folder.")));
        }
        self.store
            .set_project_context(project, &settings)
            .map_err(|err| AppError::message(err.to_string()))?;
        self.refresh(project).await;
        Ok(())
    }

    /// A scout is running for the project.
    pub fn scanning(&self, project: &str) -> bool {
        self.pending
            .borrow()
            .values()
            .any(|scout| scout.project == project)
    }

    /// Scout new or changed files, unless the project turned automatic scans off.
    pub async fn on_project_open(&self, project: &str) {
        if self.project_settings(project).auto_scan {
            self.scan(project, false).await;
        }
    }

    /// Scout every file again, and the layout, whatever was seen before.
    pub async fn rescan(&self, project: &str) {
        self.scan(project, true).await;
    }

    async fn scan(&self, project: &str, full: bool) {
        if project.is_empty() || self.scanning(project) {
            return;
        }
        let Some(repo) = self.repo_for(project) else {
            return;
        };
        let key = self.key(project).await;
        let dir = self.dir_for(&repo, &key);
        let mut files = self.git.project_files(Path::new(project)).await;
        for folder in self.project_settings(project).folders {
            files.extend(self.git.folder_files(Path::new(&folder)).await);
        }
        let entries = read_entries(&dir);
        let mut list: Vec<String> = if full {
            files.iter().map(|(path, _)| path.clone()).collect()
        } else {
            let known = entries
                .iter()
                .filter_map(|entry| entry.hash.clone())
                .collect();
            changed(&files, &read_seen(&dir), &known)
        };
        if list.is_empty() {
            return;
        }
        by_priority(&mut list);
        let step = if list.len() > READ_BATCH {
            list.truncate(PICK_LIST_MAX);
            ScoutStep::Pick
        } else {
            ScoutStep::Read
        };
        let listed: std::collections::HashSet<&String> = list.iter().collect();
        let hashes = files
            .iter()
            .filter(|(path, _)| listed.contains(path))
            .cloned()
            .collect();
        // Checked again: the file listing above awaited, and another open may have started one.
        if self.scanning(project) {
            return;
        }
        self.submit(PendingScout {
            project: project.to_string(),
            repo,
            key,
            step,
            files: list,
            hashes,
            layout: full || entries.is_empty(),
        });
    }

    fn submit(&self, scout: PendingScout) {
        let (title, prompt) = match scout.step {
            ScoutStep::Pick => ("Context scout: pick", pick_prompt(&scout.files)),
            ScoutStep::Read => (
                "Context scout: read",
                read_prompt(&scout.files, scout.layout),
            ),
        };
        let request = JobRequest {
            job_type: JobType::Planning,
            prompt,
            provider: None,
            access: Some(JobAccess::Read),
            title: Some(title.to_string()),
            routine: Some(SCOUT_ROUTINE.to_string()),
            project: Some(scout.project.clone()),
            ..JobRequest::default()
        };
        match self.jobs.submit(request) {
            Ok(record) => {
                self.pending.borrow_mut().insert(record.id, scout);
            }
            Err(err) => tracing::warn!("Context scout not started: {err}"),
        }
    }

    /// Take a finished scout's result. A failed or unreadable one writes nothing and marks
    /// nothing seen, so its files are offered again next time.
    pub async fn on_job_finished(&self, job: &JobRecord) {
        if !matches!(job.status, JobStatus::Done | JobStatus::Failed) {
            return;
        }
        let Some(scout) = self.pending.borrow_mut().remove(&job.id) else {
            return;
        };
        if job.status != JobStatus::Done || !self.repos().contains(&scout.repo) {
            return;
        }
        match scout.step {
            ScoutStep::Pick => {
                let Ok(picks) = parse_pick(&job.output, &scout.files) else {
                    return;
                };
                let dir = self.dir_for(&scout.repo, &scout.key);
                let mut seen = read_seen(&dir);
                for file in scout.files.iter().filter(|file| !picks.contains(file)) {
                    if let Some(hash) = scout.hashes.get(file) {
                        seen.insert(
                            file.clone(),
                            SeenFile {
                                hash: hash.clone(),
                                picked: false,
                            },
                        );
                    }
                }
                write_seen(&dir, &seen);
                if !picks.is_empty() {
                    self.submit(PendingScout {
                        step: ScoutStep::Read,
                        files: picks,
                        ..scout
                    });
                }
            }
            ScoutStep::Read => self.apply_read(scout, &job.output).await,
        }
    }

    async fn apply_read(&self, scout: PendingScout, output: &str) {
        let Ok(result) = parse_read(output, &scout.files) else {
            return;
        };
        let dir = self.dir_for(&scout.repo, &scout.key);
        let entries_dir = dir.join("entries");
        let lock = self.lock(&scout.repo);
        let guard = lock.lock().await;
        if std::fs::create_dir_all(&entries_dir).is_err() {
            return;
        }
        let file_of = |slug: &str| entries_dir.join(format!("{slug}.md"));
        let existing = read_entries(&dir);
        let computer = computer_name();
        for item in &result.entries {
            let inside = !Path::new(&item.file).is_absolute();
            let old = existing.iter().find(|entry| {
                entry.kind == EntryKind::File
                    && if inside {
                        entry.path.as_deref() == Some(item.file.as_str())
                    } else {
                        entry.outside.as_deref() == Some(item.file.as_str())
                    }
            });
            if !item.useful {
                if let Some(old) = old {
                    let _ = std::fs::remove_file(file_of(&old.slug));
                }
                continue;
            }
            let slug = old.map(|entry| entry.slug.clone()).unwrap_or_else(|| {
                new_slug(EntryKind::File, &item.title, |slug| file_of(slug).exists())
            });
            let entry = Entry {
                slug,
                kind: EntryKind::File,
                title: item.title.clone(),
                line: item.line.clone(),
                summary: item.summary.clone(),
                path: inside.then(|| item.file.clone()),
                outside: (!inside).then(|| item.file.clone()),
                computer: (!inside).then(|| computer.clone()),
                hash: scout.hashes.get(&item.file).cloned(),
                source: "scout".to_string(),
                updated: today(),
            };
            let _ = std::fs::write(file_of(&entry.slug), render_entry(&entry));
        }
        if scout.layout && !result.layout.is_empty() {
            for old in existing
                .iter()
                .filter(|entry| entry.kind == EntryKind::Layout)
            {
                let _ = std::fs::remove_file(file_of(&old.slug));
            }
            for area in &result.layout {
                let entry = Entry {
                    slug: new_slug(EntryKind::Layout, &area.area, |slug| file_of(slug).exists()),
                    kind: EntryKind::Layout,
                    title: area.area.clone(),
                    line: area.line.clone(),
                    summary: area.summary.clone(),
                    path: Some(area.area.clone()),
                    outside: None,
                    computer: None,
                    hash: None,
                    source: "scout".to_string(),
                    updated: today(),
                };
                let _ = std::fs::write(file_of(&entry.slug), render_entry(&entry));
            }
        }
        let mut seen = read_seen(&dir);
        for file in &scout.files {
            if let Some(hash) = scout.hashes.get(file) {
                seen.insert(
                    file.clone(),
                    SeenFile {
                        hash: hash.clone(),
                        picked: true,
                    },
                );
            }
        }
        write_seen(&dir, &seen);
        self.save_repo(&scout.repo, &scout.key).await;
        drop(guard);
        self.refresh(&scout.project).await;
    }

    /// Pull every linked repo, then rebuild the open project's note from what came in.
    pub async fn startup_pull(&self, project: &str) {
        for repo in self.repos() {
            let clone = self.clone_dir(&repo);
            if !clone.is_dir() {
                self.record(&repo, Err("Not cloned on this computer.".into()));
                continue;
            }
            let lock = self.lock(&repo);
            let _guard = lock.lock().await;
            let result = self.git.pull(&clone).await.map_err(|err| err.to_string());
            self.record(&repo, result);
        }
        if !project.is_empty() {
            self.refresh(project).await;
        }
    }
}

/// Write the repo's README and `.gitignore` when they are missing.
fn scaffold(clone: &Path) {
    for (name, text) in [("README.md", README), (".gitignore", GITIGNORE)] {
        let path = clone.join(name);
        if !path.exists() {
            let _ = std::fs::write(path, text);
        }
    }
}

/// The entries in `dir/entries`, skipping files that are not Legate's.
fn read_entries(dir: &Path) -> Vec<Entry> {
    let Ok(items) = std::fs::read_dir(dir.join("entries")) else {
        return Vec::new();
    };
    items
        .flatten()
        .filter_map(|item| {
            let path = item.path();
            let slug = path.file_stem()?.to_str()?.to_string();
            if path.extension()? != "md" || !is_slug(&slug) {
                return None;
            }
            parse_entry(&slug, &std::fs::read_to_string(&path).ok()?)
        })
        .collect()
}

/// What this computer has seen, from the project folder's untracked `.legate/seen.json`.
fn read_seen(dir: &Path) -> Seen {
    std::fs::read_to_string(dir.join(".legate").join("seen.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn write_seen(dir: &Path, seen: &Seen) {
    let folder = dir.join(".legate");
    if std::fs::create_dir_all(&folder).is_ok()
        && let Ok(text) = serde_json::to_string(seen)
    {
        let _ = std::fs::write(folder.join("seen.json"), text);
    }
}

fn computer_name() -> String {
    ["COMPUTERNAME", "HOSTNAME"]
        .iter()
        .find_map(|name| {
            std::env::var(name)
                .ok()
                .filter(|value| !value.trim().is_empty())
        })
        .unwrap_or_else(|| "unknown".to_string())
}

fn first_sentence(text: &str) -> String {
    let line = text.lines().next().unwrap_or("").trim();
    match line.find(". ") {
        Some(at) => line[..=at].to_string(),
        None => line.to_string(),
    }
}

fn io(err: std::io::Error) -> AppError {
    AppError::message(err.to_string())
}

fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::rc::Rc;

    use legate_core::{JobRecord, ProjectContextSettings, Settings};
    use legate_git::{CmdOut, CmdRun, FnRun, Github, ProcessRun};
    use legate_lead::{JobRequest, JobSink, LeadError};
    use legate_store::Store;

    use super::*;

    #[derive(Default)]
    pub(super) struct FakeJobs {
        pub submitted: RefCell<Vec<JobRequest>>,
    }

    impl JobSink for FakeJobs {
        fn submit(&self, request: JobRequest) -> Result<JobRecord, LeadError> {
            let id = format!("job{}", self.submitted.borrow().len() + 1);
            self.submitted.borrow_mut().push(request.clone());
            Ok(job_record(&id, &request.prompt, request.routine, ""))
        }
        fn list(&self) -> Vec<JobRecord> {
            Vec::new()
        }
        fn get(&self, _id: &str) -> Option<JobRecord> {
            None
        }
        fn cancel(&self, _id: &str) -> Result<(), LeadError> {
            Ok(())
        }
        fn on_update(&self, _callback: Rc<dyn Fn(JobRecord)>) -> Box<dyn FnOnce()> {
            Box::new(|| {})
        }
    }

    pub(super) fn job_record(
        id: &str,
        prompt: &str,
        routine: Option<String>,
        output: &str,
    ) -> JobRecord {
        JobRecord {
            id: id.to_string(),
            job_type: legate_core::JobType::Planning,
            prompt: prompt.to_string(),
            provider: None,
            status: legate_core::JobStatus::Done,
            output: output.to_string(),
            failed_over: Vec::new(),
            steps: None,
            steps_dropped: None,
            model: None,
            reason: None,
            edit: None,
            access: Some(legate_core::JobAccess::Read),
            change: None,
            group: None,
            lead_message: None,
            routine,
            title: None,
            session_id: None,
            goal: None,
            base: None,
            error: None,
            owner_id: None,
            heartbeat_at: None,
            cancel_requested: None,
            extra: Default::default(),
        }
    }

    pub(super) fn git(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .args(args)
            .current_dir(dir)
            .status()
            .expect("git")
            .success();
        assert!(ok, "git {args:?} in {}", dir.display());
    }

    fn identify(dir: &Path) {
        git(dir, &["config", "user.name", "test"]);
        git(dir, &["config", "user.email", "test@example.invalid"]);
        git(dir, &["config", "commit.gpgsign", "false"]);
        git(dir, &["config", "core.autocrlf", "false"]);
    }

    pub(super) struct Fixture<G: CmdRun = ProcessRun> {
        pub root: PathBuf,
        pub service: ContextService<G>,
        pub jobs: Rc<FakeJobs>,
        pub project: String,
    }

    impl<G: CmdRun> Drop for Fixture<G> {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    impl<G: CmdRun> Fixture<G> {
        /// A bare remote with one commit, cloned where `repo`'s clone belongs.
        pub fn remote_for(&self, repo: &str) {
            let name = repo.replace('/', "_");
            let seed = self.root.join(format!("seed-{name}"));
            fs::create_dir_all(&seed).expect("mkdir");
            git(&seed, &["init", "-b", "main"]);
            identify(&seed);
            fs::write(seed.join("README.md"), "context\n").expect("write");
            git(&seed, &["add", "README.md"]);
            git(&seed, &["commit", "-q", "-m", "init"]);
            let remote = self.root.join(format!("{name}.git"));
            git(
                &self.root,
                &["init", "--bare", "-b", "main", &remote.to_string_lossy()],
            );
            git(
                &seed,
                &["remote", "add", "origin", &remote.to_string_lossy()],
            );
            git(&seed, &["push", "-q", "-u", "origin", "main"]);
            let clone = self.service.clone_dir(repo);
            fs::create_dir_all(clone.parent().expect("parent")).expect("mkdir");
            git(
                &self.root,
                &[
                    "clone",
                    "-q",
                    &remote.to_string_lossy(),
                    &clone.to_string_lossy(),
                ],
            );
            identify(&clone);
        }

        pub fn remote(&self, repo: &str) -> PathBuf {
            self.root.join(format!("{}.git", repo.replace('/', "_")))
        }

        pub fn entry(&self, repo: &str, slug: &str) -> PathBuf {
            self.service
                .clone_dir(repo)
                .join("projects/github.com/acme/shop/entries")
                .join(format!("{slug}.md"))
        }
    }

    pub(super) fn fixture_with<G: CmdRun>(github: Github<G>) -> Fixture<G> {
        let root = std::env::temp_dir().join(format!("legate-context-{}", uuid::Uuid::new_v4()));
        let data = root.join("data");
        fs::create_dir_all(&data).expect("mkdir");
        let settings = Rc::new(RefCell::new(Settings::open(data.join("settings.json"))));
        settings
            .borrow_mut()
            .set_prefs(&serde_json::json!({"contextRepos": ["acme/notes"]}))
            .expect("prefs");
        let jobs = Rc::new(FakeJobs::default());
        let store = Rc::new(Store::open(":memory:").expect("store"));
        let service = ContextService::with_github(
            data,
            store,
            settings,
            Rc::clone(&jobs) as Rc<dyn JobSink>,
            github,
        );
        let project = root.join("shop");
        fs::create_dir_all(&project).expect("mkdir");
        git(&project, &["init", "-q", "-b", "main"]);
        identify(&project);
        git(
            &project,
            &[
                "remote",
                "add",
                "origin",
                "https://github.com/acme/shop.git",
            ],
        );
        let fixture = Fixture {
            root,
            service,
            jobs,
            project: project.to_string_lossy().into_owned(),
        };
        fixture.remote_for("acme/notes");
        fixture
    }

    pub(super) fn fixture() -> Fixture {
        fixture_with(Github::new())
    }

    #[tokio::test]
    async fn a_saved_decision_writes_an_entry_updates_the_note_and_pushes() {
        let f = fixture();
        let saved = f
            .service
            .save_decision(
                &f.project,
                "c1",
                "Prices include VAT",
                "Prices include VAT. Always.",
                Some("The law says so"),
                None,
            )
            .await
            .expect("saved");
        assert_eq!(saved.slug, "decision-prices-include-vat");
        assert_eq!(saved.title, "Prices include VAT");
        let note = f
            .service
            .notes()
            .read()
            .expect("notes")
            .get(&f.project)
            .cloned()
            .expect("note");
        assert!(note.text.contains("- Decision ("), "{}", note.text);
        assert!(Path::new(&note.dir).ends_with("projects/github.com/acme/shop"));
        let check = f.root.join("check");
        git(
            &f.root,
            &[
                "clone",
                "-q",
                &f.remote("acme/notes").to_string_lossy(),
                &check.to_string_lossy(),
            ],
        );
        let text = fs::read_to_string(
            check.join("projects/github.com/acme/shop/entries/decision-prices-include-vat.md"),
        )
        .expect("pushed");
        let text = text.replace("\r\n", "\n");
        assert!(
            text.contains("source: chat:c1")
                && text.contains("\nPrices include VAT.\n")
                && text.contains("Why: The law says so"),
            "{text}"
        );
        assert!(check.join(".gitignore").exists());
        assert!(
            !check
                .join("projects/github.com/acme/shop/index.md")
                .exists()
        );
    }

    #[tokio::test]
    async fn replaces_overwrites_the_named_decision() {
        let f = fixture();
        let first = f
            .service
            .save_decision(&f.project, "c1", "Rounding", "Round up.", None, None)
            .await
            .expect("first");
        let second = f
            .service
            .save_decision(
                &f.project,
                "c2",
                "Rounding rule",
                "Round half to even.",
                None,
                Some(&first.slug),
            )
            .await
            .expect("second");
        assert_eq!(second.slug, first.slug);
        let text = fs::read_to_string(f.entry("acme/notes", &first.slug)).expect("entry");
        assert!(text.contains("Round half to even.") && !text.contains("Round up."));
        assert!(
            f.service
                .save_decision(&f.project, "c3", "X", "Y.", None, Some("decision-missing"))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn undo_refuses_a_slug_with_path_parts() {
        let f = fixture();
        let saved = f
            .service
            .save_decision(&f.project, "c1", "Keep it", "Keep it.", None, None)
            .await
            .expect("saved");
        let project_dir = f.service.project_dir(&f.project).await.expect("dir");
        fs::write(project_dir.join("sentinel.md"), "keep").expect("write");
        for slug in ["../sentinel", "a/b", "..", "../../x", ""] {
            assert!(f.service.undo(&f.project, slug).await.is_err(), "{slug}");
        }
        assert!(project_dir.join("sentinel.md").exists());
        f.service.undo(&f.project, &saved.slug).await.expect("undo");
        assert!(!f.entry("acme/notes", &saved.slug).exists());
        assert!(
            f.service
                .notes()
                .read()
                .expect("notes")
                .get(&f.project)
                .is_none()
        );
    }

    #[tokio::test]
    async fn unlink_only_removes_the_clone_inside_the_context_folder() {
        let f = fixture();
        let context = f.root.join("data/context");
        fs::write(context.join("keep.txt"), "keep").expect("write");
        fs::write(f.root.join("data/other.txt"), "keep").expect("write");
        assert!(f.service.unlink("../x").is_err());
        f.service.unlink("acme/notes").expect("unlink");
        assert!(!f.service.clone_dir("acme/notes").exists());
        assert!(context.join("keep.txt").exists() && f.root.join("data/other.txt").exists());
        assert!(f.remote("acme/notes").exists());
        assert!(f.service.settings.borrow().prefs().context_repos.is_empty());
    }

    #[tokio::test]
    async fn a_project_switched_to_another_repo_starts_empty_and_the_old_entries_stay() {
        let f = fixture();
        let saved = f
            .service
            .save_decision(&f.project, "c1", "Keep it", "Keep it.", None, None)
            .await
            .expect("saved");
        f.service
            .settings
            .borrow_mut()
            .set_prefs(&serde_json::json!({"contextRepos": ["acme/notes", "acme/other"]}))
            .expect("prefs");
        f.remote_for("acme/other");
        f.service
            .set_project(
                &f.project,
                ProjectContextSettings {
                    repo: Some("acme/other".into()),
                    ..Default::default()
                },
            )
            .await
            .expect("set");
        let status = f.service.project_status(&f.project).await.expect("status");
        assert_eq!(status.entries, 0);
        assert!(status.dir.contains("acme__other"));
        assert!(f.entry("acme/notes", &saved.slug).exists());
        assert!(
            f.service
                .notes()
                .read()
                .expect("notes")
                .get(&f.project)
                .is_none()
        );
    }

    #[tokio::test]
    async fn link_refuses_a_public_repo() {
        let github = Github::with(
            FnRun::new(|_command, _args, _cwd| {
                std::future::ready(CmdOut::ok("{\"isPrivate\":false}\n"))
            }),
            || "000000".to_string(),
        );
        let f = fixture_with(github);
        let err = f
            .service
            .link("acme/open", false, "")
            .await
            .expect_err("public");
        assert!(err.to_string().contains("public"), "{err}");
        assert!(!f.service.clone_dir("acme/open").exists());
        assert_eq!(
            f.service.settings.borrow().prefs().context_repos,
            ["acme/notes"]
        );
    }

    fn private_github() -> Github<impl CmdRun> {
        Github::with(
            FnRun::new(|_command, _args, _cwd| {
                std::future::ready(CmdOut::ok("{\"isPrivate\":true}\n"))
            }),
            || "000000".to_string(),
        )
    }

    #[tokio::test]
    async fn linking_the_first_repo_scans_the_open_project() {
        let f = fixture_with(private_github());
        f.service
            .settings
            .borrow_mut()
            .set_prefs(&serde_json::json!({"contextRepos": []}))
            .expect("prefs");
        f.remote_for("acme/new");
        write(Path::new(&f.project), "README.md", "# Shop\n");
        f.service
            .link("acme/new", false, &f.project)
            .await
            .expect("link");
        assert_eq!(f.jobs.submitted.borrow().len(), 1);
        assert!(f.service.scanning(&f.project));
    }

    #[tokio::test]
    async fn undoing_the_last_entry_removes_the_index() {
        let f = fixture();
        let one = f
            .service
            .save_decision(&f.project, "c1", "One", "One.", None, None)
            .await
            .expect("one");
        let two = f
            .service
            .save_decision(&f.project, "c1", "Two", "Two.", None, None)
            .await
            .expect("two");
        let index = f
            .service
            .project_dir(&f.project)
            .await
            .expect("dir")
            .join("index.md");
        f.service.undo(&f.project, &one.slug).await.expect("undo");
        assert!(index.exists());
        f.service.undo(&f.project, &two.slug).await.expect("undo");
        assert!(!index.exists());
    }

    #[tokio::test]
    async fn replaces_never_overwrites_a_file_entry() {
        let f = fixture();
        let entries = f
            .service
            .project_dir(&f.project)
            .await
            .expect("dir")
            .join("entries");
        let file = Entry {
            slug: "decision-log".into(),
            kind: EntryKind::File,
            title: "Decision log".into(),
            line: "Past decisions.".into(),
            summary: "Read it.".into(),
            path: Some("docs/decisions.md".into()),
            outside: None,
            computer: None,
            hash: None,
            source: "scout".into(),
            updated: "2026-12-17".into(),
        };
        write(&entries, "decision-log.md", &render_entry(&file));
        let before = fs::read_to_string(entries.join("decision-log.md")).expect("read");
        assert!(
            f.service
                .save_decision(&f.project, "c1", "X", "Y.", None, Some("decision-log"))
                .await
                .is_err()
        );
        assert_eq!(
            fs::read_to_string(entries.join("decision-log.md")).expect("read"),
            before
        );
    }

    #[tokio::test]
    async fn repeated_extra_folders_are_kept_once() {
        let f = fixture();
        let a = f.root.join("a");
        let b = f.root.join("b");
        fs::create_dir_all(&a).expect("mkdir");
        fs::create_dir_all(&b).expect("mkdir");
        let (a, b) = (
            a.to_string_lossy().into_owned(),
            b.to_string_lossy().into_owned(),
        );
        f.service
            .set_project(
                &f.project,
                ProjectContextSettings {
                    folders: vec![a.clone(), b.clone(), a.clone()],
                    ..Default::default()
                },
            )
            .await
            .expect("set");
        assert_eq!(f.service.project_settings(&f.project).folders, [a, b]);
    }

    fn write(dir: &Path, rel: &str, text: &str) {
        let path = dir.join(rel);
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        fs::write(path, text).expect("write");
    }

    fn read_output(entries: &[(&str, bool)]) -> String {
        let items: Vec<String> = entries
            .iter()
            .map(|(file, useful)| {
                format!("{{\"file\":\"{file}\",\"useful\":{useful},\"title\":\"About {file}\",\"line\":\"What {file} says.\",\"summary\":\"Rules in {file}.\"}}")
            })
            .collect();
        format!(
            "Done.\n```json\n{{\"entries\":[{}],\"layout\":[{{\"area\":\"src\",\"line\":\"The code.\",\"summary\":\"Start at main.\"}}]}}\n```",
            items.join(",")
        )
    }

    async fn finish(f: &Fixture, output: &str) {
        let last = f.jobs.submitted.borrow().len();
        let request = f.jobs.submitted.borrow()[last - 1].clone();
        let job = job_record(
            &format!("job{last}"),
            &request.prompt,
            request.routine,
            output,
        );
        f.service.on_job_finished(&job).await;
    }

    fn titles(f: &Fixture) -> Vec<String> {
        f.jobs
            .submitted
            .borrow()
            .iter()
            .map(|request| request.title.clone().unwrap_or_default())
            .collect()
    }

    #[tokio::test]
    async fn first_open_submits_one_read_scout_with_layout() {
        let f = fixture();
        write(Path::new(&f.project), "README.md", "# Shop\n");
        f.service.on_project_open(&f.project).await;
        let submitted = f.jobs.submitted.borrow();
        assert_eq!(submitted.len(), 1);
        let job = &submitted[0];
        assert_eq!(job.title.as_deref(), Some("Context scout: read"));
        assert_eq!(job.routine.as_deref(), Some("Context scout"));
        assert_eq!(job.access, Some(legate_core::JobAccess::Read));
        assert_eq!(job.project.as_deref(), Some(f.project.as_str()));
        assert!(job.prompt.contains("README.md") && job.prompt.contains("\"layout\""));
        assert!(f.service.scanning(&f.project));
    }

    #[tokio::test]
    async fn scout_requests_never_name_a_provider() {
        let f = fixture();
        write(Path::new(&f.project), "README.md", "# Shop\n");
        f.service.on_project_open(&f.project).await;
        assert!(
            f.jobs
                .submitted
                .borrow()
                .iter()
                .all(|job| job.provider.is_none())
        );
    }

    #[tokio::test]
    async fn more_than_forty_new_files_submits_a_pick_first() {
        let f = fixture();
        for i in 0..45 {
            write(Path::new(&f.project), &format!("docs/note{i:02}.md"), "x\n");
        }
        f.service.on_project_open(&f.project).await;
        assert_eq!(titles(&f), ["Context scout: pick"]);
        assert!(f.jobs.submitted.borrow()[0].prompt.contains("at most 40"));
    }

    #[tokio::test]
    async fn unpicked_files_are_not_offered_again_until_they_change() {
        let f = fixture();
        let project = Path::new(&f.project);
        for i in 0..45 {
            write(
                project,
                &format!("docs/note{i:02}.md"),
                &format!("note {i}\n"),
            );
        }
        f.service.on_project_open(&f.project).await;
        finish(
            &f,
            "```json\n{\"picked\":[\"docs/note01.md\",\"docs/note02.md\"]}\n```",
        )
        .await;
        assert_eq!(titles(&f), ["Context scout: pick", "Context scout: read"]);
        let read = f.jobs.submitted.borrow()[1].prompt.clone();
        assert!(read.contains("docs/note01.md") && !read.contains("docs/note03.md"));
        finish(
            &f,
            &read_output(&[("docs/note01.md", true), ("docs/note02.md", true)]),
        )
        .await;
        assert!(!f.service.scanning(&f.project));
        assert!(f.entry("acme/notes", "about-docs-note01-md").exists());
        f.service.on_project_open(&f.project).await;
        assert_eq!(f.jobs.submitted.borrow().len(), 2);
        write(project, "docs/note30.md", "changed\n");
        f.service.on_project_open(&f.project).await;
        assert_eq!(f.jobs.submitted.borrow().len(), 3);
        let again = f.jobs.submitted.borrow()[2].prompt.clone();
        assert!(again.contains("docs/note30.md") && !again.contains("docs/note29.md"));
    }

    #[tokio::test]
    async fn scout_output_unreadable_marks_nothing_seen() {
        let f = fixture();
        write(Path::new(&f.project), "README.md", "# Shop\n");
        f.service.on_project_open(&f.project).await;
        finish(&f, "I read it, all good.").await;
        assert!(!f.service.scanning(&f.project));
        assert_eq!(
            f.service
                .project_status(&f.project)
                .await
                .expect("status")
                .entries,
            0
        );
        f.service.on_project_open(&f.project).await;
        assert_eq!(f.jobs.submitted.borrow().len(), 2);
    }

    #[tokio::test]
    async fn a_useful_false_file_loses_its_entry() {
        let f = fixture();
        let project = Path::new(&f.project);
        write(project, "README.md", "# Shop\n");
        f.service.on_project_open(&f.project).await;
        finish(&f, &read_output(&[("README.md", true)])).await;
        let entry = f.entry("acme/notes", "about-readme-md");
        assert!(entry.exists());
        assert!(f.entry("acme/notes", "layout-src").exists());
        let text = fs::read_to_string(&entry).expect("entry");
        assert!(
            text.contains("path: README.md") && text.contains("source: scout"),
            "{text}"
        );
        write(project, "README.md", "# Shop, now empty\n");
        f.service.on_project_open(&f.project).await;
        finish(&f, &read_output(&[("README.md", false)])).await;
        assert!(!entry.exists());
    }

    #[tokio::test]
    async fn auto_scan_off_submits_nothing_on_open_but_rescan_does() {
        let f = fixture();
        write(Path::new(&f.project), "README.md", "# Shop\n");
        f.service
            .set_project(
                &f.project,
                ProjectContextSettings {
                    auto_scan: false,
                    ..Default::default()
                },
            )
            .await
            .expect("set");
        f.service.on_project_open(&f.project).await;
        assert!(f.jobs.submitted.borrow().is_empty());
        f.service.rescan(&f.project).await;
        assert_eq!(titles(&f), ["Context scout: read"]);
    }
}
