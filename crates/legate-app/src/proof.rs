//! Builds a change's [`Proof`]: the test guard read from its diff, then the project's checks
//! run by Legate in the change's worktree. The agent's own claims are never used.

use std::path::Path;
use std::time::Instant;

use legate_core::{ChecksState, Proof, ProofCheck, suggest_checks, test_guard};
use legate_git::Worktrees;
use legate_lead::run_goal_check;
use legate_router::system_now_ms;
use legate_store::Store;

use crate::session::ChangePush;

/// How much of a check's output a proof keeps: test runners print their summary last.
const TAIL_MAX: usize = 4_000;

/// A proof being built for one change.
pub(crate) struct Proving {
    /// Asked for again while running: build once more after, with this job's request.
    again: Option<Again>,
    abort: tokio::task::AbortHandle,
}

struct Again {
    job_id: Option<String>,
    request: Option<String>,
}

/// The checks to run for a project: the ones the person set, or ones suggested from its files.
pub(crate) fn checks_for(store: &Store, project: &str) -> Vec<String> {
    match store.get_project_checks(project) {
        Ok(Some(checks)) => checks,
        _ => suggested_checks(project),
    }
}

/// Checks suggested from the files at the project root.
pub(crate) fn suggested_checks(project: &str) -> Vec<String> {
    let root = Path::new(project);
    suggest_checks(|name| std::fs::read_to_string(root.join(name)).ok())
}

/// The stored proof for a change, if it parses.
pub(crate) fn stored_proof(store: &Store, change_id: &str) -> Option<Proof> {
    let text = store.get_proof(change_id).ok().flatten()?;
    serde_json::from_str(&text).ok()
}

fn save(store: &Store, project: &str, proof: &Proof) {
    if let Ok(text) = serde_json::to_string(proof) {
        let _ = store.save_proof(&proof.change_id, project, proof.built_at, &text);
    }
}

fn tail(text: &str) -> String {
    let text = text.trim_end();
    if text.len() <= TAIL_MAX {
        return text.to_string();
    }
    let mut start = text.len() - TAIL_MAX;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    format!("…{}", &text[start..])
}

impl ChangePush {
    /// Build the proof for `change_id` in the background. A request while one is running
    /// runs once more after it, so the proof always ends on the newest worktree.
    pub(crate) fn prove(&self, change_id: String, job_id: Option<String>, request: Option<String>) {
        if let Some(running) = self.proving.borrow_mut().get_mut(&change_id) {
            running.again = Some(Again { job_id, request });
            return;
        }
        let this = self.clone();
        let project = self.project.borrow().clone();
        let id = change_id.clone();
        // Registered before the task can run: `spawn_local` only queues it.
        let task = tokio::task::spawn_local(async move {
            let mut next = Again { job_id, request };
            loop {
                this.prove_once(&project, &id, next.job_id, next.request)
                    .await;
                let mut proving = this.proving.borrow_mut();
                match proving
                    .get_mut(&id)
                    .and_then(|running| running.again.take())
                {
                    Some(again) => next = again,
                    None => {
                        proving.remove(&id);
                        break;
                    }
                }
            }
        });
        self.proving.borrow_mut().insert(
            change_id,
            Proving {
                again: None,
                abort: task.abort_handle(),
            },
        );
    }

    /// Stop building a change's proof, killing any check it is running. Merge and Discard
    /// call this before the worktree goes away.
    pub(crate) fn stop_proving(&self, change_id: &str) {
        if let Some(running) = self.proving.borrow_mut().remove(change_id) {
            running.abort.abort();
        }
    }

    async fn prove_once(
        &self,
        project: &str,
        change_id: &str,
        job_id: Option<String>,
        request: Option<String>,
    ) {
        let trees = Worktrees::new(&self.root);
        let Ok(folder) = trees.folder(change_id) else {
            return;
        };
        let Ok(diff) = trees.diff(Path::new(project), change_id).await else {
            return;
        };
        let earlier = stored_proof(&self.store, change_id);
        let request = request
            .or_else(|| earlier.as_ref().map(|proof| proof.request.clone()))
            .unwrap_or_default();
        let job_id = job_id.or_else(|| earlier.and_then(|proof| proof.job_id));
        let listed = trees.list(Path::new(project)).await;
        let stats = listed.iter().find(|change| change.id == change_id);
        let checks = checks_for(&self.store, project);
        let mut proof = Proof {
            change_id: change_id.to_string(),
            job_id,
            guard: test_guard(&diff, &request),
            request,
            built_at: system_now_ms(),
            files: stats.map_or(0, |change| change.files.len()),
            insertions: stats.map_or(0, |change| change.insertions),
            deletions: stats.map_or(0, |change| change.deletions),
            checks_state: if checks.is_empty() {
                ChecksState::None
            } else {
                ChecksState::Running
            },
            checks: Vec::new(),
        };
        save(&self.store, project, &proof);
        self.spawn();
        if checks.is_empty() {
            return;
        }
        let folder = folder.to_string_lossy().into_owned();
        for command in checks {
            let started = Instant::now();
            let out = run_goal_check(&command, &folder).await;
            let timed_out = out.code.is_none() && out.output.ends_with("stopped after 20 minutes");
            proof.checks.push(ProofCheck {
                command,
                code: out.code,
                duration_ms: i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX),
                output_tail: tail(&out.output),
                timed_out,
            });
            save(&self.store, project, &proof);
            self.spawn();
        }
        proof.checks_state = ChecksState::Done;
        save(&self.store, project, &proof);
        self.spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_keeps_the_end_on_a_char_boundary() {
        assert_eq!(tail("short\n"), "short");
        let long = format!("{}é{}", "a".repeat(TAIL_MAX), "end");
        let kept = tail(&long);
        assert!(kept.starts_with('…'));
        assert!(kept.ends_with("end"));
        assert!(kept.len() <= TAIL_MAX + '…'.len_utf8() + 1);
    }

    #[test]
    fn suggested_checks_read_the_project_root() {
        let dir = std::env::temp_dir().join(format!("legate-proof-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("go.mod"), "module x").unwrap();
        assert_eq!(
            suggested_checks(&dir.to_string_lossy()),
            vec!["go test ./..."]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
