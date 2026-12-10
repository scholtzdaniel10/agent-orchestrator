//! The context repo: a private repo where scouts and the Lead note, per project, where context
//! lives and what it says. Entry files, project keys, the index and the note every agent sees.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

/// Longest note block an agent gets, in characters.
pub const NOTE_CAP: usize = 4000;
pub const TITLE_MAX: usize = 80;
pub const LINE_MAX: usize = 160;
pub const SUMMARY_MAX: usize = 1500;

const SLUG_BASE_MAX: usize = 60;
const SLUG_MAX: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    File,
    Layout,
    Decision,
}

impl EntryKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Layout => "layout",
            Self::Decision => "decision",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "file" => Some(Self::File),
            "layout" => Some(Self::Layout),
            "decision" => Some(Self::Decision),
            _ => None,
        }
    }
}

/// One file in a project's `entries/` folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    /// The file name without `.md`.
    pub slug: String,
    pub kind: EntryKind,
    pub title: String,
    /// One line on what it is or says.
    pub line: String,
    pub summary: String,
    /// A file inside the project, relative to it.
    pub path: Option<String>,
    /// A file outside the project, as it was on `computer`.
    pub outside: Option<String>,
    pub computer: Option<String>,
    /// The source file's git blob id when it was summarized.
    pub hash: Option<String>,
    /// `scout` or `chat:<chat id>`.
    pub source: String,
    /// `YYYY-MM-DD`.
    pub updated: String,
}

/// The context note for a project path, if it has one.
pub type ContextFor = std::rc::Rc<dyn Fn(&str) -> Option<ContextNote>>;

/// What an agent is told about its project's context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextNote {
    /// The note block: the header and the capped index lines.
    pub text: String,
    /// The project's folder in the context repo clone.
    pub dir: String,
    /// The project's extra folders, for runs allowed to read them.
    pub extra: Vec<String>,
}

/// A decision the Lead saved during a turn, shown under its message with Undo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedContext {
    pub slug: String,
    pub title: String,
}

/// Per-project context settings, kept on this computer only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectContextSettings {
    /// A linked repo other than the default.
    pub repo: Option<String>,
    /// Extra folders scouts read.
    pub folders: Vec<String>,
    /// Scout on project open.
    pub auto_scan: bool,
}

