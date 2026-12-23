//! Proof studies: what `rattlr/run.py` writes about the agents that it tests on verified tasks.

use serde::{Deserialize, Serialize};

/// One study folder, newest rows last, as in its `results.csv`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Study {
    pub name: String,
    pub runs: Vec<StudyRun>,
    /// Runs that have a folder but no result yet.
    pub running: Vec<LiveRun>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudyRun {
    pub task: String,
    pub agent: String,
    pub repeat: String,
    pub model: String,
    /// `pass`, `fail` or `invalid`.
    pub verdict: String,
    pub reason: String,
    pub rounds: u32,
    pub agent_seconds: u32,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveRun {
    pub task: String,
    pub agent: String,
    pub repeat: String,
    pub round: u32,
}

/// The rows of a `results.csv`. Columns go by name, and a file without them gives no rows.
pub fn study_runs(csv: &str) -> Vec<StudyRun> {
    let mut rows = csv_rows(csv).into_iter();
    let Some(header) = rows.next() else {
        return Vec::new();
    };
    let at = |name: &str| header.iter().position(|column| column == name);
    let (Some(task), Some(agent), Some(verdict)) = (at("task"), at("agent"), at("verdict")) else {
        return Vec::new();
    };
    let field = |row: &[String], index: Option<usize>| {
        index
            .and_then(|index| row.get(index).cloned())
            .unwrap_or_default()
    };
    rows.filter(|row| row.len() == header.len())
        .map(|row| StudyRun {
            task: row[task].clone(),
            agent: row[agent].clone(),
            verdict: row[verdict].clone(),
            repeat: field(&row, at("repeat")),
            model: field(&row, at("model")),
            reason: field(&row, at("reason")),
            rounds: field(&row, at("rounds")).parse().unwrap_or(0),
            agent_seconds: field(&row, at("agent_seconds")).parse().unwrap_or(0),
            detail: field(&row, at("detail")),
        })
        .collect()
}

/// Quoted fields may hold commas, line ends and doubled quotes.
fn csv_rows(text: &str) -> Vec<Vec<String>> {
    let (mut rows, mut row, mut field, mut quoted) = (Vec::new(), Vec::new(), String::new(), false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            '"' => quoted = !quoted,
            ',' if !quoted => row.push(std::mem::take(&mut field)),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            c => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::study_runs;

    #[test]
    fn reads_quoted_details_and_ignores_other_files() {
        let csv = "task,agent,repeat,model,verdict,reason,rounds,agent_seconds,outside,detail\r\n\
                   sort,claude,1,opus,pass,,2,163,False,\r\n\
                   sort,codex,1,luna,fail,verify,10,893,True,\"error: `a`, \"\"b\"\"\n --> x\"\r\n";
        let runs = study_runs(csv);
        assert_eq!(runs.len(), 2);
        assert_eq!((runs[0].rounds, runs[0].agent_seconds), (2, 163));
        assert_eq!(runs[1].detail, "error: `a`, \"b\"\n --> x");
        assert_eq!(runs[1].reason, "verify");
        assert!(study_runs("").is_empty());
        assert!(study_runs("name,size\na,1\n").is_empty());
    }

    #[test]
    fn ignores_a_half_written_last_row() {
        let csv = "task,agent,repeat,verdict\nsort,claude,1,pass\nsort,codex,1";
        let runs = study_runs(csv);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].agent, "claude");
        assert_eq!(runs[0].verdict, "pass");
    }
}
