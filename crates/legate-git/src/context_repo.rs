//! A context repo clone: the files a scout may read, their git blob ids, and syncing the clone
//! with its remote.

use std::path::{Path, PathBuf};

use legate_core::context_scout::is_candidate;

use crate::cmd::{CmdOut, CmdRun, ProcessRun};
use crate::error::GitError;
use crate::github::stderr_tail;

/// Folder entries one walk of an extra folder looks at before it stops.
const WALK_MAX: usize = 20_000;
/// Paths per `git hash-object` call, to stay under the Windows command-line limit.
const HASH_CHUNK: usize = 100;
const SKIPPED: [&str; 3] = [".git", "node_modules", "target"];

pub struct ContextGit<R> {
    run: R,
}

impl ContextGit<ProcessRun> {
    /// Pushes and pulls reach the network, so commands get the long timeout.
    pub fn new() -> Self {
        Self::with(ProcessRun::command())
    }
}

impl Default for ContextGit<ProcessRun> {
    fn default() -> Self {
        Self::new()
    }
}

impl<R: CmdRun> ContextGit<R> {
    pub fn with(run: R) -> Self {
        Self { run }
    }

    async fn git(&self, cwd: &Path, args: &[&str]) -> CmdOut {
        self.run
            .run(
                "git".into(),
                args.iter().map(|arg| (*arg).to_string()).collect(),
                Some(cwd.to_path_buf()),
            )
            .await
    }

    async fn git_ok(&self, cwd: &Path, args: &[&str]) -> Result<String, GitError> {
        let out = self.git(cwd, args).await;
        if out.code != 0 {
            return Err(failure(&out));
        }
        Ok(out.stdout)
    }

    /// The project's `origin` URL, when it has one.
    pub async fn origin_url(&self, project: &Path) -> Option<String> {
        let out = self.git(project, &["remote", "get-url", "origin"]).await;
        let url = out.stdout.trim();
        (out.code == 0 && !url.is_empty()).then(|| url.to_string())
    }

    /// Scout candidates in the project, tracked or untracked but not ignored: relative path
    /// with `/`, and git blob id. Sorted by path.
    pub async fn project_files(&self, project: &Path) -> Vec<(String, String)> {
        let mut files: Vec<(String, String)> = Vec::new();
        let mut known = std::collections::HashSet::new();
        let tracked = self.git(project, &["ls-files", "-s", "-z"]).await;
        if tracked.code == 0 {
            for row in tracked.stdout.split('\0') {
                let Some((meta, path)) = row.split_once('\t') else {
                    continue;
                };
                let Some(hash) = meta.split(' ').nth(1) else {
                    continue;
                };
                if is_candidate(path) && known.insert(path.to_string()) {
                    files.push((path.to_string(), hash.to_string()));
                }
            }
        }
        let untracked = self
            .git(project, &["ls-files", "-o", "--exclude-standard", "-z"])
            .await;
        let new: Vec<String> = untracked
            .stdout
            .split('\0')
            .filter(|path| !path.is_empty() && is_candidate(path) && !known.contains(*path))
            .map(str::to_string)
            .collect();
        let hashes = self.hash_files(project, &new).await;
        files.extend(
            new.into_iter()
                .zip(hashes)
                .filter_map(|(path, hash)| Some((path, hash?))),
        );
        files.sort();
        files
    }

    /// Scout candidates in an extra folder: absolute path and git blob id. Skips `.git`,
    /// `node_modules` and `target`, and stops after [`WALK_MAX`] folder entries.
    pub async fn folder_files(&self, folder: &Path) -> Vec<(String, String)> {
        let root = folder.to_path_buf();
        let found = tokio::task::spawn_blocking(move || walk(&root))
            .await
            .unwrap_or_default();
        let hashes = self.hash_files(folder, &found).await;
        found
            .into_iter()
            .zip(hashes)
            .filter_map(|(rel, hash)| {
                let path = rel
                    .split('/')
                    .fold(folder.to_path_buf(), |path, part| path.join(part));
                Some((path.to_string_lossy().into_owned(), hash?))
            })
            .collect()
    }

    /// Blob ids for `paths` relative to `cwd`, in order. A chunk git cannot hash gives `None`s.
    async fn hash_files(&self, cwd: &Path, paths: &[String]) -> Vec<Option<String>> {
        let mut out = Vec::with_capacity(paths.len());
        for chunk in paths.chunks(HASH_CHUNK) {
            let mut args = vec!["hash-object".to_string(), "--".to_string()];
            args.extend(chunk.iter().cloned());
            let result = self
                .run
                .run("git".into(), args, Some(cwd.to_path_buf()))
                .await;
            let lines: Vec<&str> = result.stdout.lines().collect();
            if result.code != 0 || lines.len() != chunk.len() {
                out.extend(chunk.iter().map(|_| None));
                continue;
            }
            out.extend(lines.into_iter().map(|line| Some(line.trim().to_string())));
        }
        out
    }

    /// Rebase the clone onto its remote. A clone without an upstream yet has nothing to pull.
    /// A rebase that fails is aborted, so the clone is never left mid-rebase.
    pub async fn pull(&self, clone: &Path) -> Result<(), GitError> {
        let upstream = self
            .git(
                clone,
                &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
            )
            .await;
        if upstream.code != 0 {
            return Ok(());
        }
        let out = self.git(clone, &["pull", "--rebase", "--autostash"]).await;
        if out.code == 0 {
            return Ok(());
        }
        let _ = self.git(clone, &["rebase", "--abort"]).await;
        Err(failure(&out))
    }

    /// Commit everything in the clone when something changed, then push. A rejected push
    /// pulls once and pushes again.
    pub async fn save(&self, clone: &Path, message: &str) -> Result<(), GitError> {
        self.git_ok(clone, &["add", "-A"]).await?;
        let status = self.git_ok(clone, &["status", "--porcelain"]).await?;
        if !status.trim().is_empty() {
            self.git_ok(clone, &["commit", "-q", "-m", message]).await?;
        }
        if self
            .git(clone, &["rev-parse", "--verify", "-q", "HEAD"])
            .await
            .code
            != 0
        {
            return Ok(());
        }
        let push = ["push", "-u", "origin", "HEAD"];
        if self.git(clone, &push).await.code == 0 {
            return Ok(());
        }
        self.pull(clone).await?;
        self.git_ok(clone, &push).await.map(drop)
    }
}

fn failure(out: &CmdOut) -> GitError {
    let text = if out.stderr.trim().is_empty() {
        &out.stdout
    } else {
        &out.stderr
    };
    GitError::new(stderr_tail(text))
}

/// Candidate files under `root`, relative, with `/`, sorted.
fn walk(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![PathBuf::new()];
    let mut looked = 0;
    'walk: while let Some(rel) = stack.pop() {
        let Ok(items) = std::fs::read_dir(root.join(&rel)) else {
            continue;
        };
        for item in items.flatten() {
            looked += 1;
            if looked > WALK_MAX {
                break 'walk;
            }
            let Ok(kind) = item.file_type() else {
                continue;
            };
            let name = item.file_name().to_string_lossy().into_owned();
            let path = rel.join(&name);
            if kind.is_dir() {
                if !SKIPPED.contains(&name.as_str()) {
                    stack.push(path);
                }
            } else if kind.is_file() {
                let text = path.to_string_lossy().replace('\\', "/");
                if is_candidate(&text) {
                    out.push(text);
                }
            }
        }
    }
    out.sort();
    out
}
