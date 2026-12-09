//! Reviewing the worktrees one Lead plan left, together.

use legate_core::{Coupling, JobRecord, LeadMessage};

/// The worktrees `jobs` (one plan's) left that still wait for review, in job order.
pub fn plan_changes(jobs: &[JobRecord], waiting: &[String]) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for job in jobs {
        if let Some(change) = &job.change
            && waiting.contains(change)
            && !found.contains(change)
        {
            found.push(change.clone());
        }
    }
    found
}

/// The Lead's latest finished report on the plan in message `plan`: the briefing.
pub fn briefing<'a>(messages: &'a [LeadMessage], plan: &str) -> Option<&'a LeadMessage> {
    messages.iter().rev().find(|message| {
        message.report_for() == Some(plan)
            && !message.text.trim().is_empty()
            && message.text.trim() != "Working."
    })
}

/// The other worktrees that also change `path`.
pub fn also_changed_by(coupling: &Coupling, change: &str, path: &str) -> Vec<String> {
    coupling
        .shared
        .iter()
        .find(|file| file.path == path)
        .map(|file| {
            file.changes
                .iter()
                .filter(|id| id.as_str() != change)
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

/// Whether `path` in worktree `change` conflicts with another worktree.
pub fn conflicts_in(coupling: &Coupling, change: &str, path: &str) -> bool {
    coupling.conflicts.iter().any(|conflict| {
        (conflict.first == change || conflict.second == change)
            && conflict.files.iter().any(|file| file == path)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use legate_core::{Conflict, LeadRole, LeadStatus, SharedFile};

    fn job(id: &str, change: Option<&str>) -> JobRecord {
        let mut job: JobRecord = serde_json::from_value(serde_json::json!({
            "id": id, "type": "debugging", "prompt": "", "status": "done",
        }))
        .unwrap();
        job.change = change.map(str::to_string);
        job
    }

    fn report(id: &str, plan: &str, text: &str) -> LeadMessage {
        let mut message = LeadMessage {
            id: id.into(),
            role: LeadRole::Lead,
            text: text.into(),
            provider: None,
            model: None,
            status: LeadStatus::Done,
            kind: None,
            proposal: None,
            extra: Default::default(),
        };
        message
            .extra
            .insert(LeadMessage::REPORT_FOR.into(), plan.into());
        message
    }

    #[test]
    fn plan_changes_keeps_job_order_and_only_what_still_waits() {
        let jobs = [
            job("1", Some("b")),
            job("2", None),
            job("3", Some("a")),
            job("4", Some("b")),
            job("5", Some("merged")),
        ];
        let waiting = ["a".to_string(), "b".to_string()];
        assert_eq!(plan_changes(&jobs, &waiting), ["b", "a"]);
    }

    #[test]
    fn the_briefing_is_the_latest_real_report_on_that_plan() {
        let messages = [
            report("r1", "p1", "First look."),
            report("r2", "p2", "Other plan."),
            report("r3", "p1", "Final briefing."),
            report("r4", "p1", "Working."),
        ];
        assert_eq!(briefing(&messages, "p1").map(|m| m.id.as_str()), Some("r3"));
        assert_eq!(briefing(&messages, "p9"), None);
    }

    #[test]
    fn a_file_knows_who_else_changes_it_and_whether_it_conflicts() {
        let coupling = Coupling {
            shared: vec![SharedFile {
                path: "x.rs".into(),
                changes: vec!["a".into(), "b".into(), "c".into()],
            }],
            conflicts: vec![Conflict {
                first: "a".into(),
                second: "b".into(),
                files: vec!["x.rs".into()],
            }],
        };
        assert_eq!(also_changed_by(&coupling, "b", "x.rs"), ["a", "c"]);
        assert!(also_changed_by(&coupling, "a", "y.rs").is_empty());
        assert!(conflicts_in(&coupling, "b", "x.rs"));
        assert!(!conflicts_in(&coupling, "c", "x.rs"));
    }
}
