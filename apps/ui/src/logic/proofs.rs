//! How the Benchmark tab words and sums up the runs of a study.

use legate_core::studies::{Study, StudyRun};

pub fn runs_of<'a>(study: &'a Study, task: &str, agent: &str) -> Vec<&'a StudyRun> {
    study
        .runs
        .iter()
        .filter(|run| run.task == task && run.agent == agent)
        .collect()
}

pub fn in_order<'a>(names: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut all: Vec<String> = names.cloned().collect();
    all.sort();
    all.dedup();
    all
}

pub fn verdict_text(run: &StudyRun) -> String {
    let why = match run.reason.as_str() {
        "" => return run.verdict.clone(),
        "verify" => "the verifier refused it",
        "tests" => "it verified, but failed a hidden test",
        "contract" | "fixed-files" => "it changed a fixed part",
        "banned" => "it used something that the task bans",
        "axioms" => "it rests on an axiom",
        "outside" => "it opened files that were off limits",
        "recheck" => "the second build disagreed",
        other => other,
    };
    format!("{}, {why}", run.verdict)
}

pub fn rounds_text(rounds: u32) -> String {
    format!("{rounds} {}", if rounds == 1 { "round" } else { "rounds" })
}

pub fn time_text(seconds: u32) -> String {
    if seconds < 60 {
        format!("{seconds} s")
    } else {
        format!("{} min", (seconds + 30) / 60)
    }
}

/// The words a result cell uses, including "passed" so the count is not colour alone.
pub fn score_text(passed: usize, valid: usize, rounds: u32, seconds: u32) -> String {
    format!(
        "{passed} of {valid} passed, {}, {}",
        rounds_text(rounds),
        time_text(seconds)
    )
}

/// The middle run by one number. Of an even count, the lower one, as in `report.py`.
pub fn median(runs: &[&StudyRun], number: fn(&StudyRun) -> u32) -> u32 {
    let mut all: Vec<u32> = runs.iter().map(|run| number(run)).collect();
    all.sort_unstable();
    all.get(all.len().saturating_sub(1) / 2)
        .copied()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::{median, score_text, time_text, verdict_text};
    use legate_core::studies::StudyRun;

    fn run(verdict: &str, reason: &str, rounds: u32, agent_seconds: u32) -> StudyRun {
        StudyRun {
            task: "sort".into(),
            agent: "claude".into(),
            repeat: "1".into(),
            model: String::new(),
            verdict: verdict.into(),
            reason: reason.into(),
            rounds,
            agent_seconds,
            detail: String::new(),
        }
    }

    #[test]
    fn a_result_reads_in_plain_words() {
        assert_eq!(verdict_text(&run("pass", "", 1, 9)), "pass");
        assert_eq!(
            verdict_text(&run("fail", "verify", 1, 9)),
            "fail, the verifier refused it"
        );
        assert_eq!(
            (time_text(59), time_text(90)),
            ("59 s".into(), "2 min".into())
        );
        let runs = [
            run("pass", "", 9, 600),
            run("pass", "", 1, 30),
            run("fail", "verify", 4, 1800),
        ];
        let runs: Vec<&StudyRun> = runs.iter().collect();
        assert_eq!(median(&runs, |run| run.rounds), 4);
        assert_eq!(median(&runs[..2], |run| run.agent_seconds), 30);
        assert_eq!(score_text(2, 3, 4, 90), "2 of 3 passed, 4 rounds, 2 min");
    }
}
