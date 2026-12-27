//! Agent tabs in the middle of the window. Port of `agent-tabs.ts`.

use legate_core::{JobRecord, JobStatus, ProviderId, StepTool, plan_of};

/// A worker's name, with the plan it spends when that is another one: Grok runs on Cursor's.
pub fn worker_name(id: ProviderId) -> String {
    let plan = plan_of(id);
    if plan == id {
        id.as_str().into()
    } else {
        format!("{} on the {} plan", id.as_str(), plan.as_str())
    }
}

pub fn step_word(tool: StepTool) -> &'static str {
    match tool {
        StepTool::Say => "SAY",
        StepTool::Think => "THINK",
        StepTool::Read => "READ",
        StepTool::Edit => "EDIT",
        StepTool::Shell => "RUN",
        StepTool::Search => "SEARCH",
        StepTool::Web => "WEB",
        StepTool::Mcp => "MCP",
        StepTool::Other => "TOOL",
    }
}

pub fn agent_status_label(job: &JobRecord) -> &'static str {
    match job.status {
        JobStatus::Queued => "waiting",
        JobStatus::Running => "working",
        JobStatus::Failed if job.error.as_deref() == Some("stopped") => "stopped",
        JobStatus::Failed => "failed",
        JobStatus::Done => "done",
    }
}

/// A status as the CSS classes spell it.
pub fn status_name(status: JobStatus) -> &'static str {
    match status {
        JobStatus::Queued => "queued",
        JobStatus::Running => "running",
        JobStatus::Done => "done",
        JobStatus::Failed => "failed",
    }
}

pub fn agent_tab_label(job: &JobRecord) -> String {
    job.title
        .clone()
        .unwrap_or_else(|| job.prompt.chars().take(40).collect())
}

/// A running job for tests.
#[cfg(test)]
pub(crate) fn test_job(id: &str) -> JobRecord {
    JobRecord {
        id: id.into(),
        job_type: legate_core::JobType::Refactor,
        prompt: "Move the queue into its own module and keep the tests green".into(),
        provider: Some(legate_core::ProviderId::Grok),
        status: JobStatus::Running,
        output: String::new(),
        failed_over: Vec::new(),
        steps: None,
        steps_dropped: None,
        model: None,
        reason: None,
        edit: None,
        access: None,
        change: None,
        group: None,
        lead_message: None,
        routine: None,
        title: None,
        session_id: None,
        goal: None,
        base: None,
        error: None,
        owner_id: None,
        heartbeat_at: None,
        cancel_requested: None,
        extra: std::collections::BTreeMap::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::{agent_status_label, agent_tab_label, step_word, test_job as job};
    use legate_core::{JobStatus, StepTool};

    #[test]
    fn labels_status_words_and_step_words() {
        let mut titled = job("x");
        titled.title = Some("Queue".into());
        assert_eq!(agent_tab_label(&titled), "Queue");
        assert_eq!(
            agent_tab_label(&job("x")),
            "Move the queue into its own module and k"
        );
        let mut queued = job("x");
        queued.status = JobStatus::Queued;
        assert_eq!(agent_status_label(&queued), "waiting");
        assert_eq!(agent_status_label(&job("x")), "working");
        let mut done = job("x");
        done.status = JobStatus::Done;
        assert_eq!(agent_status_label(&done), "done");
        let mut stopped = job("x");
        stopped.status = JobStatus::Failed;
        stopped.error = Some("stopped".into());
        assert_eq!(agent_status_label(&stopped), "stopped");
        let mut failed = job("x");
        failed.status = JobStatus::Failed;
        failed.error = Some("boom".into());
        assert_eq!(agent_status_label(&failed), "failed");
        assert_eq!(step_word(StepTool::Shell), "RUN");
        assert_eq!(step_word(StepTool::Read), "READ");
    }
}