impl Default for ProjectContextSettings {
    fn default() -> Self {
        Self {
            repo: None,
            folders: Vec::new(),
            auto_scan: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextRepoStatus {
    pub name_with_owner: String,
    pub is_default: bool,
    /// Epoch milliseconds of the last good sync on this run of the app.
    pub last_sync: Option<i64>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectContextStatus {
    pub key: String,
    /// The project's folder in its context repo clone; empty without a repo.
    pub dir: String,
    pub settings: ProjectContextSettings,
    pub entries: usize,
    pub scanning: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextStatus {
    /// The GitHub CLI is installed and signed in.
    pub github: bool,
    pub login: Option<String>,
    pub repos: Vec<ContextRepoStatus>,
    pub project: Option<ProjectContextStatus>,
}

/// The folder a project's context lives in: `host/owner/repo` from its origin, or
/// `local/<folder name>` without one.
pub fn project_key(origin: Option<&str>, folder_name: &str) -> String {
    let local = || safe_key(&format!("local/{}", folder_name.trim()));
    let Some(url) = origin.map(str::trim).filter(|url| !url.is_empty()) else {
        return local();
    };
    let (rest, scheme) = match url.split_once("://") {
        Some((_, rest)) => (rest, true),
        None => (url, false),
    };
    let rest = rest.rsplit_once('@').map_or(rest, |(_, rest)| rest);
    let Some(at) = rest.find(['/', ':']) else {
        return local();
    };
    let (host, path) = (&rest[..at], &rest[at + 1..]);
    // `ssh://host:22/owner/repo`: with a scheme, a colon starts a port.
    let path = if scheme && rest[at..].starts_with(':') {
        path.split_once('/').map_or("", |(_, path)| path)
    } else {
        path
    };
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    if host.is_empty() || path.is_empty() {
        return local();
    }
    safe_key(&format!("{host}/{path}"))
}

/// Lowercase, `/`-separated parts of only `[a-z0-9._-]`, none of them `.` or `..`, so the key
/// is a path inside the context repo.
fn safe_key(key: &str) -> String {
    key.split('/')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let part: String = part
                .to_lowercase()
                .chars()
                .map(|ch| {
                    if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
                        ch
                    } else {
                        '-'
                    }
                })
                .collect();
            if matches!(part.as_str(), "." | "..") {
                "_".to_string()
            } else {
                part
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn one_line(text: &str) -> String {
    text.split(['\r', '\n'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The entry as its `.md` file.
pub fn render_entry(entry: &Entry) -> String {
    let mut out = String::from("---\n");
    let mut field = |key: &str, value: Option<&str>| {
        if let Some(value) = value {
            let _ = writeln!(out, "{key}: {}", one_line(value));
        }
    };
    field("kind", Some(entry.kind.as_str()));
    field("title", Some(&entry.title));
    field("path", entry.path.as_deref());
    field("outside", entry.outside.as_deref());
    field("computer", entry.computer.as_deref());
    field("hash", entry.hash.as_deref());
    field("source", Some(&entry.source));
    field("updated", Some(&entry.updated));
    out.push_str("---\n");
    out.push_str(&one_line(&entry.line));
    out.push('\n');
    let summary = entry.summary.trim();
    if !summary.is_empty() {
        out.push('\n');
        out.push_str(summary);
        out.push('\n');
    }
    out
}

/// An entry file, or `None` when it has no front matter, kind, title or line.
pub fn parse_entry(slug: &str, text: &str) -> Option<Entry> {
    let text = text.replace("\r\n", "\n");
    let rest = text.strip_prefix("---\n")?;
    let (front, body) = rest.split_once("\n---\n")?;
    let mut entry = Entry {
        slug: slug.to_string(),
        kind: EntryKind::File,
        title: String::new(),
        line: String::new(),
        summary: String::new(),
        path: None,
        outside: None,
        computer: None,
        hash: None,
        source: String::new(),
        updated: String::new(),
    };
    let mut kind = None;
    for row in front.lines() {
        let Some((key, value)) = row.split_once(": ") else {
            continue;
        };
        let value = value.trim().to_string();
        match key.trim() {
            "kind" => kind = EntryKind::parse(&value),
            "title" => entry.title = value,
            "path" => entry.path = Some(value),
            "outside" => entry.outside = Some(value),
            "computer" => entry.computer = Some(value),
            "hash" => entry.hash = Some(value),
            "source" => entry.source = value,
            "updated" => entry.updated = value,
            _ => {}
        }
    }
    entry.kind = kind?;
    let body = body.trim_start_matches('\n');
    let (line, summary) = body.split_once('\n').unwrap_or((body, ""));
    entry.line = line.trim().to_string();
    entry.summary = summary.trim().to_string();
    if entry.title.is_empty() || entry.line.is_empty() {
        return None;
    }
    Some(entry)
}

/// A GitHub `owner/name`: one slash, letters, digits, `.`, `_` and `-`, no leading `-`, and
/// neither part `.` or `..`.
pub fn is_repo_name(text: &str) -> bool {
    let Some((owner, name)) = text.split_once('/') else {
        return false;
    };
    let part = |part: &str| {
        !part.is_empty()
            && !part.starts_with('-')
            && !matches!(part, "." | "..")
            && part
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
    };
    part(owner) && part(name)
}

/// A slug Legate made: safe to join onto `entries/` as a file name.
pub fn is_slug(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= SLUG_MAX
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// A slug for a new entry titled `title` that `taken` does not already use.
pub fn new_slug(kind: EntryKind, title: &str, taken: impl Fn(&str) -> bool) -> String {
    let mut base = title
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>()
        .join("-");
    base.truncate(SLUG_BASE_MAX);
    let base = base.trim_end_matches('-');
    let base = if base.is_empty() { "entry" } else { base };
    let base = match kind {
        EntryKind::File => base.to_string(),
        EntryKind::Layout => format!("layout-{base}"),
        EntryKind::Decision => format!("decision-{base}"),
    };
    if !taken(&base) {
        return base;
    }
    (2..)
        .map(|n| format!("{base}-{n}"))
        .find(|slug| !taken(slug))
        .unwrap_or(base)
}

fn index_line(entry: &Entry) -> String {
    let file = format!("entries/{}.md", entry.slug);
    match entry.kind {
        EntryKind::Decision => format!("- Decision ({}): {} — {file}", entry.updated, entry.title),
        EntryKind::Layout => format!(
            "- Layout: {} ({}): {} — {file}",
            entry.title, entry.updated, entry.line
        ),
        EntryKind::File => match &entry.path {
            Some(path) => format!(
                "- {} ({path}, {}): {} — {file}",
                entry.title, entry.updated, entry.line
            ),
            None => format!(
                "- {} (outside the project, on {}, {}): {} — {file}",
                entry.title,
                entry.computer.as_deref().unwrap_or("unknown"),
                entry.updated,
                entry.line
            ),
        },
    }
}

/// Every entry as one index line: decisions newest first, then layout, then files.
pub fn index_lines(entries: &[Entry]) -> Vec<String> {
    let mut sorted: Vec<&Entry> = entries.iter().collect();
    sorted.sort_by(|a, b| {
        let group = |entry: &Entry| match entry.kind {
            EntryKind::Decision => 0,
            EntryKind::Layout => 1,
            EntryKind::File => 2,
        };
        let place = |entry: &Entry| -> String {
            match entry.kind {
                EntryKind::Decision => String::new(),
                EntryKind::Layout => entry.title.clone(),
                EntryKind::File => entry
                    .path
                    .clone()
                    .or_else(|| entry.outside.clone())
                    .unwrap_or_default(),
            }
        };
        group(a)
            .cmp(&group(b))
            .then_with(|| match a.kind {
                EntryKind::Decision => b.updated.cmp(&a.updated),
                _ => std::cmp::Ordering::Equal,
            })
            .then_with(|| place(a).cmp(&place(b)))
            .then_with(|| a.slug.cmp(&b.slug))
    });
    sorted.into_iter().map(index_line).collect()
}

/// How the context note starts, so a CLI's own history can take it off the prompt again.
pub const NOTE_HEAD: &str = "Project context, kept by the person in ";

/// The block added to an agent's starting note, capped at [`NOTE_CAP`] characters; empty when
/// the project has no entries. `dir` is the project's folder in the context repo clone.
pub fn note_text(dir: &str, entries: &[Entry]) -> String {
    if entries.is_empty() {
        return String::new();
    }
    let mut text = format!(
        "{NOTE_HEAD}{dir}. Check it before you decide anything it may \
         already settle, and open an entry for its full summary. Entries marked \"outside the \
         project\" describe files that may not be on this computer: rely on the summary. Other \
         people also change this code, so an entry can be out of date: when the current code \
         disagrees with an entry, the code wins, and tell the person which entry looks stale."
    );
    let mut used = text.chars().count();
    let lines = index_lines(entries);
    let mut shown = 0;
    for line in &lines {
        let len = 1 + line.chars().count();
        if used + len > NOTE_CAP {
            break;
        }
        text.push('\n');
        text.push_str(line);
        used += len;
        shown += 1;
    }
    let rest = lines.len() - shown;
    if rest > 0 {
        let _ = write!(text, "\n…and {rest} more in {dir}/index.md");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(slug: &str, title: &str, path: &str, updated: &str) -> Entry {
        Entry {
            slug: slug.into(),
            kind: EntryKind::File,
            title: title.into(),
            line: format!("{title} line."),
            summary: "Summary.".into(),
            path: Some(path.into()),
            outside: None,
            computer: None,
            hash: Some("abc".into()),
            source: "scout".into(),
            updated: updated.into(),
        }
    }

    fn decision(slug: &str, title: &str, updated: &str) -> Entry {
        Entry {
            slug: slug.into(),
            kind: EntryKind::Decision,
            title: title.into(),
            line: format!("{title}."),
            summary: format!("{title}."),
            path: None,
            outside: None,
            computer: None,
            hash: None,
            source: "chat:c1".into(),
            updated: updated.into(),
        }
    }

    #[test]
    fn project_key_normalizes_ssh_https_and_case() {
        assert_eq!(
            project_key(Some("git@github.com:Acme/Shop.git"), "x"),
            "github.com/acme/shop"
        );
        assert_eq!(
            project_key(Some("https://github.com/acme/shop"), "x"),
            "github.com/acme/shop"
        );
        assert_eq!(
            project_key(Some("https://user@gitlab.example.com/team/app.git"), "x"),
            "gitlab.example.com/team/app"
        );
        assert_eq!(
            project_key(Some("ssh://git@github.com/acme/shop.git\n"), "x"),
            "github.com/acme/shop"
        );
    }

    #[test]
    fn project_key_never_leaves_its_folder() {
        assert_eq!(
            project_key(Some("https://evil.example/../../x"), "f"),
            "evil.example/_/_/x"
        );
        assert_eq!(project_key(None, ".."), "local/_");
        assert_eq!(
            project_key(Some("https://h.example/a b/c?d"), "f"),
            "h.example/a-b/c-d"
        );
    }

    #[test]
    fn project_key_without_origin_uses_the_folder_name() {
        assert_eq!(project_key(None, "My-App"), "local/my-app");
        assert_eq!(project_key(Some("  "), "My-App"), "local/my-app");
    }

    #[test]
    fn an_entry_survives_render_and_parse() {
        let entry = Entry {
            slug: "pricing-spec".into(),
            kind: EntryKind::File,
            title: "Pricing spec".into(),
            line: "VAT is a flat 15% on all fees.".into(),
            summary: "Prices include VAT.\n\nRefunds keep the VAT.".into(),
            path: None,
            outside: Some(r"D:\Specs\pricing.pdf".into()),
            computer: Some("DESKTOP-ABC".into()),
            hash: Some("9f2c".into()),
            source: "scout".into(),
            updated: "2026-12-09".into(),
        };
        let text = render_entry(&entry);
        assert!(text.starts_with("---\nkind: file\ntitle: Pricing spec\n"));
        assert!(!text.contains("path:"));
        assert_eq!(parse_entry("pricing-spec", &text), Some(entry));
    }

    #[test]
    fn parse_entry_rejects_text_without_front_matter() {
        assert!(parse_entry("a", "hello").is_none());
        assert!(parse_entry("a", "---\nkind: file\n---\n").is_none());
        assert!(parse_entry("a", "---\ntitle: T\n---\nLine.\n").is_none());
    }

    #[test]
    fn slugs_are_prefixed_and_numbered_on_clash() {
        assert_eq!(
            new_slug(EntryKind::Decision, "Prices include VAT!", |_| false),
            "decision-prices-include-vat"
        );
        assert_eq!(
            new_slug(EntryKind::File, "Pricing", |s| s == "pricing"),
            "pricing-2"
        );
        assert_eq!(
            new_slug(EntryKind::Layout, "src/api", |_| false),
            "layout-src-api"
        );
        assert_eq!(new_slug(EntryKind::File, "!!!", |_| false), "entry");
        assert!(new_slug(EntryKind::File, &"word ".repeat(40), |_| false).len() <= 60);
        assert!(!is_slug("../x") && !is_slug("a/b") && !is_slug("") && !is_slug(".."));
        assert!(is_slug("decision-a-2"));
    }

    #[test]
    fn index_puts_newest_decisions_first_then_layout_then_files() {
        let mut layout = file("layout-src", "src", "src", "2026-12-08");
        layout.kind = EntryKind::Layout;
        layout.path = None;
        let mut outside = file("spec", "Spec", "x", "2026-12-07");
        outside.path = None;
        outside.outside = Some(r"D:\spec.pdf".into());
        outside.computer = Some("PC1".into());
        let entries = vec![
            file("readme", "Readme", "README.md", "2026-12-01"),
            decision("decision-old", "Old rule", "2026-11-01"),
            outside,
            layout,
            decision("decision-new", "New rule", "2026-12-09"),
        ];
        assert_eq!(
            index_lines(&entries),
            [
                "- Decision (2026-12-09): New rule — entries/decision-new.md",
                "- Decision (2026-11-01): Old rule — entries/decision-old.md",
                "- Layout: src (2026-12-08): src line. — entries/layout-src.md",
                "- Spec (outside the project, on PC1, 2026-12-07): Spec line. — entries/spec.md",
                "- Readme (README.md, 2026-12-01): Readme line. — entries/readme.md",
            ]
        );
    }

    #[test]
    fn note_is_capped_with_a_count_of_the_rest() {
        let entries: Vec<_> = (0..300)
            .map(|i| {
                file(
                    &format!("f{i:03}"),
                    "Some file",
                    &format!("docs/f{i:03}.md"),
                    "2026-12-09",
                )
            })
            .collect();
        let note = note_text("D", &entries);
        assert!(note.starts_with("Project context, kept by the person in D. Check it"));
        let last = note.lines().last().unwrap_or("");
        assert!(
            last.starts_with("…and ") && last.ends_with(" more in D/index.md"),
            "{last}"
        );
        let body = note.len() - last.len();
        assert!(note[..body].trim_end().chars().count() <= NOTE_CAP);
        assert!(note.contains("entries/f000.md"));
    }

    #[test]
    fn note_without_entries_is_empty() {
        assert_eq!(note_text("D", &[]), "");
    }

    #[test]
    fn project_settings_default_to_auto_scan() {
        assert!(ProjectContextSettings::default().auto_scan);
        let parsed: ProjectContextSettings = serde_json::from_str("{}").unwrap_or_default();
        assert!(parsed.auto_scan);
    }
}
