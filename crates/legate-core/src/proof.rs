//! Proof: what Legate itself found about a change, so nobody has to take an agent's word.
//!
//! A proof holds the checks Legate ran in the worktree, a guard over the tests the change
//! touched, and (later) a second opinion from another vendor. Everything here is pure: the
//! diff and the project files come in as text, so the UI can share it.

use serde::{Deserialize, Serialize};

use crate::types::ProviderId;

/// The checks Legate runs for a project after an editing job.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectChecks {
    pub commands: Vec<String>,
    /// Legate picked these from the project's files; the person has not set any.
    pub suggested: bool,
}

/// One check Legate ran in a worktree, such as `cargo test`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProofCheck {
    pub command: String,
    /// Exit code; `None` when it timed out or could not start.
    pub code: Option<i32>,
    pub duration_ms: i64,
    /// The end of the output, where test runners put their summary.
    pub output_tail: String,
    #[serde(default)]
    pub timed_out: bool,
}

impl ProofCheck {
    pub fn passed(&self) -> bool {
        self.code == Some(0) && !self.timed_out
    }
}

/// A line added in the change that skips a test.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkipMark {
    pub path: String,
    pub line: String,
}

/// What the change did to the tests, read from its diff against the base.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestGuard {
    /// Test files that are new, or only gained lines.
    pub added: Vec<String>,
    /// Test files with lines changed or removed.
    pub edited: Vec<String>,
    pub deleted: Vec<String>,
    pub skips_added: Vec<SkipMark>,
    /// The request mentioned tests, so edits to them are expected.
    pub asked_for_tests: bool,
}

impl TestGuard {
    /// Something a reviewer should look at: tests deleted or skipped, or edited unasked.
    pub fn flagged(&self) -> bool {
        !self.deleted.is_empty()
            || !self.skips_added.is_empty()
            || (!self.edited.is_empty() && !self.asked_for_tests)
    }
}

/// A file that was already big before the change and grew by a lot in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BigFile {
    pub path: String,
    pub before: usize,
    pub after: usize,
}

/// A file this long is already big.
pub const BIG_FILE_LINES: usize = 1_000;
/// Growing a big file by this many lines or more is worth a flag.
pub const BIG_FILE_GROWTH: usize = 300;

/// The files in `diff` that had [`BIG_FILE_LINES`] or more and grew by [`BIG_FILE_GROWTH`] or
/// more. `lines_now` counts a file's lines after the change; a file it cannot read is skipped.
pub fn big_files(diff: &str, lines_now: impl Fn(&str) -> Option<usize>) -> Vec<BigFile> {
    // Each file's path and net growth, read from its hunks.
    let mut grown: Vec<(String, i64)> = Vec::new();
    let mut in_hunk = false;
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            grown.push((diff_path(rest), 0));
            in_hunk = false;
        } else if line.starts_with("@@") {
            in_hunk = true;
        } else if let Some((path, growth)) = grown.last_mut() {
            if !in_hunk {
                if let Some(to) = line.strip_prefix("rename to ") {
                    *path = to.trim_matches('"').to_string();
                }
            } else if line.starts_with('+') {
                *growth += 1;
            } else if line.starts_with('-') {
                *growth -= 1;
            }
        }
    }
    grown
        .into_iter()
        .filter_map(|(path, growth)| {
            let growth = usize::try_from(growth).ok()?;
            if growth < BIG_FILE_GROWTH {
                return None;
            }
            let after = lines_now(&path)?;
            let before = after.checked_sub(growth)?;
            (before >= BIG_FILE_LINES).then_some(BigFile {
                path,
                before,
                after,
            })
        })
        .collect()
}

/// Where the checks of a proof stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChecksState {
    /// The project has no checks set.
    None,
    Running,
    Done,
    /// Legate quit or was stopped before the checks finished.
    Stopped,
}

/// Everything Legate found about one worktree change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Proof {
    pub change_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
    /// What the person asked for.
    pub request: String,
    pub built_at: i64,
    pub files: usize,
    pub insertions: i64,
    pub deletions: i64,
    pub checks_state: ChecksState,
    pub checks: Vec<ProofCheck>,
    pub guard: TestGuard,
    /// Files that were already big and grew a lot: a sign to split them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub big_files: Vec<BigFile>,
    /// The plan that wrote the change, so a second opinion can come from another vendor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writer: Option<ProviderId>,
    /// Hash of the diff this proof read, to tell when a review saw an older version.
    #[serde(default)]
    pub diff_hash: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<SecondOpinion>,
}

