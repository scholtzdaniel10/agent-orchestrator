//! A second opinion on a change from a plan of another vendor than the one that wrote it.
//!
//! Picking the reviewer, the prompt it gets and reading its verdict are pure, so they are
//! tested here and shared with the UI.

use crate::api::PlanStatus;
use crate::proof::{ChecksState, Proof, guard_line};
use crate::types::{ProviderId, needs_usage_credits, plan_of};

/// How much of the diff a review prompt carries. Larger changes are cut, and the reviewer is
/// told so and can read the rest from the worktree.
pub const REVIEW_DIFF_MAX: usize = 60_000;

/// The line a reviewer ends with when it found nothing to fix.
pub const VERDICT_LGTM: &str = "VERDICT: LGTM";
/// The line a reviewer ends with when it found problems.
pub const VERDICT_ISSUES: &str = "VERDICT: ISSUES";

/// Vendors that bill separately. Cursor and Grok share Cursor's plan, so a Grok review of a
/// Cursor change is the same vendor.
pub fn same_vendor(a: ProviderId, b: ProviderId) -> bool {
    plan_of(a) == plan_of(b)
}

/// The plan to ask for a second opinion: available, not resting, from another vendor than
/// the writer, and never one that would spend paid usage credits. A plan whose allowance is
/// about to reset unused goes first; then the order of the `review` rule; then the one with
/// more left.
pub fn pick_reviewer(
    writer: Option<ProviderId>,
    plans: &[PlanStatus],
    order: &[ProviderId],
    now: i64,
) -> Option<ProviderId> {
    let rank = |id: ProviderId| order.iter().position(|p| *p == id).unwrap_or(order.len());
    plans
        .iter()
        .filter(|plan| plan.available)
        .filter(|plan| plan.resting_until.is_none_or(|until| until <= now))
        .filter(|plan| writer.is_none_or(|writer| !same_vendor(writer, plan.id)))
        .filter(|plan| !needs_usage_credits(plan.id, plan.model.as_deref()))
        .min_by(|a, b| {
            b.at_risk
                .cmp(&a.at_risk)
                .then(rank(a.id).cmp(&rank(b.id)))
                .then(a.used.total_cmp(&b.used))
        })
        .map(|plan| plan.id)
}

/// The prompt for a read-only review job.
pub fn review_prompt(proof: &Proof, diff: &str, folder: &str) -> String {
    let mut out = String::new();
    out.push_str(
        "You are reviewing a change another coding agent made. Do not edit any files.\n\n",
    );
    if !folder.is_empty() {
        out.push_str(&format!(
            "The changed project is at `{folder}`. Read files there, not in the main checkout.\n\n"
        ));
    }
    out.push_str("## What the person asked for\n\n");
    out.push_str(proof.request.trim());
    out.push_str("\n\n## What Legate found\n\n");
    match proof.checks_state {
        ChecksState::Done if proof.checks.is_empty() => out.push_str("- No checks ran.\n"),
        ChecksState::Done => {
            for check in &proof.checks {
                let how = if check.passed() { "passed" } else { "FAILED" };
                out.push_str(&format!("- `{}` {how}\n", check.command));
            }
        }
        ChecksState::None => out.push_str("- The project has no checks set.\n"),
        ChecksState::Running | ChecksState::Stopped => {
            out.push_str("- The checks have not finished.\n");
        }
    }
    out.push_str(&format!("- Tests: {}\n", guard_line(&proof.guard)));
    out.push_str("\n## The change (unified diff against its base)\n\n```diff\n");
    let (shown, cut) = cut_diff(diff);
    out.push_str(shown);
    if !shown.ends_with('\n') {
        out.push('\n');
    }
    out.push_str("```\n");
    if cut {
        out.push_str(
            "\nThe diff was cut to fit. Read the changed files for the rest before judging.\n",
        );
    }
    out.push_str(concat!(
        "\n## Your answer\n\n",
        "Report problems in this change: bugs, missed cases, and tests that do not test the ",
        "change. Name the file and line for each. Skip style nits. Keep it short.\n\n",
        "End with exactly one line: `VERDICT: LGTM` if there is nothing to fix, or ",
        "`VERDICT: ISSUES` if there is.\n"
    ));
    out
}

