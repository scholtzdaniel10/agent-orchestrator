use std::fs;
use std::path::{Path, PathBuf};

use crate::context_repo::ContextGit;
use crate::test_support::{Temp, git_ok, git_text, init_repo};

/// A bare remote with one commit, and two clones of it.
fn remote_and_two_clones(temp: &Temp) -> (PathBuf, PathBuf) {
    let root = temp.path();
    let seed = root.join("seed");
    init_repo(&seed, "notes\n");
    let remote = root.join("remote.git");
    git_ok(root, &["init", "--bare", "-b", "main", "remote.git"]);
    git_ok(
        &seed,
        &["remote", "add", "origin", &remote.to_string_lossy()],
    );
    git_ok(&seed, &["push", "-u", "origin", "main"]);
    let a = clone(root, &remote, "a");
    let b = clone(root, &remote, "b");
    (a, b)
}

fn clone(root: &Path, remote: &Path, name: &str) -> PathBuf {
    git_ok(root, &["clone", &remote.to_string_lossy(), name]);
    let dir = root.join(name);
    git_ok(&dir, &["config", "user.name", "test"]);
    git_ok(&dir, &["config", "user.email", "test@example.invalid"]);
    git_ok(&dir, &["config", "commit.gpgsign", "false"]);
    git_ok(&dir, &["config", "core.autocrlf", "false"]);
    dir
}

fn commits(dir: &Path) -> usize {
    git_text(dir, &["rev-list", "--count", "HEAD"])
        .parse()
        .unwrap_or(0)
}

#[tokio::test]
async fn save_commits_and_pushes_only_when_something_changed() {
    let temp = Temp::new();
    let (a, b) = remote_and_two_clones(&temp);
    let git = ContextGit::new();
    fs::write(a.join("entry.md"), "one\n").expect("write");
    git.save(&a, "Update context for x").await.expect("save");
    let after_first = commits(&a);
    git.save(&a, "Update context for x")
        .await
        .expect("save again");
    assert_eq!(commits(&a), after_first);
    git.pull(&b).await.expect("pull");
    assert_eq!(
        fs::read_to_string(b.join("entry.md")).expect("pulled"),
        "one\n"
    );
    assert_eq!(
        git_text(&b, &["log", "-1", "--format=%s"]),
        "Update context for x"
    );
}

#[tokio::test]
async fn save_after_a_rejected_push_rebases_and_pushes() {
    let temp = Temp::new();
    let (a, b) = remote_and_two_clones(&temp);
    let git = ContextGit::new();
    fs::write(a.join("a.md"), "a\n").expect("write");
    git.save(&a, "from a").await.expect("save a");
    fs::write(b.join("b.md"), "b\n").expect("write");
    git.save(&b, "from b").await.expect("save b");
    git.pull(&a).await.expect("pull");
    assert!(a.join("b.md").exists() && a.join("a.md").exists());
}

#[tokio::test]
async fn save_aborts_a_conflicting_rebase_and_keeps_the_local_commit() {
    let temp = Temp::new();
    let (a, b) = remote_and_two_clones(&temp);
    let git = ContextGit::new();
    fs::write(a.join("notes.txt"), "from a\n").expect("write");
    git.save(&a, "from a").await.expect("save a");
    fs::write(b.join("notes.txt"), "from b\n").expect("write");
    assert!(git.save(&b, "from b").await.is_err());
    let git_dir = b.join(".git");
    assert!(!git_dir.join("rebase-merge").exists() && !git_dir.join("rebase-apply").exists());
    assert_eq!(git_text(&b, &["log", "-1", "--format=%s"]), "from b");
    assert_eq!(
        fs::read_to_string(b.join("notes.txt")).expect("read"),
        "from b\n"
    );
}

#[tokio::test]
async fn pull_without_an_upstream_is_a_no_op() {
    let temp = Temp::new();
    let dir = temp.path().join("solo");
    init_repo(&dir, "x\n");
    ContextGit::new()
        .pull(&dir)
        .await
        .expect("no upstream is fine");
}

#[tokio::test]
async fn project_files_uses_blob_ids_and_skips_secrets() {
    let temp = Temp::new();
    let dir = temp.path().join("project");
    init_repo(&dir, "x\n");
    fs::write(dir.join("README.md"), "# Shop\n").expect("write");
    fs::create_dir_all(dir.join("src")).expect("mkdir");
    fs::write(dir.join("src/main.rs"), "fn main() {}\n").expect("write");
    git_ok(&dir, &["add", "README.md", "src/main.rs"]);
    git_ok(&dir, &["commit", "-m", "readme"]);
    fs::write(dir.join(".env"), "KEY=1\n").expect("write");
    fs::create_dir_all(dir.join("docs")).expect("mkdir");
    fs::write(dir.join("docs/plan.md"), "plan\n").expect("write");
    let files = ContextGit::new().project_files(&dir).await;
    let readme = git_text(&dir, &["rev-parse", ":README.md"]);
    let plan = git_text(&dir, &["hash-object", "docs/plan.md"]);
    assert_eq!(
        files,
        [
            ("README.md".to_string(), readme),
            ("docs/plan.md".to_string(), plan),
            (
                "notes.txt".to_string(),
                git_text(&dir, &["rev-parse", ":notes.txt"])
            ),
        ]
    );
}

#[tokio::test]
async fn folder_files_walks_and_skips_build_folders() {
    let temp = Temp::new();
    let dir = temp.path().join("notes");
    fs::create_dir_all(dir.join("shop/node_modules/x")).expect("mkdir");
    fs::write(dir.join("shop/node_modules/x/README.md"), "x\n").expect("write");
    fs::write(dir.join("shop/architecture.md"), "arch\n").expect("write");
    fs::write(dir.join("shop/secret-keys.md"), "no\n").expect("write");
    fs::write(dir.join("photo.png"), "png\n").expect("write");
    let files = ContextGit::new().folder_files(&dir).await;
    assert_eq!(files.len(), 1);
    let (path, hash) = &files[0];
    assert_eq!(Path::new(path), dir.join("shop").join("architecture.md"));
    assert_eq!(
        hash,
        &git_text(temp.path(), &["hash-object", "notes/shop/architecture.md"])
    );
}
