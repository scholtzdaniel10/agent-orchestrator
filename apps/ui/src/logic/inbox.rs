//! What is waiting on the person: the Lead asking to use a tool or to start a plan, goals to
//! approve, screens an agent handed over, and worktrees with new output (the sidebar's
//! "Needs you").

use std::collections::HashMap;

use legate_core::{ApprovalStatus, LeadMessage, ProposalStatus, ScreenInfo, ScreenState};

/// Where to go to answer it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Lead,
    Goals,
    Screen(String),
    /// A worktree, or the project itself (`None`).
    Worktree(Option<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    /// Stays the same while it waits, so the time it started waiting can be kept.
    pub key: String,
    pub label: String,
    pub target: Target,
}

/// Everything waiting, in a steady order. `unread` holds the worktrees with new output and
/// their names.
pub fn waiting(
    messages: &[LeadMessage],
    goals: &[String],
    screens: &[ScreenInfo],
    unread: &[(Option<String>, String)],
) -> Vec<Waiting> {
    let mut items = Vec::new();
    for message in messages {
        for approval in message.approvals() {
            if approval.status == ApprovalStatus::Waiting {
                items.push(Waiting {
                    key: format!("approval:{}", approval.id),
                    label: format!("The Lead asks to use {}", approval.tool),
                    target: Target::Lead,
                });
            }
        }
        if message
            .proposal
            .as_ref()
            .is_some_and(|plan| plan.status == ProposalStatus::Waiting)
        {
            items.push(Waiting {
                key: format!("plan:{}", message.id),
                label: "The Lead's plan waits for you".into(),
                target: Target::Lead,
            });
        }
    }
    for id in goals {
        items.push(Waiting {
            key: format!("goal:{id}"),
            label: "A goal waits for your approval".into(),
            target: Target::Goals,
        });
    }
    for screen in screens {
        if screen.state == ScreenState::Closed {
            continue;
        }
        if let Some(why) = &screen.needs_person {
            items.push(Waiting {
                key: format!("screen:{}", screen.id),
                label: format!("{}: {why}", screen.title),
                target: Target::Screen(screen.id.clone()),
            });
        }
    }
    for (id, name) in unread {
        items.push(Waiting {
            key: format!("worktree:{}", id.as_deref().unwrap_or("")),
            label: format!("{name} has new output"),
            target: Target::Worktree(id.clone()),
        });
    }
    items
}

/// When each waiting thing started waiting, by key: keeps the times of those still waiting,
/// starts new ones at `now`, and forgets the rest.
pub fn stamp(since: &HashMap<String, i64>, keys: &[String], now: i64) -> HashMap<String, i64> {
    keys.iter()
        .map(|key| (key.clone(), since.get(key).copied().unwrap_or(now)))
        .collect()
}

/// The one that has waited longest; the first listed when several started together.
pub fn oldest<'a>(items: &'a [Waiting], since: &HashMap<String, i64>) -> Option<&'a Waiting> {
    items
        .iter()
        .min_by_key(|item| since.get(&item.key).copied().unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;
    use legate_core::{
        LeadApproval, LeadProposal, LeadRole, LeadStatus, ScreenDriver, ScreenKind, ScreenMode,
    };

    fn message(id: &str) -> LeadMessage {
        LeadMessage {
            id: id.into(),
            role: LeadRole::Lead,
            text: String::new(),
            provider: None,
            model: None,
            status: LeadStatus::Done,
            kind: None,
            proposal: None,
            extra: Default::default(),
        }
    }

    fn approval(id: &str, status: ApprovalStatus) -> LeadApproval {
        LeadApproval {
            id: id.into(),
            tool: "Bash".into(),
            detail: "ls".into(),
            status,
        }
    }

    fn plan(status: ProposalStatus) -> LeadProposal {
        LeadProposal {
            summary: "Two jobs".into(),
            jobs: Vec::new(),
            status,
            job_ids: None,
        }
    }

    fn screen(id: &str, state: ScreenState, needs: Option<&str>) -> ScreenInfo {
        let mut screen: ScreenInfo = serde_json::from_value(serde_json::json!({
            "id": id,
            "title": "Browser",
            "kind": ScreenKind::Browser,
            "mode": ScreenMode::Background,
            "state": state,
            "driver": ScreenDriver::Agent,
            "width": 1280,
            "height": 800,
            "openedAt": 0,
        }))
        .expect("screen");
        screen.needs_person = needs.map(str::to_string);
        screen
    }

    #[test]
    fn collects_only_what_still_waits_on_the_person() {
        let mut asking = message("m1");
        asking.set_approvals(&[
            approval("a1", ApprovalStatus::Waiting),
            approval("a2", ApprovalStatus::Allowed),
        ]);
        let mut planned = message("m2");
        planned.proposal = Some(plan(ProposalStatus::Waiting));
        let mut started = message("m3");
        started.proposal = Some(plan(ProposalStatus::Running));
        let screens = [
            screen("s1", ScreenState::Ready, Some("Sign in")),
            screen("s2", ScreenState::Closed, Some("Sign in")),
            screen("s3", ScreenState::Ready, None),
        ];
        let unread = [(Some("w1".to_string()), "fix-login".to_string())];

        let items = waiting(
            &[asking, planned, started],
            &["g1".to_string()],
            &screens,
            &unread,
        );

        let keys: Vec<&str> = items.iter().map(|item| item.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "approval:a1",
                "plan:m2",
                "goal:g1",
                "screen:s1",
                "worktree:w1"
            ]
        );
        assert_eq!(items[0].label, "The Lead asks to use Bash");
        assert_eq!(items[3].label, "Browser: Sign in");
        assert_eq!(items[3].target, Target::Screen("s1".into()));
        assert_eq!(items[4].label, "fix-login has new output");
        assert_eq!(items[4].target, Target::Worktree(Some("w1".into())));
    }

    #[test]
    fn the_project_itself_can_wait_too() {
        let items = waiting(&[], &[], &[], &[(None, "main".to_string())]);
        assert_eq!(items[0].key, "worktree:");
        assert_eq!(items[0].target, Target::Worktree(None));
    }

    #[test]
    fn stamping_keeps_old_times_starts_new_ones_and_forgets_answered_ones() {
        let keys = ["goal:g1".to_string(), "goal:g2".to_string()];
        let since = HashMap::from([("goal:g1".to_string(), 10), ("goal:gone".to_string(), 5)]);

        let next = stamp(&since, &keys, 99);

        assert_eq!(
            next,
            HashMap::from([("goal:g1".to_string(), 10), ("goal:g2".to_string(), 99)])
        );
    }

    #[test]
    fn oldest_is_the_one_waiting_longest_then_the_first_listed() {
        let items = waiting(&[], &["g1".into(), "g2".into(), "g3".into()], &[], &[]);
        let since = HashMap::from([
            ("goal:g1".to_string(), 50),
            ("goal:g2".to_string(), 20),
            ("goal:g3".to_string(), 20),
        ]);
        assert_eq!(
            oldest(&items, &since).map(|item| item.key.as_str()),
            Some("goal:g2")
        );
        assert_eq!(
            oldest(&items, &HashMap::new()).map(|item| item.key.as_str()),
            Some("goal:g1")
        );
        assert_eq!(oldest(&[], &since), None);
    }
}