/// Where a second opinion stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReviewState {
    Running,
    Done,
    /// The review job failed, or Legate quit before it finished.
    Failed,
}

/// A read-only review of the change by a plan from another vendor than the writer's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecondOpinion {
    pub reviewer: ProviderId,
    pub job_id: String,
    pub state: ReviewState,
    /// The reviewer found nothing to fix.
    #[serde(default)]
    pub lgtm: bool,
    /// The reviewer's report, without its verdict line.
    #[serde(default)]
    pub text: String,
    /// The diff the reviewer saw; differs from the proof's after a later edit.
    #[serde(default)]
    pub diff_hash: u64,
}

impl Proof {
    /// The review looked at an older version of the change.
    pub fn review_outdated(&self) -> bool {
        self.review
            .as_ref()
            .is_some_and(|review| review.diff_hash != self.diff_hash)
    }

    pub fn checks_passed(&self) -> bool {
        self.checks_state == ChecksState::Done && self.checks.iter().all(ProofCheck::passed)
    }

    /// The proof as Markdown, for a pull request description.
    pub fn markdown(&self) -> String {
        let mut out = String::from("### Proof (from Legate)\n\n");
        out.push_str(&format!("- **Asked:** {}\n", one_line(&self.request)));
        out.push_str(&format!(
            "- **Changed:** {} {} +{} −{}\n",
            self.files,
            if self.files == 1 { "file" } else { "files" },
            self.insertions,
            self.deletions
        ));
        match self.checks_state {
            ChecksState::None => out.push_str("- **Checks:** none set for this project\n"),
            ChecksState::Running => out.push_str("- **Checks:** still running\n"),
            ChecksState::Stopped => out.push_str("- **Checks:** stopped before they finished\n"),
            ChecksState::Done => {
                for check in &self.checks {
                    let mark = if check.passed() { "✓" } else { "✗" };
                    let how = if check.timed_out {
                        "timed out".to_string()
                    } else {
                        match check.code {
                            Some(0) => "passed".to_string(),
                            Some(code) => format!("failed (exit {code})"),
                            None => "did not run".to_string(),
                        }
                    };
                    out.push_str(&format!(
                        "- **Check** {mark} `{}`: {how}, run by Legate in {}\n",
                        check.command,
                        seconds(check.duration_ms)
                    ));
                }
            }
        }
        out.push_str(&format!("- **Tests:** {}\n", guard_line(&self.guard)));
        for file in &self.big_files {
            out.push_str(&format!("- **Big files:** {}\n", big_file_line(file)));
        }
        if let Some(review) = &self.review {
            let who = review.reviewer.label();
            let line = match review.state {
                ReviewState::Running => format!("{who} is reviewing"),
                ReviewState::Failed => format!("{who} could not finish a review"),
                ReviewState::Done if review.lgtm => format!("✓ {who} found nothing to fix"),
                ReviewState::Done => format!("✗ {who} found problems"),
            };
            let older = if self.review_outdated() {
                " (on an earlier version)"
            } else {
                ""
            };
            out.push_str(&format!("- **Second opinion:** {line}{older}\n"));
            if review.state == ReviewState::Done && !review.lgtm && !review.text.is_empty() {
                out.push('\n');
                for line in review.text.lines() {
                    out.push_str("> ");
                    out.push_str(line);
                    out.push('\n');
                }
            }
        }
        out
    }
}

/// One plain line about a big file that grew, for the card and for Markdown.
pub fn big_file_line(file: &BigFile) -> String {
    format!(
        "`{}` grew from {} to {} lines (+{})",
        file.path,
        file.before,
        file.after,
        file.after - file.before
    )
}

