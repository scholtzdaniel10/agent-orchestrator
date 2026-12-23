//! The worktree gate, a direct lead chat, and a shell tab, against a fake Ollama.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use legate_app::{AppEvent, AppHandle, AppOptions, JobAccess, JobType, TerminalKind};
use legate_core::{JobStatus, ProviderId, Settings};
use legate_providers::{Bin, ClaudeAdapter, CursorAdapter};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::Notify;

struct Server {
    url: String,
    gate: Arc<Notify>,
    held_request: Arc<Notify>,
}

async fn serve(hold_first: bool) -> Server {
    let gate = Arc::new(Notify::new());
    let held_request = Arc::new(Notify::new());
    let state = Arc::new(ChatState {
        hold_first,
        held: AtomicBool::new(false),
        gate: Arc::clone(&gate),
        held_request: held_request.clone(),
    });
    let app = Router::new()
        .route(
            "/api/version",
            get(|| async { Json(json!({"version": "0.9.0"})) }),
        )
        .route(
            "/api/tags",
            get(|| async { Json(json!({"models": [{"name": "coder-agent"}]})) }),
        )
        .route("/api/chat", post(chat))
        .with_state(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Server {
        url: format!("http://127.0.0.1:{port}"),
        gate,
        held_request,
    }
}

struct ChatState {
    hold_first: bool,
    held: AtomicBool,
    gate: Arc<Notify>,
    held_request: Arc<Notify>,
}

async fn chat(State(state): State<Arc<ChatState>>, body: Bytes) -> Json<Value> {
    let text = String::from_utf8_lossy(&body);
    let writing = text.contains("write_file") && !text.contains("Tool result:");
    if state.hold_first && !state.held.swap(true, Ordering::SeqCst) {
        state.held_request.notify_one();
        state.gate.notified().await;
    }
    if text.contains("You are reviewing a change") {
        let answer = json!({
            "thought": "review",
            "tool": "final_answer",
            "args": {"answer": "Looks right.\nVERDICT: LGTM"}
        });
        return Json(json!({
            "model": "coder-agent",
            "message": {"role": "assistant", "content": answer.to_string()},
            "done": true
        }));
    }
    let content = if writing {
        r#"{"thought":"write","tool":"write_file","args":{"path":"hello.txt","text":"hello from local\n"}}"#
    } else {
        r#"{"thought":"done","tool":"final_answer","args":{"answer":"hello from local"}}"#
    };
    Json(json!({
        "model": "coder-agent",
        "message": {"role": "assistant", "content": content},
        "done": true
    }))
}

struct Fixture {
    data: PathBuf,
    repo: PathBuf,
    worktrees: PathBuf,
    other: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("legate-app-{}", uuid::Uuid::new_v4()));
        let fixture = Self {
            data: root.join("data"),
            repo: root.join("repo"),
            worktrees: root.join("wt"),
            other: root.join("other"),
        };
        std::fs::create_dir_all(&fixture.data).unwrap();
        std::fs::create_dir_all(&fixture.repo).unwrap();
        std::fs::create_dir_all(&fixture.worktrees).unwrap();
        std::fs::create_dir_all(&fixture.other).unwrap();
        git(&fixture.repo, &["init", "-b", "main"]);
        git(&fixture.repo, &["config", "user.email", "test@example.com"]);
        git(&fixture.repo, &["config", "user.name", "Test"]);
        git(&fixture.repo, &["config", "core.autocrlf", "false"]);
        std::fs::write(fixture.repo.join("README.md"), "seed\n").unwrap();
        git(&fixture.repo, &["add", "README.md"]);
        git(&fixture.repo, &["commit", "-m", "init"]);
        fixture
    }

    fn write_settings(&self, url: &str) {
        let mut settings = Settings::open(self.data.join("settings.json"));
        settings
            .set_prefs(&json!({
                "localUrl": url,
                "localModel": "coder-agent",
                "usageCheck": false
            }))
            .unwrap();
        let projects = vec![
            self.repo.to_string_lossy().into_owned(),
            self.other.to_string_lossy().into_owned(),
        ];
        // `set_project` records the folder and keeps it in the project list.
        settings.set_project(&projects[0]).unwrap();
        let mut raw: Value = serde_json::from_str(
            &std::fs::read_to_string(self.data.join("settings.json")).unwrap(),
        )
        .unwrap();
        raw["projects"] = json!(projects);
        std::fs::write(
            self.data.join("settings.json"),
            serde_json::to_string_pretty(&raw).unwrap(),
        )
        .unwrap();
    }

    fn options(&self) -> AppOptions {
        let missing = Bin::new("legate-missing-cli");
        AppOptions {
            quick_start: false,
            data_dir: Some(self.data.clone()),
            project: Some(self.repo.clone()),
            worktrees_dir: Some(self.worktrees.clone()),
            claude: Some(Arc::new(ClaudeAdapter::new(Some(missing.clone())))),
            codex: Some(Arc::new(legate_providers::CodexAdapter::new(Some(
                missing.clone(),
            )))),
            cursor: Some(Arc::new(CursorAdapter::new(Some(missing.clone())))),
            grok: Some(Arc::new(CursorAdapter::new(Some(missing)))),
            local: None,
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let root = self.data.parent().unwrap_or(Path::new("."));
        let _ = std::fs::remove_dir_all(root);
    }
}

fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap_or_else(|err| panic!("git {}: {err}", args.join(" ")));
    assert!(
        output.status.success(),
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
}

async fn wait_done(
    rx: &mut tokio::sync::broadcast::Receiver<AppEvent>,
    id: &str,
) -> legate_core::JobRecord {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(90);
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        if left.is_zero() {
            panic!("timed out waiting for a job update for {id}");
        }
        let event = tokio::time::timeout(left, rx.recv())
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for a job update for {id}"))
            .unwrap_or_else(|_| panic!("event channel closed"));
        let AppEvent::Job(job) = event else {
            continue;
        };
        if job.id != id {
            continue;
        }
        if matches!(job.status, JobStatus::Done | JobStatus::Failed) {
            return job;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn edit_job_runs_on_local_merges_and_drops_the_worktree() {
    let server = serve(false).await;
    let fixture = Fixture::new();
    fixture.write_settings(&server.url);
    let app = AppHandle::start(fixture.options()).await.expect("start");

    let plans = app.list_plans().await.expect("plans");
    let local = plans
        .iter()
        .find(|plan| plan.id == ProviderId::Local)
        .expect("local plan");
    assert!(local.available, "local plan: {local:?}");

    let mut rx = app.subscribe();
    let submitted = app
        .submit_job(
            JobType::Debugging,
            "Write hello.txt",
            None,
            Some(JobAccess::Edit),
            None,
        )
        .await
        .expect("submit");
    let finished = wait_done(&mut rx, &submitted.id).await;
    assert_eq!(
        finished.status,
        JobStatus::Done,
        "provider {:?} error {:?} output {}",
        finished.provider,
        finished.error,
        finished.output
    );
    assert_eq!(finished.provider, Some(ProviderId::Local));

    let change_id = finished.change.clone().expect("job change id");
    // A job update also refreshes the change list, and that git read can hold
    // the worktree index for a moment. Ask again until the new file is counted.
    let mut change = None;
    for _ in 0..20 {
        let changes = app.list_changes().await.expect("changes");
        if let Some(found) = changes.into_iter().find(|item| item.id == change_id)
            && !found.files.is_empty()
            && found.insertions > 0
        {
            change = Some(found);
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let change = change.unwrap_or_else(|| panic!("change {change_id} never listed a file"));
    let folder = PathBuf::from(&change.path);

    let merged = app.merge_change(&change_id).await.expect("merge");
    assert!(merged.ok, "{}", merged.message);
    assert!(!folder.exists(), "worktree still at {}", folder.display());
    let staged = Command::new("git")
        .args(["diff", "--cached", "--name-only"])
        .current_dir(&fixture.repo)
        .output()
        .unwrap();
    let names = String::from_utf8_lossy(&staged.stdout);
    assert!(
        names
            .lines()
            .any(|line| line.replace('\\', "/") == "hello.txt"),
        "staged names: {names}"
    );

    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn switching_projects_keeps_a_running_job_in_its_original_project() {
    let server = serve(true).await;
    let fixture = Fixture::new();
    fixture.write_settings(&server.url);
    let app = AppHandle::start(fixture.options()).await.expect("start");
    let mut rx = app.subscribe();
    let job = app
        .submit_job(
            JobType::Debugging,
            "Write hello.txt",
            Some(ProviderId::Local),
            Some(JobAccess::Edit),
            None,
        )
        .await
        .expect("submit");
    let switched = app
        .switch_project(fixture.other.to_string_lossy().as_ref())
        .await
        .expect("switch while a worker runs");
    assert_eq!(switched.path, fixture.other.to_string_lossy());
    assert!(app.list_jobs().await.expect("other jobs").is_empty());
    app.switch_project(fixture.repo.to_string_lossy().as_ref())
        .await
        .expect("return");
    server.gate.notify_one();
    let finished = wait_done(&mut rx, &job.id).await;
    assert_eq!(finished.status, JobStatus::Done, "{:?}", finished.error);
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_lead_offers_the_commands_its_clis_listed_before() {
    let fixture = Fixture::new();
    fixture.write_settings("http://127.0.0.1:9");
    let path = fixture.data.join("settings.json");
    let mut raw: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    raw["leadCommands"] = json!({
        "claude": ["review", "superpowers:brainstorming"],
        "cursor": ["review", "tidy"]
    });
    std::fs::write(&path, serde_json::to_string_pretty(&raw).unwrap()).unwrap();
    let app = AppHandle::start(fixture.options()).await.expect("start");
    assert_eq!(
        app.lead_commands().await.expect("commands"),
        vec!["review", "superpowers:brainstorming", "tidy"]
    );
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn lead_chat_to_local_streams_messages() {
    let server = serve(false).await;
    let fixture = Fixture::new();
    fixture.write_settings(&server.url);
    let app = AppHandle::start(fixture.options()).await.expect("start");
    app.reset_lead(Some(ProviderId::Local))
        .await
        .expect("reset lead");
    let mut rx = app.subscribe();
    let message = app.send_lead("Say hello").await.expect("send");
    let mut streamed = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(50), rx.recv()).await {
            Ok(Ok(AppEvent::Lead { message, .. })) => {
                if message.text.contains("hello from local") {
                    streamed = true;
                    break;
                }
            }
            Ok(Err(_)) => break,
            Err(_) if streamed => break,
            _ => {}
        }
    }
    assert!(
        streamed,
        "lead reply was {:?} and no streamed update contained the answer",
        message.text
    );
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn shell_terminal_echoes_on_subscribe() {
    let server = serve(false).await;
    let fixture = Fixture::new();
    fixture.write_settings(&server.url);
    let app = AppHandle::start(fixture.options()).await.expect("start");
    let mut rx = app.subscribe();
    let info = app
        .open_terminal(TerminalKind::Shell, 80.0, 24.0, None, None)
        .await
        .expect("open shell");
    let mut echoed = String::new();
    let mut answered_cursor = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(200), rx.recv()).await {
            Ok(Ok(AppEvent::TerminalData { id, data })) if id == info.id => {
                echoed.push_str(&data);
                // ConPTY's startup query can span output chunks; answer it once.
                if !answered_cursor && echoed.contains("\u{1b}[6n") {
                    app.write_terminal(&info.id, "\u{1b}[1;1R", 1)
                        .await
                        .expect("answer cursor query");
                    answered_cursor = true;
                }
                if echoed.contains("legate-shell-ok") {
                    break;
                }
            }
            Ok(Err(_)) => break,
            Err(_) => {}
            _ => {}
        }
    }
    let snapshot = app.terminal_snapshot(&info.id).await.unwrap_or_default();
    let listed = app.list_terminals().await.unwrap_or_default();
    assert!(
        echoed.contains("legate-shell-ok"),
        "terminal {} output was {echoed:?}; snapshot {snapshot:?}; terminals {listed:?}",
        info.id
    );
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn lead_reply_survives_project_switch_and_does_not_mix_histories() {
    let server = serve(true).await;
    let fixture = Fixture::new();
    fixture.write_settings(&server.url);
    let app = AppHandle::start(fixture.options()).await.expect("start");
    app.reset_lead(Some(ProviderId::Local))
        .await
        .expect("direct A");
    let mut events = app.subscribe();
    let sender = app.clone();
    let first = tokio::spawn(async move { sender.send_lead("Message from project A").await });
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(AppEvent::Lead { message, .. }) = events.recv().await
                && message.status == legate_core::LeadStatus::Streaming
            {
                break;
            }
        }
    })
    .await
    .expect("A is streaming");
    tokio::time::timeout(Duration::from_secs(5), server.held_request.notified())
        .await
        .expect("A request is held before B starts");
    app.switch_project(fixture.other.to_string_lossy().as_ref())
        .await
        .expect("switch to B while A streams");
    assert!(
        app.list_lead_messages()
            .await
            .expect("B history")
            .is_empty()
    );
    app.reset_lead(Some(ProviderId::Local))
        .await
        .expect("direct B");
    app.send_lead("Message from project B")
        .await
        .expect("B can chat independently");
    assert!(
        !first.is_finished(),
        "A is still waiting on its original response"
    );
    server.gate.notify_one();
    first
        .await
        .expect("join A")
        .expect("A finishes in background");
    let second = app.list_lead_messages().await.expect("B stays visible");
    assert!(second.iter().any(|m| m.text == "Message from project B"));
    assert!(!second.iter().any(|m| m.text == "Message from project A"));
    app.switch_project(fixture.repo.to_string_lossy().as_ref())
        .await
        .expect("back to A");
    let first = app.list_lead_messages().await.expect("A restored");
    assert!(first.iter().any(|m| m.text == "Message from project A"));
    assert!(!first.iter().any(|m| m.text == "Message from project B"));
    assert!(
        !first
            .iter()
            .any(|m| m.status == legate_core::LeadStatus::Streaming)
    );
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn project_terminal_listing_keeps_other_project_sessions_available_to_popouts() {
    let server = serve(false).await;
    let fixture = Fixture::new();
    fixture.write_settings(&server.url);
    let app = AppHandle::start(fixture.options()).await.expect("start");
    let terminal = app
        .open_terminal(TerminalKind::Shell, 80.0, 24.0, None, None)
        .await
        .expect("A shell");
    app.switch_project(fixture.other.to_string_lossy().as_ref())
        .await
        .expect("B");
    assert!(app.list_project_terminals().await.unwrap().is_empty());
    assert!(
        app.list_terminals()
            .await
            .unwrap()
            .iter()
            .any(|term| term.id == terminal.id)
    );
    app.switch_project(fixture.repo.to_string_lossy().as_ref())
        .await
        .expect("A");
    assert!(
        app.list_project_terminals()
            .await
            .unwrap()
            .iter()
            .any(|term| term.id == terminal.id)
    );
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn context_commands_refuse_bad_names_and_slugs() {
    let server = serve(false).await;
    let fixture = Fixture::new();
    fixture.write_settings(&server.url);
    let app = AppHandle::start(fixture.options()).await.expect("start");
    for name in ["../x", "a", "a/b/c", "-a/b", "a b/c", "./b", "a/.."] {
        assert!(app.context_link(name, false).await.is_err(), "{name}");
        assert!(app.context_unlink(name).await.is_err(), "{name}");
        assert!(app.context_make_default(name).await.is_err(), "{name}");
    }
    for slug in ["../x", "a/b", "", "Up", ".."] {
        assert!(app.context_undo("m1", slug).await.is_err(), "{slug}");
    }
    let folder = |name: &str| {
        let dir = fixture.data.join("folders").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        dir.to_string_lossy().into_owned()
    };
    let missing = legate_core::ProjectContextSettings {
        folders: vec![fixture.data.join("nope").to_string_lossy().into_owned()],
        ..Default::default()
    };
    assert!(app.context_set_project(missing).await.is_err());
    let many = legate_core::ProjectContextSettings {
        folders: (0..11).map(|i| folder(&format!("f{i}"))).collect(),
        ..Default::default()
    };
    assert!(app.context_set_project(many).await.is_err());
    let unlinked = legate_core::ProjectContextSettings {
        repo: Some("acme/notes".to_string()),
        ..Default::default()
    };
    assert!(app.context_set_project(unlinked).await.is_err());
    app.shutdown().await;
}

/// Asks for the change list until `done` accepts the change's proof.
async fn wait_proof(
    app: &AppHandle,
    change_id: &str,
    done: impl Fn(&legate_core::Proof) -> bool,
) -> legate_core::Proof {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(90);
    loop {
        let changes = app.list_changes().await.expect("changes");
        if let Some(proof) = changes
            .into_iter()
            .find(|item| item.id == change_id)
            .and_then(|item| item.proof)
            && done(&proof)
        {
            return proof;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "proof for {change_id} never finished"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edit_job_gets_a_proof_legate_ran_and_a_deleted_test_is_flagged() {
    let server = serve(false).await;
    let fixture = Fixture::new();
    std::fs::create_dir_all(fixture.repo.join("tests")).unwrap();
    std::fs::write(
        fixture.repo.join("tests/greeting_test.rs"),
        "#[test]\nfn hi() {}\n",
    )
    .unwrap();
    std::fs::write(fixture.repo.join("notes.txt"), "a note\n".repeat(1_200)).unwrap();
    git(&fixture.repo, &["add", "tests", "notes.txt"]);
    git(&fixture.repo, &["commit", "-m", "a test and a big file"]);
    fixture.write_settings(&server.url);
    let app = AppHandle::start(fixture.options()).await.expect("start");
    // One check that passes and one that fails, both without a toolchain.
    app.set_project_checks(vec![
        "git --version".to_string(),
        "git no-such-command".to_string(),
    ])
    .await
    .expect("set checks");

    let mut rx = app.subscribe();
    let submitted = app
        .submit_job(
            JobType::Debugging,
            "Write hello.txt",
            None,
            Some(JobAccess::Edit),
            None,
        )
        .await
        .expect("submit");
    let finished = wait_done(&mut rx, &submitted.id).await;
    assert_eq!(finished.status, JobStatus::Done, "{:?}", finished.error);
    let change_id = finished.change.clone().expect("job change id");

    let proof = wait_proof(&app, &change_id, |proof| {
        proof.checks_state == legate_core::ChecksState::Done
    })
    .await;
    assert_eq!(proof.request, "Write hello.txt");
    assert_eq!(proof.job_id.as_deref(), Some(submitted.id.as_str()));
    assert_eq!(proof.checks.len(), 2);
    assert!(proof.checks[0].passed(), "{:?}", proof.checks[0]);
    assert!(!proof.checks[1].passed(), "{:?}", proof.checks[1]);
    assert!(!proof.checks_passed());
    assert!(!proof.guard.flagged(), "{:?}", proof.guard);
    assert!(proof.big_files.is_empty());

    // Plant what a reward-hacking agent does: delete the test, then ask for the proof again.
    let folder = PathBuf::from(&proof_folder(&app, &change_id).await);
    std::fs::remove_file(folder.join("tests/greeting_test.rs")).unwrap();
    // And grow the big file by 350 lines.
    let mut notes = std::fs::read_to_string(folder.join("notes.txt")).unwrap();
    notes.push_str(&"another note\n".repeat(350));
    std::fs::write(folder.join("notes.txt"), notes).unwrap();
    app.prove_change(change_id.clone()).await.expect("prove");
    let proof = wait_proof(&app, &change_id, |proof| {
        proof.checks_state == legate_core::ChecksState::Done && proof.guard.flagged()
    })
    .await;
    assert_eq!(proof.guard.deleted, vec!["tests/greeting_test.rs"]);
    assert_eq!(
        proof.big_files,
        [legate_core::BigFile {
            path: "notes.txt".into(),
            before: 1_200,
            after: 1_550
        }]
    );
    assert!(proof.markdown().contains("**Big files:** `notes.txt`"));
    assert_eq!(
        proof.request, "Write hello.txt",
        "a rebuild keeps the request"
    );
    assert!(proof.markdown().contains("1 test file deleted"));

    let merged = app.merge_change(&change_id).await.expect("merge");
    assert!(merged.ok, "{}", merged.message);
    let gone = app.list_changes().await.expect("changes");
    assert!(gone.iter().all(|item| item.id != change_id));

    app.shutdown().await;
}

async fn proof_folder(app: &AppHandle, change_id: &str) -> String {
    app.list_changes()
        .await
        .expect("changes")
        .into_iter()
        .find(|item| item.id == change_id)
        .map(|item| item.path)
        .expect("change listed")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_opinion_comes_from_another_vendor_read_only() {
    let server = serve(false).await;
    let fixture = Fixture::new();
    fixture.write_settings(&server.url);
    let app = AppHandle::start(fixture.options()).await.expect("start");

    let mut rx = app.subscribe();
    let submitted = app
        .submit_job(
            JobType::Debugging,
            "Write hello.txt",
            None,
            Some(JobAccess::Edit),
            None,
        )
        .await
        .expect("submit");
    let finished = wait_done(&mut rx, &submitted.id).await;
    assert_eq!(finished.status, JobStatus::Done, "{:?}", finished.error);
    let change_id = finished.change.clone().expect("job change id");
    let proof = wait_proof(&app, &change_id, |proof| {
        proof.checks_state != legate_core::ChecksState::Running
    })
    .await;
    assert_eq!(proof.writer, Some(ProviderId::Local));

    // Local wrote it and Local is the only plan signed in: no other vendor to ask.
    let refused = app.request_review(change_id.clone()).await;
    assert!(
        refused
            .as_ref()
            .is_err_and(|err| err.to_string().contains("another vendor")),
        "{refused:?}"
    );

    // Say Claude wrote it; now Local is another vendor and reviews it.
    let db = rusqlite::Connection::open(fixture.data.join("orchestrator.sqlite")).unwrap();
    let mut stored = proof.clone();
    stored.writer = Some(ProviderId::Claude);
    db.execute(
        "UPDATE proofs SET data = ?1 WHERE change_id = ?2",
        rusqlite::params![serde_json::to_string(&stored).unwrap(), change_id],
    )
    .unwrap();
    drop(db);
    let reviewer = app.request_review(change_id.clone()).await.expect("review");
    assert_eq!(reviewer, ProviderId::Local);

    let proof = wait_proof(&app, &change_id, |proof| {
        proof
            .review
            .as_ref()
            .is_some_and(|review| review.state != legate_core::ReviewState::Running)
    })
    .await;
    let review = proof.review.clone().expect("review");
    assert_eq!(review.state, legate_core::ReviewState::Done, "{review:?}");
    assert!(review.lgtm, "{review:?}");
    assert_eq!(review.text, "Looks right.");
    assert!(!proof.review_outdated());
    assert!(proof.markdown().contains("Local found nothing to fix"));

    let jobs = app.list_jobs().await.expect("jobs");
    let job = jobs
        .iter()
        .find(|job| job.id == review.job_id)
        .expect("review job listed");
    assert_eq!(job.job_type, JobType::Review);
    assert_eq!(job.access, Some(JobAccess::Read));
    assert_eq!(job.change, None, "a review never gets a worktree");

    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_spare_job_waits_and_stays_after_the_app_restarts() {
    let server = serve(false).await;
    let fixture = Fixture::new();
    fixture.write_settings(&server.url);
    let app = AppHandle::start(fixture.options()).await.expect("start");
    let held = app
        .submit_spare_job(JobType::Review, "tidy the docs", None, None, None)
        .await
        .expect("submit");
    assert_eq!(held.status, JobStatus::Queued);
    assert!(held.when_spare());
    assert_eq!(held.reason.as_deref(), Some("waiting for spare allowance"));
    assert!(
        app.submit_spare_job(JobType::Review, " ", None, None, None)
            .await
            .is_err()
    );
    app.shutdown().await;

    let again = AppHandle::start(fixture.options()).await.expect("restart");
    let jobs = again.list_jobs().await.expect("jobs");
    let kept = jobs.iter().find(|job| job.id == held.id).expect("kept");
    assert_eq!(kept.status, JobStatus::Queued, "{:?}", kept.error);
    assert!(kept.when_spare());
    again.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_leads_effort_is_saved_per_plan_and_checked() {
    let server = serve(false).await;
    let fixture = Fixture::new();
    fixture.write_settings(&server.url);
    let app = AppHandle::start(fixture.options()).await.expect("start");
    assert_eq!(app.get_lead_effort(ProviderId::Claude).await.unwrap(), None);
    app.set_lead_effort(ProviderId::Claude, Some("xhigh".into()))
        .await
        .unwrap();
    assert_eq!(
        app.get_lead_effort(ProviderId::Claude)
            .await
            .unwrap()
            .as_deref(),
        Some("xhigh")
    );
    assert_eq!(app.get_lead_effort(ProviderId::Codex).await.unwrap(), None);
    assert!(
        app.set_lead_effort(ProviderId::Claude, Some("--max".into()))
            .await
            .is_err()
    );
    assert!(
        app.list_efforts(ProviderId::Cursor)
            .await
            .unwrap()
            .is_empty()
    );
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_quick_start_opens_while_a_plan_is_still_being_checked() {
    let server = serve(false).await;
    let fixture = Fixture::new();
    fixture.write_settings(&server.url);
    let first = AppHandle::start(fixture.options()).await.expect("start");
    first.shutdown().await;

    // From now on the plan's check does not get an answer until the gate opens.
    let (gate, held) = tokio::sync::watch::channel(false);
    let slow = Router::new().fallback(move || {
        let mut held = held.clone();
        async move {
            let _ = held.wait_for(|open| *open).await;
        }
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("addr"));
    tokio::spawn(async move {
        let _ = axum::serve(listener, slow).await;
    });
    fixture.write_settings(&url);

    let mut options = fixture.options();
    options.quick_start = true;
    let started = std::time::Instant::now();
    let app = AppHandle::start(options).await.expect("quick start");
    println!("quick start took {:?}", started.elapsed());
    let local = |plans: Vec<legate_core::PlanStatus>| {
        plans
            .into_iter()
            .find(|plan| plan.id == ProviderId::Local)
            .expect("local plan")
            .available
    };
    assert!(
        local(app.list_plans().await.expect("plans")),
        "the last start knew this plan"
    );
    let mut rx = app.subscribe();
    gate.send(true).expect("the slow server listens");
    let checked = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let AppEvent::Plans(plans) = rx.recv().await.expect("event") {
                break plans;
            }
        }
    })
    .await
    .expect("the background check reports");
    assert!(!local(checked), "an empty answer is not a working server");
    app.shutdown().await;
}