fn cut_diff(diff: &str) -> (&str, bool) {
    if diff.len() <= REVIEW_DIFF_MAX {
        return (diff, false);
    }
    let mut end = REVIEW_DIFF_MAX;
    while !diff.is_char_boundary(end) {
        end -= 1;
    }
    // End on a whole line.
    let end = diff[..end].rfind('\n').map_or(end, |at| at + 1);
    (&diff[..end], true)
}

/// Read a reviewer's answer: whether it found nothing to fix, and the report without the
/// verdict line. With no verdict line, an answer is LGTM only when it is just "LGTM".
pub fn read_verdict(answer: &str) -> (bool, String) {
    let lines: Vec<&str> = answer.trim().lines().collect();
    let verdict_at = lines.iter().rposition(|line| {
        let line = line.trim().trim_matches('`').trim_matches('*').trim();
        line.eq_ignore_ascii_case(VERDICT_LGTM) || line.eq_ignore_ascii_case(VERDICT_ISSUES)
    });
    match verdict_at {
        Some(at) => {
            let line = lines[at].trim().trim_matches('`').trim_matches('*').trim();
            let lgtm = line.eq_ignore_ascii_case(VERDICT_LGTM);
            let mut rest = lines.clone();
            rest.remove(at);
            (lgtm, rest.join("\n").trim().to_string())
        }
        None => {
            let text = answer.trim();
            let bare = text
                .trim_end_matches(['.', '!'])
                .eq_ignore_ascii_case("lgtm");
            (bare, text.to_string())
        }
    }
}