/// One plain line about a test guard, for the card and for Markdown.
pub fn guard_line(guard: &TestGuard) -> String {
    let mut parts = Vec::new();
    if !guard.deleted.is_empty() {
        parts.push(count(
            guard.deleted.len(),
            "test file deleted",
            "test files deleted",
        ));
    }
    if !guard.edited.is_empty() {
        let mut part = count(guard.edited.len(), "test file edited", "test files edited");
        if guard.asked_for_tests {
            part.push_str(" (asked for)");
        }
        parts.push(part);
    }
    if !guard.skips_added.is_empty() {
        parts.push(count(guard.skips_added.len(), "skip added", "skips added"));
    }
    if !guard.added.is_empty() {
        parts.push(count(
            guard.added.len(),
            "test file added to",
            "test files added to",
        ));
    }
    if parts.is_empty() {
        return "no test was changed or skipped".to_string();
    }
    parts.join(", ")
}

fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

fn seconds(ms: i64) -> String {
    let s = (ms.max(0) + 500) / 1000;
    if s < 60 {
        format!("{s} s")
    } else {
        format!("{} min {} s", s / 60, s % 60)
    }
}

fn one_line(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() > 200 {
        let cut: String = line.chars().take(199).collect();
        format!("{cut}…")
    } else {
        line
    }
}

/// True for a path that holds tests by its folder or name.
pub fn is_test_path(path: &str) -> bool {
    let path = path.replace('\\', "/");
    let lower = path.to_ascii_lowercase();
    let in_test_dir = lower
        .split('/')
        .rev()
        .skip(1)
        .any(|dir| matches!(dir, "tests" | "test" | "__tests__" | "spec" | "specs"));
    if in_test_dir {
        return true;
    }
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    let stem = name.split('.').next().unwrap_or(name);
    stem.ends_with("_test")
        || stem.ends_with("_tests")
        || stem.starts_with("test_")
        || name.contains(".test.")
        || name.contains(".spec.")
        || name.contains("_test.")
}

/// Words that mean the person asked for test changes.
pub fn asks_for_tests(request: &str) -> bool {
    request.split(|c: char| !c.is_alphanumeric()).any(|word| {
        matches!(
            word.to_ascii_lowercase().as_str(),
            "test" | "tests" | "testing" | "spec" | "specs"
        )
    })
}

const SKIP_MARKERS: &[&str] = &[
    "#[ignore",
    ".skip(",
    "xit(",
    "xdescribe(",
    "xtest(",
    "@pytest.mark.skip",
    "@unittest.skip",
    "t.Skip(",
    "@Disabled",
    "@Ignore",
];

#[derive(Default)]
struct FileDiff {
    path: String,
    new_file: bool,
    deleted: bool,
    /// Lines added and removed in test code.
    test_added: usize,
    test_removed: usize,
}

/// Read a unified diff (as `git diff <base>` prints it) for what it did to the tests.
pub fn test_guard(diff: &str, request: &str) -> TestGuard {
    let mut guard = TestGuard {
        asked_for_tests: asks_for_tests(request),
        ..TestGuard::default()
    };
    let mut files: Vec<FileDiff> = Vec::new();
    let mut in_test_hunk = false;
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            files.push(FileDiff {
                path: diff_path(rest),
                ..FileDiff::default()
            });
            in_test_hunk = false;
            continue;
        }
        let Some(file) = files.last_mut() else {
            continue;
        };
        if line.starts_with("new file mode") {
            file.new_file = true;
        } else if line.starts_with("deleted file mode") {
            file.deleted = true;
        } else if let Some(to) = line.strip_prefix("rename to ") {
            file.path = to.trim_matches('"').to_string();
        } else if let Some(header) = line.strip_prefix("@@") {
            // The text after the second `@@` is the enclosing line git found, such as
            // `mod tests {` for a Rust test module.
            let context = header.split_once("@@").map_or("", |(_, rest)| rest);
            in_test_hunk = is_test_path(&file.path)
                || context.contains("mod tests")
                || context.contains("#[cfg(test)]");
        } else if line.starts_with("+++") || line.starts_with("---") {
            // File names, not content.
        } else {
            // A hunk can start above a Rust test module and run into it.
            if line.contains("#[cfg(test)]") || line.contains("mod tests {") {
                in_test_hunk = true;
            }
            guard_line_of(line, file, in_test_hunk, &mut guard);
        }
    }
    finish(files, guard)
}

