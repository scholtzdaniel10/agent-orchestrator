//! Finds the proof studies of a project, in `rattlr/results/`.

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use legate_core::studies::{LiveRun, Study, study_runs};

/// A run's folder changes at least once per round, and a round takes at most 30 minutes plus judging.
const LIVE_FOR: Duration = Duration::from_secs(45 * 60);

/// Newest first, by folder name for studies that changed at the same time.
pub fn find(project: &Path) -> Vec<Study> {
    let Ok(folders) = fs::read_dir(project.join("rattlr").join("results")) else {
        return Vec::new();
    };
    let mut found: Vec<(SystemTime, Study)> = folders
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .map(|entry| {
            let folder = entry.path();
            let table = folder.join("results.csv");
            let runs = study_runs(&fs::read_to_string(&table).unwrap_or_default());
            let study = Study {
                name: entry.file_name().to_string_lossy().into_owned(),
                running: live(&folder, &runs),
                runs,
            };
            let changed = fs::metadata(&table).or_else(|_| entry.metadata());
            let changed = changed.and_then(|meta| meta.modified());
            (changed.unwrap_or(SystemTime::UNIX_EPOCH), study)
        })
        .filter(|(_, study)| !study.runs.is_empty() || !study.running.is_empty())
        .collect();
    found.sort_by(|a, b| (b.0, &b.1.name).cmp(&(a.0, &a.1.name)));
    found.into_iter().map(|(_, study)| study).collect()
}

/// `TASK/AGENT-REPEAT/try-N` folders without a row that changed a short while ago.
fn live(study: &Path, runs: &[legate_core::studies::StudyRun]) -> Vec<LiveRun> {
    let mut found = Vec::new();
    for task in folders(study) {
        for run in folders(&study.join(&task)) {
            let Some((agent, repeat)) = run.rsplit_once('-') else {
                continue;
            };
            let folder = study.join(&task).join(&run);
            let tried = runs
                .iter()
                .filter(|row| row.task == task && row.agent == agent && row.repeat == repeat)
                .count();
            let current = folder.join(format!("try-{}", tried + 1));
            let rounds = folders(&current);
            let newest = rounds
                .last()
                .map_or(current.clone(), |round| current.join(round));
            let fresh = fs::metadata(&newest)
                .and_then(|meta| meta.modified())
                .is_ok_and(|at| at.elapsed().unwrap_or_default() < LIVE_FOR);
            if fresh {
                found.push(LiveRun {
                    task: task.clone(),
                    agent: agent.to_string(),
                    repeat: repeat.to_string(),
                    round: rounds.len().max(1) as u32,
                });
            }
        }
    }
    found
}

fn folders(path: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[cfg(test)]
mod tests {
    use super::find;
    use std::fs;

    #[test]
    fn lists_results_and_runs_in_progress() {
        let project = tempfile::tempdir().unwrap();
        assert!(find(project.path()).is_empty());
        let study = project.path().join("rattlr/results/gate-a");
        for run in [
            "sort/claude-1/try-1/round-01",
            "sort/codex-1/try-1/round-01",
            "sort/codex-1/try-2/round-01",
            "sort/codex-1/try-2/round-02",
        ] {
            fs::create_dir_all(study.join(run)).unwrap();
        }
        fs::create_dir_all(project.path().join("rattlr/results/empty")).unwrap();
        fs::write(
            study.join("results.csv"),
            "task,agent,repeat,verdict\nsort,claude,1,pass\nsort,codex,1,invalid\n",
        )
        .unwrap();
        let found = find(project.path());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "gate-a");
        assert_eq!(found[0].runs.len(), 2);
        assert_eq!(found[0].running.len(), 1, "claude's run has its row");
        assert_eq!(found[0].running[0].agent, "codex");
        assert_eq!(found[0].running[0].round, 2);
    }

    #[test]
    fn a_half_written_row_does_not_mark_a_finished_run_as_live() {
        let project = tempfile::tempdir().unwrap();
        let study = project.path().join("rattlr/results/gate-a");
        fs::create_dir_all(study.join("sort/claude-1/try-1/round-01")).unwrap();
        fs::create_dir_all(study.join("sort/codex-1/try-1")).unwrap();
        fs::write(
            study.join("results.csv"),
            "task,agent,repeat,verdict\nsort,claude,1,pass\nsort,codex,1",
        )
        .unwrap();
        let found = find(project.path());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].runs.len(), 1);
        assert_eq!(found[0].runs[0].agent, "claude");
        assert_eq!(found[0].running.len(), 1);
        assert_eq!(found[0].running[0].agent, "codex");
        assert_eq!(found[0].running[0].round, 1);
    }
}