/// A 64-bit FNV-1a hash, stable across builds, to tell whether a diff changed.
pub fn diff_hash(diff: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in diff.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proof::{ProofCheck, TestGuard};

    fn plan(id: ProviderId) -> PlanStatus {
        PlanStatus {
            id,
            available: true,
            problem: None,
            used: 0.5,
            resting_until: None,
            resets_at: None,
            at_risk: false,
            busy: false,
            running: 0,
            queued: 0,
            model: None,
            windows: Vec::new(),
            usage_at: None,
            version: None,
            version_status: crate::types::VersionStatus::Tested,
            tested_version: String::new(),
        }
    }

    const ORDER: [ProviderId; 5] = [
        ProviderId::Claude,
        ProviderId::Codex,
        ProviderId::Cursor,
        ProviderId::Grok,
        ProviderId::Local,
    ];

    #[test]
    fn the_reviewer_is_never_the_writers_vendor() {
        let plans = [
            plan(ProviderId::Cursor),
            plan(ProviderId::Grok),
            plan(ProviderId::Claude),
        ];
        assert_eq!(
            pick_reviewer(Some(ProviderId::Grok), &plans, &ORDER, 0),
            Some(ProviderId::Claude)
        );
        assert_eq!(
            pick_reviewer(Some(ProviderId::Claude), &plans, &ORDER, 0),
            Some(ProviderId::Cursor)
        );
        let only_cursor = [plan(ProviderId::Cursor), plan(ProviderId::Grok)];
        assert_eq!(
            pick_reviewer(Some(ProviderId::Grok), &only_cursor, &ORDER, 0),
            None
        );
    }

    #[test]
    fn unavailable_resting_and_credit_plans_are_skipped() {
        let mut gone = plan(ProviderId::Claude);
        gone.available = false;
        let mut resting = plan(ProviderId::Codex);
        resting.resting_until = Some(10);
        let local = plan(ProviderId::Local);
        assert_eq!(
            pick_reviewer(
                Some(ProviderId::Cursor),
                &[gone, resting.clone(), local],
                &ORDER,
                5
            ),
            Some(ProviderId::Local)
        );
        // Rest over: Codex is back.
        assert_eq!(
            pick_reviewer(Some(ProviderId::Cursor), &[resting], &ORDER, 10),
            Some(ProviderId::Codex)
        );
        let mut fable = plan(ProviderId::Claude);
        fable.model = Some("claude-fable-5-2".into());
        assert_eq!(
            pick_reviewer(Some(ProviderId::Cursor), &[fable], &ORDER, 0),
            None
        );
    }

    #[test]
    fn spare_allowance_goes_first_then_rule_order_then_headroom() {
        let claude = plan(ProviderId::Claude);
        let mut codex = plan(ProviderId::Codex);
        assert_eq!(
            pick_reviewer(
                Some(ProviderId::Grok),
                &[codex.clone(), claude.clone()],
                &ORDER,
                0
            ),
            Some(ProviderId::Claude)
        );
        codex.at_risk = true;
        assert_eq!(
            pick_reviewer(Some(ProviderId::Grok), &[claude.clone(), codex], &ORDER, 0),
            Some(ProviderId::Codex)
        );
        let mut local = plan(ProviderId::Local);
        local.used = 0.1;
        let mut claude_full = claude;
        claude_full.used = 0.9;
        // Rule order wins over headroom.
        assert_eq!(
            pick_reviewer(Some(ProviderId::Grok), &[local, claude_full], &ORDER, 0),
            Some(ProviderId::Claude)
        );
    }

    fn proof() -> Proof {
        Proof {
            change_id: "a1b2c3d4".into(),
            job_id: None,
            request: "Add a --name flag".into(),
            built_at: 0,
            files: 1,
            insertions: 3,
            deletions: 1,
            checks_state: ChecksState::Done,
            checks: vec![ProofCheck {
                command: "cargo test".into(),
                code: Some(101),
                duration_ms: 1,
                output_tail: String::new(),
                timed_out: false,
            }],
            guard: TestGuard::default(),
            big_files: Vec::new(),
            writer: Some(ProviderId::Grok),
            diff_hash: 7,
            review: None,
        }
    }

    #[test]
    fn the_prompt_carries_request_checks_and_diff_and_asks_for_a_verdict() {
        let prompt = review_prompt(&proof(), "diff --git a/x b/x\n+new\n", "/wt/a1b2c3d4");
        assert!(prompt.contains("Add a --name flag"));
        assert!(prompt.contains("`cargo test` FAILED"));
        assert!(prompt.contains("+new\n```"));
        assert!(prompt.contains("Do not edit any files."));
        assert!(prompt.contains("`/wt/a1b2c3d4`"));
        assert!(prompt.contains("VERDICT: LGTM"));
        assert!(!prompt.contains("was cut to fit"));
    }

    #[test]
    fn a_big_diff_is_cut_on_a_line() {
        let line = "+é".repeat(40) + "\n";
        let diff = line.repeat(REVIEW_DIFF_MAX / line.len() + 10);
        let prompt = review_prompt(&proof(), &diff, "");
        assert!(prompt.contains("was cut to fit"));
        assert!(prompt.len() < REVIEW_DIFF_MAX + 2_000);
        assert!(prompt.contains(&format!("{line}```")));
    }

    #[test]
    fn verdicts_are_read_from_the_last_verdict_line() {
        assert_eq!(
            read_verdict("Looks fine.\n\nVERDICT: LGTM"),
            (true, "Looks fine.".into())
        );
        assert_eq!(
            read_verdict("- src/a.rs:3 misses None\n`VERDICT: ISSUES`\n"),
            (false, "- src/a.rs:3 misses None".into())
        );
        assert_eq!(read_verdict("**verdict: lgtm**"), (true, String::new()));
        assert_eq!(read_verdict("LGTM."), (true, "LGTM.".into()));
        // No verdict line and not a bare LGTM: treat as issues, keep the text.
        assert_eq!(
            read_verdict("LGTM except the off-by-one"),
            (false, "LGTM except the off-by-one".into())
        );
    }

    #[test]
    fn the_diff_hash_is_stable_and_changes_with_the_diff() {
        assert_eq!(diff_hash(""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(diff_hash("abc"), diff_hash("abc"));
        assert_ne!(diff_hash("abc"), diff_hash("abd"));
    }
}