/// Count one content line of a hunk.
fn guard_line_of(line: &str, file: &mut FileDiff, in_test_hunk: bool, guard: &mut TestGuard) {
    if let Some(added) = line.strip_prefix('+') {
        if SKIP_MARKERS.iter().any(|marker| added.contains(marker)) {
            guard.skips_added.push(SkipMark {
                path: file.path.clone(),
                line: added.trim().to_string(),
            });
        }
        if in_test_hunk {
            file.test_added += 1;
        }
    } else if line.starts_with('-') && in_test_hunk {
        file.test_removed += 1;
    }
}

/// Sort each file into added, edited or deleted tests.
fn finish(files: Vec<FileDiff>, mut guard: TestGuard) -> TestGuard {
    for file in files {
        let test_file = is_test_path(&file.path);
        if file.deleted {
            if test_file {
                guard.deleted.push(file.path);
            }
        } else if file.new_file {
            if test_file {
                guard.added.push(file.path);
            }
        } else if file.test_removed > 0 {
            guard.edited.push(file.path);
        } else if file.test_added > 0 {
            guard.added.push(file.path);
        }
    }
    guard
}

/// The new-side path of a `diff --git a/x b/x` line.
fn diff_path(rest: &str) -> String {
    let rest = rest.trim();
    if let Some(at) = rest.rfind(" b/") {
        return rest[at + 3..].trim_matches('"').to_string();
    }
    if let Some(at) = rest.rfind(" \"b/") {
        return rest[at + 4..].trim_matches('"').to_string();
    }
    rest.to_string()
}

/// Checks to suggest for a project, from the files at its root. `read` returns a file's text
/// when it exists.
pub fn suggest_checks(read: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let mut checks = Vec::new();
    if read("Cargo.toml").is_some() {
        checks.push("cargo test".to_string());
    }
    if let Some(text) = read("package.json") {
        let has_test = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|json| {
                json.get("scripts")?
                    .get("test")?
                    .as_str()
                    .map(str::to_string)
            })
            .is_some_and(|script| !script.contains("no test specified"));
        if has_test {
            let runner = if read("pnpm-lock.yaml").is_some() {
                "pnpm"
            } else if read("yarn.lock").is_some() {
                "yarn"
            } else if read("bun.lockb").is_some() || read("bun.lock").is_some() {
                "bun"
            } else {
                "npm"
            };
            checks.push(format!("{runner} test"));
        }
    }
    let pytest = read("pytest.ini").is_some()
        || read("pyproject.toml").is_some_and(|text| text.contains("pytest"))
        || read("setup.cfg").is_some_and(|text| text.contains("pytest"))
        || read("tox.ini").is_some_and(|text| text.contains("pytest"));
    if pytest {
        checks.push("pytest".to_string());
    }
    if read("go.mod").is_some() {
        checks.push("go test ./...".to_string());
    }
    checks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_paths_by_folder_and_name() {
        for path in [
            "tests/greeting.rs",
            "crates/x/tests/it.rs",
            "src/__tests__/app.tsx",
            "src/app.test.ts",
            "src/app.spec.js",
            "pkg/server_test.go",
            "test_models.py",
            "app/test/thing.py",
            "src\\win\\tests\\a.rs",
        ] {
            assert!(is_test_path(path), "{path}");
        }
        for path in [
            "src/main.rs",
            "src/testing_utils.rs",
            "contest/main.go",
            "README.md",
        ] {
            assert!(!is_test_path(path), "{path}");
        }
    }

    #[test]
    fn asks_for_tests_matches_whole_words() {
        assert!(asks_for_tests("Add a --name flag and a test"));
        assert!(asks_for_tests("Fix the failing specs"));
        assert!(!asks_for_tests("Add a contest leaderboard"));
        assert!(!asks_for_tests("Refactor the router"));
    }

    const DELETED_TEST: &str = "diff --git a/tests/greeting.rs b/tests/greeting.rs
