//! Context scouts: which files they look at, what they are asked, and what Legate accepts back.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::context::{LINE_MAX, SUMMARY_MAX, TITLE_MAX};

/// Files one scout job reads.
pub const READ_BATCH: usize = 40;
/// Paths one pick job sees.
pub const PICK_LIST_MAX: usize = 2000;
/// Layout entries per project.
pub const LAYOUT_AREAS_MAX: usize = 12;

const UNREADABLE: &str = "Scout output unreadable";
const EXTENSIONS: [&str; 9] = [
    "md", "mdx", "txt", "rst", "adoc", "org", "pdf", "docx", "html",
];
const SKIPPED_FOLDERS: [&str; 3] = [".git", "node_modules", "target"];

/// What this computer last saw of a candidate file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeenFile {
    pub hash: String,
    /// A pick step chose it, or it was read without one.
    pub picked: bool,
}

/// `.legate/seen.json`: candidate path to what was seen.
pub type Seen = BTreeMap<String, SeenFile>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoutEntry {
    pub file: String,
    pub useful: bool,
    pub title: String,
    pub line: String,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutArea {
    pub area: String,
    pub line: String,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScoutResult {
    pub entries: Vec<ScoutEntry>,
    pub layout: Vec<LayoutArea>,
}

fn segments(path: &str) -> Vec<&str> {
    path.split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .collect()
}

/// A file a scout may look at: a document type, not in a build folder, and not a secret.
pub fn is_candidate(path: &str) -> bool {
    let parts = segments(path);
    let Some(name) = parts.last() else {
        return false;
    };
    if parts.iter().any(|part| SKIPPED_FOLDERS.contains(part)) {
        return false;
    }
    let name = name.to_ascii_lowercase();
    if name.starts_with(".env")
        || name.ends_with(".pem")
        || name.ends_with(".key")
        || name.contains("secret")
        || name.contains("credential")
    {
        return false;
    }
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| EXTENSIONS.contains(&ext))
}

fn priority(path: &str) -> u8 {
    let parts = segments(path);
    let Some((name, folders)) = parts.split_last() else {
        return 2;
    };
    if name.to_ascii_lowercase().starts_with("readme") {
        return 0;
    }
    let docs = folders.iter().any(|folder| {
        let folder = folder.to_ascii_lowercase();
        matches!(folder.as_str(), "docs" | "adr" | "design") || folder.starts_with("spec")
    });
    if docs { 1 } else { 2 }
}

/// READMEs, then files under docs, spec, adr or design folders, then the rest; shortest path
/// first within each.
pub fn by_priority(paths: &mut [String]) {
    paths.sort_by(|a, b| {
        (priority(a), a.len(), a.as_str()).cmp(&(priority(b), b.len(), b.as_str()))
    });
}

/// Candidates that are new or changed since `seen`, in the given order. A file whose hash an
/// entry already holds counts as seen, so a fresh computer does not re-read what was summarized.
pub fn changed(
    files: &[(String, String)],
    seen: &Seen,
    entry_hashes: &HashSet<String>,
) -> Vec<String> {
    files
        .iter()
        .filter(|(path, hash)| {
            !entry_hashes.contains(hash) && seen.get(path).is_none_or(|file| &file.hash != hash)
        })
        .map(|(path, _)| path.clone())
        .collect()
}

/// Asks a scout to pick, by name only, the paths worth reading.
pub fn pick_prompt(paths: &[String]) -> String {
    format!(
        "You are a context scout for this project. Below is a list of file paths. Without reading \
         the files, pick at most {READ_BATCH} that look like real context for later agents: specs, \
         decisions, guides, architecture notes and READMEs. Skip generated files, templates, logs \
         and data.\n\nPaths:\n{}\n\nDo not change any file. End your answer with one JSON block in \
         exactly this shape:\n```json\n{{\"picked\":[\"<path as listed>\"]}}\n```",
        paths.join("\n")
    )
}

/// Asks a scout to read `files` and summarize them; with `layout`, also to describe where
/// things live.
pub fn read_prompt(files: &[String], layout: bool) -> String {
    let (layout_ask, layout_shape) = if layout {
        (
            format!(
                "\nAlso describe the project's layout: one area per main top-level folder that \
                 holds code, at most {LAYOUT_AREAS_MAX}, each with one line on what lives there and \
                 a summary of where to start reading."
            ),
            ",\"layout\":[{\"area\":\"<folder>\",\"line\":\"\",\"summary\":\"\"}]",
        )
    } else {
        (String::new(), "")
    };
    format!(
        "You are a context scout for this project. Read each file below and note what later agents \
         must respect: decisions, rules, constraints, and where things live. Relative paths are \
         inside the project; absolute paths are outside it.\n\nFiles:\n{}\n\nFor each file give a \
         short title (at most {TITLE_MAX} characters), one line on what it is or says (at most \
         {LINE_MAX}), and a summary of its decisions and constraints (at most {SUMMARY_MAX}). Mark \
         a file useful false when it holds nothing a later agent needs.\nNever copy secrets, keys, \
         passwords or personal data into a summary.\nIf you cannot read a file, return it with \
         useful false.{layout_ask}\n\nDo not change any file. End your answer with one JSON block \
         in exactly this shape:\n```json\n{{\"entries\":[{{\"file\":\"<path as listed>\",\"useful\":\
         true,\"title\":\"\",\"line\":\"\",\"summary\":\"\"}}]{layout_shape}}}\n```",
        files.join("\n")
    )
}

fn last_json(output: &str) -> Result<Value, String> {
    let start = output.rfind("```json").ok_or(UNREADABLE)?;
    let body = &output[start + "```json".len()..];
    let end = body.find("```").ok_or(UNREADABLE)?;
    serde_json::from_str(body[..end].trim()).map_err(|_| UNREADABLE.to_string())
}

fn text(item: &Value, key: &str, max: usize) -> String {
    item.get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .chars()
        .take(max)
        .collect()
}

/// The paths a pick job chose, limited to what it was given and to [`READ_BATCH`].
pub fn parse_pick(output: &str, listed: &[String]) -> Result<Vec<String>, String> {
    let value = last_json(output)?;
    let picked = value
        .get("picked")
        .and_then(Value::as_array)
        .ok_or(UNREADABLE)?;
    let mut out: Vec<String> = Vec::new();
    for path in picked.iter().filter_map(Value::as_str) {
        if listed.iter().any(|item| item == path) && !out.iter().any(|item| item == path) {
            out.push(path.to_string());
        }
        if out.len() == READ_BATCH {
            break;
        }
    }
    Ok(out)
}

/// What a read job found. Items for files it was not given are dropped, and over-long text
/// is cut to the limits.
pub fn parse_read(output: &str, listed: &[String]) -> Result<ScoutResult, String> {
    let value = last_json(output)?;
    let items = value
        .get("entries")
        .and_then(Value::as_array)
        .ok_or(UNREADABLE)?;
    let entries = items
        .iter()
        .filter_map(|item| {
            let file = item.get("file").and_then(Value::as_str)?;
            if !listed.iter().any(|path| path == file) {
                return None;
            }
            let entry = ScoutEntry {
                file: file.to_string(),
                useful: item.get("useful").and_then(Value::as_bool).unwrap_or(false),
                title: text(item, "title", TITLE_MAX),
                line: text(item, "line", LINE_MAX),
                summary: text(item, "summary", SUMMARY_MAX),
            };
            let complete = !entry.title.is_empty() && !entry.line.is_empty();
            (complete || !entry.useful).then_some(entry)
        })
        .collect();
    let layout = value
        .get("layout")
        .and_then(Value::as_array)
        .map(|areas| {
            areas
                .iter()
                .map(|item| LayoutArea {
                    area: text(item, "area", TITLE_MAX),
                    line: text(item, "line", LINE_MAX),
                    summary: text(item, "summary", SUMMARY_MAX),
                })
                .filter(|area| !area.area.is_empty() && !area.line.is_empty())
                .take(LAYOUT_AREAS_MAX)
                .collect()
        })
        .unwrap_or_default();
    Ok(ScoutResult { entries, layout })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_string()).collect()
    }

    #[test]
    fn secrets_and_build_folders_are_never_candidates() {
        for path in [
            ".env",
            "conf/.env.local",
            "keys/server.pem",
            "id.key",
            "docs/SECRET-notes.md",
            "a/credentials.txt",
            "node_modules/x/README.md",
            "target/doc/a.html",
            ".git/description.txt",
            "src/main.rs",
        ] {
            assert!(!is_candidate(path), "{path}");
        }
        assert!(is_candidate("docs/Pricing.PDF"));
        assert!(is_candidate("README.md"));
        assert!(is_candidate(r"C:\notes\shop\plan.docx"));
    }

    #[test]
    fn readmes_then_docs_then_the_rest() {
        let mut paths = s(&[
            "src/x.md",
            "docs/b.md",
            "README.md",
            "spec/a.md",
            "a/README.txt",
        ]);
        by_priority(&mut paths);
        assert_eq!(
            paths,
            [
                "README.md",
                "a/README.txt",
                "docs/b.md",
                "spec/a.md",
                "src/x.md"
            ]
        );
    }

    #[test]
    fn changed_skips_seen_files_and_files_already_summarized() {
        let files = vec![
            ("new.md".to_string(), "h1".to_string()),
            ("same.md".to_string(), "h2".to_string()),
            ("edited.md".to_string(), "h3".to_string()),
            ("known.md".to_string(), "h4".to_string()),
        ];
        let mut seen = Seen::new();
        seen.insert(
            "same.md".into(),
            SeenFile {
                hash: "h2".into(),
                picked: false,
            },
        );
        seen.insert(
            "edited.md".into(),
            SeenFile {
                hash: "old".into(),
                picked: true,
            },
        );
        let summarized = HashSet::from(["h4".to_string()]);
        assert_eq!(changed(&files, &seen, &summarized), ["new.md", "edited.md"]);
    }

    #[test]
    fn parse_read_drops_unlisted_files_and_truncates_long_fields() {
        let title = "T".repeat(200);
        let output = format!(
            "Read them.\n```json\n{{\"entries\":[{{\"file\":\"a.md\",\"useful\":true,\"title\":\"{title}\",\"line\":\"L\",\"summary\":\"S\"}},{{\"file\":\"../etc/passwd\",\"useful\":true,\"title\":\"x\",\"line\":\"x\",\"summary\":\"x\"}}],\"layout\":[{{\"area\":\"src\",\"line\":\"Code\",\"summary\":\"All code\"}}]}}\n```\n"
        );
        let result = parse_read(&output, &s(&["a.md"])).expect("parsed");
        assert_eq!(result.entries.len(), 1);
        assert_eq!(result.entries[0].file, "a.md");
        assert_eq!(result.entries[0].title.chars().count(), 80);
        assert_eq!(result.layout.len(), 1);
    }

    #[test]
    fn parse_read_uses_the_last_json_block_and_keeps_twelve_areas() {
        let areas: Vec<String> = (0..20)
            .map(|i| format!("{{\"area\":\"a{i}\",\"line\":\"l\",\"summary\":\"s\"}}"))
            .collect();
        let output = format!(
            "```json\n{{\"entries\":[]}}\n```\nthen\n```json\n{{\"entries\":[],\"layout\":[{}]}}\n```",
            areas.join(",")
        );
        assert_eq!(parse_read(&output, &[]).expect("parsed").layout.len(), 12);
    }

    #[test]
    fn parse_read_rejects_output_without_a_json_block() {
        assert_eq!(
            parse_read("done!", &[]).unwrap_err(),
            "Scout output unreadable"
        );
        assert_eq!(
            parse_read("```json\n{not json\n```", &[]).unwrap_err(),
            "Scout output unreadable"
        );
    }

    #[test]
    fn parse_pick_keeps_at_most_forty_listed_paths() {
        let listed: Vec<String> = (0..60).map(|i| format!("d/{i}.md")).collect();
        let mut picked: Vec<String> = listed.iter().map(|p| format!("\"{p}\"")).collect();
        picked.push("\"nope.md\"".into());
        let output = format!("```json\n{{\"picked\":[{}]}}\n```", picked.join(","));
        let result = parse_pick(&output, &listed).expect("parsed");
        assert_eq!(result.len(), READ_BATCH);
        assert!(!result.contains(&"nope.md".to_string()));
    }

    #[test]
    fn read_prompt_forbids_secrets_and_asks_for_layout_only_when_told() {
        let with = read_prompt(&s(&["README.md"]), true);
        let without = read_prompt(&s(&["README.md"]), false);
        for prompt in [&with, &without] {
            assert!(
                prompt.contains(
                    "Never copy secrets, keys, passwords or personal data into a summary."
                )
            );
            assert!(prompt.contains("If you cannot read a file, return it with useful false."));
            assert!(prompt.contains("README.md"));
            assert!(prompt.contains("\"entries\""));
        }
        assert!(with.contains("\"layout\""));
        assert!(!without.contains("\"layout\""));
    }

    #[test]
    fn pick_prompt_lists_the_paths_and_asks_for_json() {
        let prompt = pick_prompt(&s(&["docs/a.md", "b.txt"]));
        assert!(prompt.contains("docs/a.md\nb.txt"));
        assert!(prompt.contains("\"picked\""));
        assert!(prompt.contains("at most 40"));
    }
}
