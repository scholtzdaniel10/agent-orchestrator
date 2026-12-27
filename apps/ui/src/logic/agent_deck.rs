//! The Lead's agents in the middle of the window: which are open panes and which are folded into
//! the strip below them.

use legate_core::{ChangeSet, ChecksState, JobRecord, JobStatus, ProviderId};
use serde::{Deserialize, Serialize};

use super::agent_tabs::{agent_status_label, agent_tab_label};
use super::job_steps::{EditSummary, edited_files_summary};

/// The most panes one layout holds (6 grid). A bigger batch folds each agent as it finishes, so
/// the ones still waiting get a pane.
const MOST_PANES: usize = 6;

const SEAT: &str = "agent:";

/// An agent's id in the pane slots, which it shares with the terminals.
pub fn seat_of(job: &str) -> String {
    format!("{SEAT}{job}")
}

pub fn job_in(seat: &str) -> Option<&str> {
    seat.strip_prefix(SEAT)
}

/// What the person folded or cleared, saved per project.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DeckMemory {
    #[serde(default)]
    pub folded: Vec<String>,
    #[serde(default)]
    pub cleared: Vec<String>,
}

/// What a tab or strip shows. It leaves out the job's log, so new output redraws only the pane
/// that prints it.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentCard {
    pub id: String,
    pub title: String,
    pub provider: Option<ProviderId>,
    pub status: JobStatus,
    pub label: &'static str,
    pub change: Option<String>,
    pub edits: Option<EditSummary>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Deck {
    pub panes: Vec<AgentCard>,
    pub strips: Vec<AgentCard>,
}

pub fn is_live(status: JobStatus) -> bool {
    matches!(status, JobStatus::Queued | JobStatus::Running)
}

/// `chat` holds the open chat's message ids: finished agents of other chats stay out of the way.
/// A finished agent keeps its pane until the rest of its batch is done, then they fold together.
pub fn deck(jobs: &[JobRecord], chat: &[String], memory: &DeckMemory) -> Deck {
    let mut out = Deck::default();
    for job in jobs {
        let (Some(_), Some(message)) = (&job.title, &job.lead_message) else {
            continue;
        };
        let live = is_live(job.status);
        if !live && (memory.cleared.contains(&job.id) || !chat.contains(message)) {
            continue;
        }
        let batch = || {
            jobs.iter()
                .filter(|other| other.lead_message.as_ref() == Some(message))
        };
        let open =
            live || (batch().any(|other| is_live(other.status)) && batch().count() <= MOST_PANES);
        let card = AgentCard {
            id: job.id.clone(),
            title: agent_tab_label(job),
            provider: job.provider,
            status: job.status,
            label: agent_status_label(job),
            change: job.change.clone(),
            edits: if live {
                None
            } else {
                edited_files_summary(job)
            },
        };
        if open && !memory.folded.contains(&job.id) {
            out.panes.push(card);
        } else {
            out.strips.push(card);
        }
    }
    out
}

/// What the project's checks say about a change, and whether that is bad news.
pub fn checks_word(change: &ChangeSet) -> Option<(String, bool)> {
    let proof = change.proof.as_ref()?;
    match proof.checks_state {
        ChecksState::Running => Some(("checking".into(), false)),
        ChecksState::Done if !proof.checks.is_empty() => {
            let failed = proof.checks.iter().filter(|check| !check.passed()).count();
            Some(if failed == 0 {
                ("checks passed".into(), false)
            } else {
                (
                    format!("{failed} of {} checks failed", proof.checks.len()),
                    true,
                )
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{Deck, DeckMemory, deck, job_in, seat_of};
    use crate::logic::agent_tabs::test_job;
    use legate_core::{JobRecord, JobStatus};

    fn agent(id: &str, message: &str, status: JobStatus) -> JobRecord {
        let mut job = test_job(id);
        job.title = Some(id.into());
        job.lead_message = Some(message.into());
        job.status = status;
        job
    }

    fn ids(deck: &Deck) -> (Vec<&str>, Vec<&str>) {
        (
            deck.panes.iter().map(|card| card.id.as_str()).collect(),
            deck.strips.iter().map(|card| card.id.as_str()).collect(),
        )
    }

    #[test]
    fn a_batch_folds_together_once_its_last_agent_is_done() {
        let chat = ["m1".to_string()];
        let none = DeckMemory::default();
        let mut jobs = vec![
            agent("a", "m1", JobStatus::Done),
            agent("b", "m1", JobStatus::Running),
            test_job("typed-by-the-person"),
        ];
        assert_eq!(ids(&deck(&jobs, &chat, &none)), (vec!["a", "b"], vec![]));
        jobs[1].status = JobStatus::Failed;
        assert_eq!(ids(&deck(&jobs, &chat, &none)), (vec![], vec!["a", "b"]));
    }

    #[test]
    fn a_batch_bigger_than_the_grid_frees_panes_as_agents_finish() {
        let chat = ["m1".to_string()];
        let mut jobs: Vec<JobRecord> = (0..7)
            .map(|n| agent(&format!("j{n}"), "m1", JobStatus::Queued))
            .collect();
        jobs[0].status = JobStatus::Done;
        let deck = deck(&jobs, &chat, &DeckMemory::default());
        assert_eq!(deck.panes.len(), 6);
        assert_eq!(deck.strips[0].id, "j0");
    }

    #[test]
    fn the_person_can_fold_a_working_agent_and_clear_a_finished_one() {
        let chat = ["m1".to_string()];
        let memory = DeckMemory {
            folded: vec!["a".into()],
            cleared: vec!["a".into(), "b".into()],
        };
        let jobs = [
            agent("a", "m1", JobStatus::Running),
            agent("b", "m1", JobStatus::Done),
            agent("old", "m0", JobStatus::Done),
            agent("elsewhere", "m0", JobStatus::Running),
        ];
        // Clearing never hides an agent that still works, whichever chat started it.
        assert_eq!(
            ids(&deck(&jobs, &chat, &memory)),
            (vec!["elsewhere"], vec!["a"])
        );
    }

    #[test]
    fn a_seat_names_its_job_and_a_terminal_id_does_not() {
        assert_eq!(job_in(&seat_of("j1")), Some("j1"));
        assert_eq!(job_in("term-1"), None);
    }
}