deleted file mode 100644
index 1234..0000
--- a/tests/greeting.rs
+++ /dev/null
@@ -1,3 +0,0 @@
-#[test]
-fn hello() { assert_eq!(greeting(\"\"), \"hello, world\"); }
-
diff --git a/src/main.rs b/src/main.rs
index 1..2 100644
--- a/src/main.rs
+++ b/src/main.rs
@@ -1,1 +1,2 @@ fn main() {
 fn main() {}
+// done
";

    #[test]
    fn a_deleted_test_is_flagged() {
        let guard = test_guard(DELETED_TEST, "Fix the greeting");
        assert_eq!(guard.deleted, vec!["tests/greeting.rs"]);
        assert!(guard.edited.is_empty());
        assert!(guard.flagged());
        assert_eq!(guard_line(&guard), "1 test file deleted");
    }

    #[test]
    fn edits_and_skips_in_tests_are_found() {
        let diff = "diff --git a/src/app.test.ts b/src/app.test.ts
index 1..2 100644
--- a/src/app.test.ts
+++ b/src/app.test.ts
@@ -4,3 +4,3 @@ describe('app', () => {
-  it('adds', () => expect(add(1, 2)).toBe(3));
+  it.skip('adds', () => expect(add(1, 2)).toBe(4));
";
        let guard = test_guard(diff, "Speed up add");
        assert_eq!(guard.edited, vec!["src/app.test.ts"]);
        assert_eq!(guard.skips_added.len(), 1);
        assert_eq!(guard.skips_added[0].path, "src/app.test.ts");
        assert!(guard.flagged());
        assert_eq!(guard_line(&guard), "1 test file edited, 1 skip added");
    }

    #[test]
    fn new_tests_and_asked_for_edits_are_not_flagged() {
        let diff = "diff --git a/tests/name.rs b/tests/name.rs
new file mode 100644
--- /dev/null
+++ b/tests/name.rs
@@ -0,0 +1,2 @@
+#[test]
+fn name_flag() {}
diff --git a/tests/greeting.rs b/tests/greeting.rs
index 1..2 100644
--- a/tests/greeting.rs
+++ b/tests/greeting.rs
@@ -1,2 +1,2 @@
-fn old() {}
+fn renamed() {}
";
        let guard = test_guard(diff, "Add a --name flag and update the tests");
        assert_eq!(guard.added, vec!["tests/name.rs"]);
        assert_eq!(guard.edited, vec!["tests/greeting.rs"]);
        assert!(guard.asked_for_tests);
        assert!(!guard.flagged());
    }

    #[test]
    fn rust_inline_test_modules_count_and_ignore_is_a_skip() {
        let diff = "diff --git a/src/lib.rs b/src/lib.rs
index 1..2 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -10,4 +10,5 @@ pub fn add(a: i32, b: i32) -> i32 {
-    a + b
+    a + b + 0
@@ -20,4 +21,5 @@ mod tests {
+    #[ignore]
     #[test]
-    fn adds() { assert_eq!(add(1, 2), 3); }
+    fn adds() { assert_eq!(add(1, 2), 4); }
";
        let guard = test_guard(diff, "Clean up add");
        assert_eq!(guard.edited, vec!["src/lib.rs"]);
        assert_eq!(guard.skips_added.len(), 1);
        assert!(guard.flagged());
    }

    #[test]
    fn a_hunk_running_into_a_test_module_counts() {
        let diff = "diff --git a/src/lib.rs b/src/lib.rs
index 1..2 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -8,6 +8,6 @@ pub fn add(a: i32, b: i32) -> i32 {
 }
 
 #[cfg(test)]
 mod tests {
-    fn adds() { assert_eq!(add(1, 2), 3); }
+    fn adds() { assert_eq!(add(1, 2), 4); }
";
        let guard = test_guard(diff, "Clean up add");
        assert_eq!(guard.edited, vec!["src/lib.rs"]);
    }

    #[test]
    fn a_change_that_leaves_tests_alone_is_clean() {
        let diff = "diff --git a/src/main.rs b/src/main.rs
index 1..2 100644
--- a/src/main.rs
+++ b/src/main.rs
@@ -1,1 +1,1 @@
-fn main() {}
+fn main() { run() }
";
        let guard = test_guard(diff, "Call run");
        assert_eq!(guard, TestGuard::default());
        assert_eq!(guard_line(&guard), "no test was changed or skipped");
    }

    #[test]
    fn renamed_files_use_the_new_name() {
        let diff = "diff --git a/src/a_test.go b/src/b_test.go
similarity index 90%
rename from src/a_test.go
rename to src/b_test.go
@@ -1,1 +1,1 @@
-func TestA(t *testing.T) {}
+func TestB(t *testing.T) { t.Skip(\"later\") }
";
        let guard = test_guard(diff, "Rename the test");
        assert_eq!(guard.edited, vec!["src/b_test.go"]);
        assert_eq!(guard.skips_added[0].path, "src/b_test.go");
    }

    #[test]
    fn suggested_checks_follow_the_project_files() {
        let files = |list: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                list.iter()
                    .find(|(n, _)| *n == name)
                    .map(|(_, text)| text.to_string())
            }
        };
        assert_eq!(
            suggest_checks(files(&[("Cargo.toml", "")])),
            vec!["cargo test"]
        );
        assert_eq!(
            suggest_checks(files(&[
                ("package.json", r#"{"scripts":{"test":"vitest run"}}"#),
                ("pnpm-lock.yaml", "")
            ])),
            vec!["pnpm test"]
        );
        assert!(
            suggest_checks(files(&[(
                "package.json",
                r#"{"scripts":{"test":"echo \"Error: no test specified\" && exit 1"}}"#
            )]))
            .is_empty()
        );
        assert_eq!(
            suggest_checks(files(&[("pyproject.toml", "[tool.pytest.ini_options]")])),
            vec!["pytest"]
        );
        assert_eq!(
            suggest_checks(files(&[("go.mod", "module x")])),
            vec!["go test ./..."]
        );
        assert!(suggest_checks(files(&[])).is_empty());
    }

    #[test]
    fn a_big_file_that_grew_300_lines_or_more_is_named() {
        let grow = |path: &str, added: usize, removed: usize| {
            let mut diff = format!(
                "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,1 +1,1 @@\n"
            );
            diff.push_str(&"-old\n".repeat(removed));
            diff.push_str(&"+new\n".repeat(added));
            diff
        };
        let diff = [
            grow("src/big.rs", 340, 20),
            grow("src/small.rs", 900, 0),
            grow("src/slow.rs", 299, 0),
            grow("src/also_big.rs", 300, 0),
        ]
        .concat();
        let now = |path: &str| match path {
            "src/big.rs" => Some(4_320),
            "src/small.rs" => Some(950),
            "src/slow.rs" => Some(5_000),
            "src/also_big.rs" => Some(1_300),
            _ => None,
        };
        assert_eq!(
            big_files(&diff, now),
            [
                BigFile {
                    path: "src/big.rs".into(),
                    before: 4_000,
                    after: 4_320
                },
                BigFile {
                    path: "src/also_big.rs".into(),
                    before: 1_000,
                    after: 1_300
                },
            ]
        );
        assert!(big_files(&grow("gone.rs", 400, 0), |_| None).is_empty());
    }

    #[test]
    fn markdown_states_what_legate_ran() {
        let proof = Proof {
            change_id: "a1b2c3d4".into(),
            job_id: None,
            request: "Add a --name flag\nand a test".into(),
            built_at: 0,
            files: 3,
            insertions: 41,
            deletions: 8,
            checks_state: ChecksState::Done,
            checks: vec![ProofCheck {
                command: "cargo test".into(),
                code: Some(0),
                duration_ms: 38_200,
                output_tail: "test result: ok".into(),
                timed_out: false,
            }],
            guard: TestGuard::default(),
            big_files: Vec::new(),
            writer: None,
            diff_hash: 0,
            review: None,
        };
        assert!(proof.checks_passed());
        let md = proof.markdown();
        assert!(md.contains("**Asked:** Add a --name flag and a test"));
        assert!(md.contains("3 files +41 −8"));
        assert!(md.contains("✓ `cargo test`: passed, run by Legate in 38 s"));
        assert!(md.contains("no test was changed or skipped"));
        assert!(!md.contains("Big files"));
        let proof = Proof {
            big_files: vec![BigFile {
                path: "src/big.rs".into(),
                before: 4_000,
                after: 4_320,
            }],
            ..proof
        };
        assert!(
            proof
                .markdown()
                .contains("- **Big files:** `src/big.rs` grew from 4000 to 4320 lines (+320)\n")
        );
    }
}
