use std::path::Path;

use legate_core::LeadMode;
use legate_providers::{
    AgentEvent, BridgeInfo, ClaudeAdapter, InteractiveCommand, InteractiveOptions, JobAccess,
    LEAD_NOTE, LEGATE_NOTE, LimitError, ProviderAdapter, RunOptions, StepPhase, StepTool,
    orchestrator_mcp_path,
};

use super::support::{self, Running};

const PROMPT: &str = "say \"hello\"\n100% |& done >";

fn adapter(args: &[&str]) -> ClaudeAdapter {
    ClaudeAdapter::new(Some(support::fake(args)))
}

fn no_note(spec: InteractiveCommand) -> InteractiveCommand {
    InteractiveCommand {
        command: spec.command,
        args: support::without_note(&spec.args),
        env: spec.env,
    }
}

async fn args_no_note(adapter: &ClaudeAdapter, cwd: &Path, opts: &RunOptions) -> Vec<String> {
    let mut running = Running {
        handle: adapter.run("job-1", "hello", cwd, opts),
    };
    support::without_note(&support::cli_args(&mut running.handle).await)
}

fn bridge(tools: &[&str]) -> BridgeInfo {
    BridgeInfo {
        url: "http://127.0.0.1:9/mcp".to_string(),
        token: "secret-token".to_string(),
        tools: tools.iter().map(|tool| (*tool).to_string()).collect(),
    }
}

#[test]
fn claude_plain_parses_init_text_usage_and_result() {
    let adapter = ClaudeAdapter::new(None);
    let events = support::events_of(|line| adapter.parse_events(line), "claude-plain.ndjson");
    assert_eq!(
        events,
        support::expect_events(
            r#"[
              {"kind":"init","sessionId":"00000000-0000-4000-8000-000000000103","model":"claude-opus-5-5"},
              {"kind":"text","text":"ok"},
              {"kind":"step","id":"msg_fixture0109","phase":"end","tool":"say","title":"ok","detail":"ok"},
              {"kind":"usage","utilization":0.41,"resetsAt":1791118800,"windows":[
                {"name":"five_hour","utilization":0.24,"resetsAt":1790848800},
                {"name":"seven_day","utilization":0.41,"resetsAt":1791118800}
              ]},
              {"kind":"result","ok":true,"text":"ok","sessionId":"00000000-0000-4000-8000-000000000103","durationMs":6515,"costUsd":0.1355346,"tokens":6}
            ]"#
        )
    );
}

#[test]
fn claude_tool_yields_ordered_read_steps_then_the_answer() {
    let adapter = ClaudeAdapter::new(None);
    let raw = support::fixture_text("claude-tool.ndjson");
    let tool_line = raw
        .split('\n')
        .find(|line| line.contains("\"tool_use\""))
        .expect("tool line");
    match adapter.parse_event(tool_line) {
        Some(AgentEvent::Step {
            phase: StepPhase::Start,
            tool: StepTool::Read,
            title,
            ..
        }) => assert_eq!(title, "Read /work/example/hello.txt"),
        other => panic!("tool line parsed as {other:?}"),
    }
    let events = support::events_of(|line| adapter.parse_events(line), "claude-tool.ndjson");
    assert_eq!(
        events,
        support::expect_events(
            r#"[
              {"kind":"init","sessionId":"00000000-0000-4000-8000-00000000010d","model":"claude-opus-5-5"},
              {"kind":"step","id":"toolu_fixture0118","phase":"start","tool":"read","title":"Read hello.txt"},
              {"kind":"usage","utilization":0.41,"resetsAt":1791118800,"windows":[
                {"name":"five_hour","utilization":0.25,"resetsAt":1790848800},
                {"name":"seven_day","utilization":0.41,"resetsAt":1791118800}
              ]},
              {"kind":"step","id":"toolu_fixture0118","phase":"end","tool":"read","title":"Read hello.txt","ok":true,"detail":"1\thello fixture\n2\t"},
              {"kind":"text","text":"It says \"hello fixture\"."},
              {"kind":"step","id":"msg_fixture011a","phase":"end","tool":"say","title":"It says \"hello fixture\".","detail":"It says \"hello fixture\"."},
              {"kind":"result","ok":true,"text":"It says \"hello fixture\".","sessionId":"00000000-0000-4000-8000-00000000010d","durationMs":5780,"costUsd":0.16763240000000001,"tokens":137}
            ]"#
        )
    );
}

#[test]
fn claude_init_carries_the_commands_and_skills_the_cli_lists() {
    let adapter = ClaudeAdapter::new(None);
    let events = adapter.parse_events(
        &serde_json::json!({
            "type": "system",
            "subtype": "init",
            "session_id": "sess-commands",
            "cwd": "/work/example",
            "model": "claude-opus-5-5",
            "slash_commands": ["review", "superpowers:brainstorming"]
        })
        .to_string(),
    );
    assert_eq!(
        events,
        vec![AgentEvent::Init {
            session_id: "sess-commands".into(),
            model: Some("claude-opus-5-5".into()),
            commands: vec!["review".into(), "superpowers:brainstorming".into()],
        }]
    );
}

#[test]
fn claude_edit_and_write_steps_count_lines_from_the_tool_input() {
    let adapter = ClaudeAdapter::new(None);
    adapter.parse_events(
        &serde_json::json!({
            "type": "system",
            "subtype": "init",
            "session_id": "sess-edit",
            "cwd": "/work/example",
            "model": "claude-opus-5-5"
        })
        .to_string(),
    );
    let edit_start = adapter.parse_events(
        &serde_json::json!({
            "type": "assistant",
            "session_id": "sess-edit",
            "message": {
                "content": [{
                    "type": "tool_use",
                    "id": "toolu_edit",
                    "name": "Edit",
                    "input": {
                        "file_path": "/work/example/src/app.ts",
                        "old_string": "a\n",
                        "new_string": "a\nb\nc\n"
                    }
                }]
            }
        })
        .to_string(),
    );
    assert_eq!(
        edit_start,
        support::expect_events(
            r#"[{"kind":"step","id":"toolu_edit","phase":"start","tool":"edit","title":"Edited src/app.ts","edit":{"path":"src/app.ts","added":3,"removed":1}}]"#
        )
    );
    let write_start = adapter.parse_events(
        &serde_json::json!({
            "type": "assistant",
            "session_id": "sess-edit",
            "message": {
                "content": [{
                    "type": "tool_use",
                    "id": "toolu_write",
                    "name": "Write",
                    "input": { "file_path": "/work/example/notes.txt", "content": "one\ntwo\n" }
                }]
            }
        })
        .to_string(),
    );
    match write_start.first() {
        Some(AgentEvent::Step {
            tool: StepTool::Edit,
            title,
            edit: Some(edit),
            ..
        }) => {
            assert_eq!(title, "Edited notes.txt");
            assert_eq!(edit.path, "notes.txt");
            assert_eq!(edit.added, 2);
            assert_eq!(edit.removed, 0);
        }
        other => panic!("{other:?}"),
    }
    let unknown = adapter.parse_events(
        &serde_json::json!({
            "type": "assistant",
            "session_id": "sess-edit",
            "message": {
                "content": [{ "type": "tool_use", "id": "toolu_x", "name": "MysteryTool", "input": {} }]
            }
        })
        .to_string(),
    );
    assert_eq!(
        unknown,
        support::expect_events(
            r#"[{"kind":"step","id":"toolu_x","phase":"start","tool":"other","title":"MysteryTool"}]"#
        )
    );
}

#[test]
fn claude_limit_synthetic_yields_a_limit_event() {
    let adapter = ClaudeAdapter::new(None);
    let events = support::events_of(
        |line| adapter.parse_events(line),
        "claude-limit.synthetic.ndjson",
    );
    assert_eq!(
        events,
        support::expect_events(
            r#"[
              {"kind":"init","sessionId":"00000000-0000-4000-8000-000000000001","model":"claude-opus-5-5"},
              {"kind":"limit","resetsAt":1790848800,"message":"rate limit rejected"},
              {"kind":"limit","message":"rate_limit"},
              {"kind":"limit","message":"5-hour limit reached - resets 2pm"}
            ]"#
        )
    );
    assert!(adapter.is_limit_error(LimitError::Event(&events[1])));
}

#[test]
fn parse_event_returns_none_for_garbage_without_throwing() {
    let adapter = ClaudeAdapter::new(None);
    for line in [
        "",
        "   ",
        "not-json",
        "{",
        "null",
        "[]",
        r#"{"type":"commands_changed"}"#,
    ] {
        assert!(adapter.parse_event(line).is_none(), "{line}");
    }
    let allowed = serde_json::json!({
        "type": "rate_limit_event",
        "rate_limit_info": { "status": "allowed" }
    })
    .to_string();
    assert!(adapter.parse_event(&allowed).is_none());
}

#[test]
fn is_limit_error_matches_limit_text_and_ignores_unrelated_errors() {
    let adapter = ClaudeAdapter::new(None);
    assert!(adapter.is_limit_error(LimitError::Text("Claude AI usage limit reached")));
    assert!(!adapter.is_limit_error(LimitError::Text("network timeout")));
}

#[tokio::test]
async fn run_replays_a_fixture_and_passes_the_prompt_on_stdin() {
    let dir = support::Temp::new("ao-claude");
    let fixture = support::path_text(&support::fixture("claude-plain.ndjson"));
    let adapter = adapter(&["replay", &fixture]);
    let mut running = Running {
        handle: adapter.run("job-1", PROMPT, dir.path(), &RunOptions::default()),
    };
    let (events, exit) = support::collect(&mut running.handle).await;
    assert_eq!(
        events,
        support::events_of(|line| adapter.parse_events(line), "claude-plain.ndjson")
    );
    assert_eq!(exit.code, Some(0));
    assert!(!exit.unreadable);
    assert_eq!(exit.stderr, PROMPT);
}

#[tokio::test]
async fn kill_stops_a_hung_cli() {
    let dir = support::Temp::new("ao-claude-kill");
    let adapter = adapter(&["hang"]);
    let mut running = Running {
        handle: adapter.run("k", "x", dir.path(), &RunOptions::default()),
    };
    let first = support::timeout(running.handle.events.recv(), 3000).await;
    assert!(matches!(first, Some(AgentEvent::Init { .. })), "{first:?}");
    running.handle.kill();
    let exit = support::timeout(running.handle.exit(), 5000).await;
    assert_ne!(exit.code, Some(0));
    running.handle.kill();
}

#[tokio::test]
async fn run_args_cover_no_opts_resume_bridge_and_both() {
    let root = support::Temp::new("ao-claude-opts");
    let adapter = adapter(&["argv"]);
    let url = "http://127.0.0.1:9/mcp";
    let token = "secret-token";
    let bridge = bridge(&["send_job", "get_result"]);
    let start = ["-p", "--output-format", "stream-json", "--verbose"];
    let strict = "--strict-mcp-config";
    let base = [
        start.as_slice(),
        &[
            "--disallowedTools",
            "Bash,PowerShell,Edit,Write,NotebookEdit",
            strict,
        ],
    ]
    .concat();
    let editing = [
        start.as_slice(),
        &["--disallowedTools", "Bash,PowerShell", strict],
    ]
    .concat();
    let expected_config = format!(
        r#"{{"mcpServers":{{"orchestrator":{{"type":"http","url":"{url}","headers":{{"Authorization":"Bearer {token}"}}}}}}}}"#
    );
    let mcp = |cwd: &Path| -> Vec<String> {
        // The config lives in Legate's temp folder, never in the run's folder.
        assert!(!cwd.join("orchestrator-mcp.json").exists());
        vec![
            "--mcp-config".to_string(),
            support::path_text(&orchestrator_mcp_path(&bridge)),
            "--allowedTools".to_string(),
            "mcp__orchestrator__send_job,mcp__orchestrator__get_result".to_string(),
        ]
    };
    let owned = |args: &[&str]| {
        args.iter()
            .map(|arg| (*arg).to_string())
            .collect::<Vec<_>>()
    };

    let plain = root.join("plain");
    let resume_dir = root.join("resume");
    support::mkdir(&plain);
    support::mkdir(&resume_dir);
    assert_eq!(
        args_no_note(&adapter, &plain, &RunOptions::default()).await,
        owned(&base)
    );
    assert!(!plain.join("orchestrator-mcp.json").exists());

    assert_eq!(
        args_no_note(
            &adapter,
            &resume_dir,
            &RunOptions {
                resume: Some("sess-1".to_string()),
                ..RunOptions::default()
            }
        )
        .await,
        [owned(&base), owned(&["--resume", "sess-1"])].concat()
    );
    assert!(!resume_dir.join("orchestrator-mcp.json").exists());

    let bridged = root.join("bridged");
    assert_eq!(
        args_no_note(
            &adapter,
            &bridged,
            &RunOptions {
                bridge: Some(bridge.clone()),
                ..RunOptions::default()
            }
        )
        .await,
        [owned(&start), mcp(&bridged)].concat()
    );
    assert_eq!(
        support::read(&orchestrator_mcp_path(&bridge)),
        expected_config
    );

    let both = root.join("both");
    assert_eq!(
        args_no_note(
            &adapter,
            &both,
            &RunOptions {
                resume: Some("sess-2".to_string()),
                bridge: Some(bridge.clone()),
                ..RunOptions::default()
            }
        )
        .await,
        [owned(&start), owned(&["--resume", "sess-2"]), mcp(&both)].concat()
    );
    assert_eq!(
        support::read(&orchestrator_mcp_path(&bridge)),
        expected_config
    );

    let model_dir = root.join("model");
    support::mkdir(&model_dir);
    assert_eq!(
        args_no_note(
            &adapter,
            &model_dir,
            &RunOptions {
                model: Some("opus".to_string()),
                ..RunOptions::default()
            }
        )
        .await,
        [owned(&base), owned(&["--model", "opus"])].concat()
    );

    let effort_dir = root.join("effort");
    support::mkdir(&effort_dir);
    assert_eq!(
        args_no_note(
            &adapter,
            &effort_dir,
            &RunOptions {
                model: Some("opus".to_string()),
                effort: Some("xhigh".to_string()),
                ..RunOptions::default()
            }
        )
        .await,
        [
            owned(&base),
            owned(&["--model", "opus", "--effort", "xhigh"])
        ]
        .concat()
    );
    assert_eq!(
        args_no_note(
            &adapter,
            &plain,
            &RunOptions {
                model: Some(String::new()),
                ..RunOptions::default()
            }
        )
        .await,
        owned(&base)
    );

    assert_eq!(
        args_no_note(
            &adapter,
            &plain,
            &RunOptions {
                access: Some(JobAccess::Edit),
                auto: Some(true),
                ..RunOptions::default()
            }
        )
        .await,
        [
            start.as_slice(),
            &["--strict-mcp-config", "--permission-mode", "auto"]
        ]
        .concat()
    );

    let all = root.join("all");
    assert_eq!(
        args_no_note(
            &adapter,
            &all,
            &RunOptions {
                resume: Some("sess-3".to_string()),
                bridge: Some(bridge.clone()),
                model: Some("opus".to_string()),
                ..RunOptions::default()
            }
        )
        .await,
        [
            owned(&start),
            owned(&["--resume", "sess-3"]),
            mcp(&all),
            owned(&["--model", "opus"]),
        ]
        .concat()
    );

    let reading = root.join("reading");
    assert_eq!(
        args_no_note(
            &adapter,
            &reading,
            &RunOptions {
                bridge: Some(bridge.clone()),
                read_dirs: Some(vec!["/work/project".to_string()]),
                ..RunOptions::default()
            }
        )
        .await,
        [
            owned(&start),
            owned(&["--add-dir", "/work/project"]),
            vec![
                "--mcp-config".to_string(),
                support::path_text(&orchestrator_mcp_path(&bridge)),
                "--allowedTools".to_string(),
                "mcp__orchestrator__send_job,mcp__orchestrator__get_result,Read,Grep,Glob"
                    .to_string(),
            ],
        ]
        .concat()
    );

    let edit_dir = root.join("edit");
    support::mkdir(&edit_dir);
    assert_eq!(
        args_no_note(
            &adapter,
            &edit_dir,
            &RunOptions {
                access: Some(JobAccess::Read),
                ..RunOptions::default()
            }
        )
        .await,
        owned(&base)
    );
    let editing_args = [
        owned(&editing),
        owned(&["--permission-mode", "acceptEdits"]),
    ]
    .concat();
    assert_eq!(
        args_no_note(
            &adapter,
            &edit_dir,
            &RunOptions {
                edit: Some(true),
                ..RunOptions::default()
            }
        )
        .await,
        editing_args
    );
    assert_eq!(
        args_no_note(
            &adapter,
            &edit_dir,
            &RunOptions {
                access: Some(JobAccess::Edit),
                ..RunOptions::default()
            }
        )
        .await,
        [
            owned(&editing),
            owned(&["--permission-mode", "acceptEdits"])
        ]
        .concat()
    );
    assert_eq!(
        args_no_note(
            &adapter,
            &edit_dir,
            &RunOptions {
                edit: Some(true),
                resume: Some("sess-e".to_string()),
                model: Some("opus".to_string()),
                ..RunOptions::default()
            }
        )
        .await,
        [
            owned(&editing),
            owned(&[
                "--permission-mode",
                "acceptEdits",
                "--resume",
                "sess-e",
                "--model",
                "opus"
            ]),
        ]
        .concat()
    );
    let full = [
        owned(&start),
        owned(&[strict, "--permission-mode", "bypassPermissions"]),
    ]
    .concat();
    assert_eq!(
        args_no_note(
            &adapter,
            &edit_dir,
            &RunOptions {
                access: Some(JobAccess::Full),
                ..RunOptions::default()
            }
        )
        .await,
        full.clone()
    );
    assert!(!full.iter().any(|arg| arg == "--disallowedTools"));
    assert_eq!(
        args_no_note(
            &adapter,
            &edit_dir,
            &RunOptions {
                access: Some(JobAccess::Full),
                resume: Some("sess-f".to_string()),
                model: Some("opus".to_string()),
                ..RunOptions::default()
            }
        )
        .await,
        [full, owned(&["--resume", "sess-f", "--model", "opus"])].concat()
    );
    assert_eq!(
        args_no_note(
            &adapter,
            &bridged,
            &RunOptions {
                access: Some(JobAccess::Edit),
                bridge: Some(bridge.clone()),
                ..RunOptions::default()
            }
        )
        .await,
        [owned(&start), mcp(&bridged)].concat()
    );
}

#[tokio::test]
async fn list_models_offers_each_family_by_short_name_and_exact_version() {
    let adapter = ClaudeAdapter::new(Some(support::fake(&[])));
    let ids: Vec<_> = adapter
        .list_models()
        .await
        .into_iter()
        .map(|option| option.id)
        .collect();
    assert_eq!(
        ids,
        [
            "opus",
            "claude-opus-5-6",
            "claude-opus-5-5",
            "claude-opus-5",
            "sonnet",
            "claude-sonnet-5-6",
            "claude-sonnet-5-5",
            "claude-sonnet-5",
            "haiku",
            "claude-haiku-5-5",
            "fable",
            "claude-fable-5-2",
            "claude-fable-5-1",
        ]
    );
    assert_eq!(
        ids.len(),
        ids.iter().collect::<std::collections::BTreeSet<_>>().len()
    );
}

#[test]
fn interactive_applies_the_lead_mode() {
    let adapter = ClaudeAdapter::new(Some(legate_providers::Bin::new("claude")));
    let opts = |mode| InteractiveOptions {
        mode,
        ..InteractiveOptions::default()
    };
    assert_eq!(
        no_note(adapter.interactive(&opts(LeadMode::Auto))).args,
        ["--permission-mode", "auto"]
    );
    assert_eq!(
        no_note(adapter.interactive(&opts(LeadMode::Legit))).args,
        [
            "--permission-mode",
            "bypassPermissions",
            "--settings",
            r#"{"skipDangerousModePermissionPrompt":true}"#,
        ]
    );
}

#[tokio::test]
async fn legit_lead_runs_with_every_tool_and_skips_the_bypass_prompt() {
    let root = support::Temp::new("ao-claude-legit");
    let args = args_no_note(
        &adapter(&["argv"]),
        &root.join("lead"),
        &RunOptions {
            bridge: Some(bridge(&["propose_jobs"])),
            access: Some(JobAccess::Full),
            ..RunOptions::default()
        },
    )
    .await;
    assert!(args.iter().all(|arg| arg != "--strict-mcp-config"));
    assert!(args.iter().all(|arg| arg != "--allowedTools"));
    assert!(args.windows(4).any(|args| {
        args == [
            "--permission-mode",
            "bypassPermissions",
            "--settings",
            r#"{"skipDangerousModePermissionPrompt":true}"#,
        ]
    }));
}

#[test]
fn interactive_is_the_resolved_binary_with_no_p() {
    let plain = ClaudeAdapter::new(Some(legate_providers::Bin::new("claude.exe")));
    assert_eq!(
        no_note(plain.interactive(&InteractiveOptions::default())),
        InteractiveCommand {
            command: "claude.exe".to_string(),
            args: Vec::new(),
            env: None,
        }
    );
    assert_eq!(
        no_note(plain.interactive(&InteractiveOptions {
            model: Some("opus".to_string()),
            ..InteractiveOptions::default()
        })),
        InteractiveCommand {
            command: "claude.exe".to_string(),
            args: vec!["--model".to_string(), "opus".to_string()],
            env: None,
        }
    );
    let wrapped = ClaudeAdapter::new(Some(legate_providers::Bin::with_args(
        "node.exe",
        ["cli.js"],
    )));
    assert_eq!(
        no_note(wrapped.interactive(&InteractiveOptions::default())),
        InteractiveCommand {
            command: "node.exe".to_string(),
            args: vec!["cli.js".to_string()],
            env: None,
        }
    );
    assert_eq!(
        no_note(wrapped.interactive(&InteractiveOptions {
            model: Some("sonnet".to_string()),
            ..InteractiveOptions::default()
        })),
        InteractiveCommand {
            command: "node.exe".to_string(),
            args: vec![
                "cli.js".to_string(),
                "--model".to_string(),
                "sonnet".to_string()
            ],
            env: None,
        }
    );
    assert_eq!(
        no_note(plain.interactive(&InteractiveOptions {
            model: Some("opus".to_string()),
            prompt: Some("fix the login".to_string()),
            ..InteractiveOptions::default()
        })),
        InteractiveCommand {
            command: "claude.exe".to_string(),
            args: vec![
                "--model".to_string(),
                "opus".to_string(),
                "fix the login".to_string()
            ],
            env: None,
        }
    );
    assert_eq!(
        no_note(wrapped.interactive(&InteractiveOptions {
            session_id: Some("sess-1".to_string()),
            model: Some("sonnet".to_string()),
            prompt: Some("fix the login".to_string()),
            ..InteractiveOptions::default()
        })),
        InteractiveCommand {
            command: "node.exe".to_string(),
            args: vec![
                "cli.js".to_string(),
                "--session-id".to_string(),
                "sess-1".to_string(),
                "--model".to_string(),
                "sonnet".to_string(),
                "fix the login".to_string(),
            ],
            env: None,
        }
    );
    assert_eq!(
        no_note(plain.interactive(&InteractiveOptions {
            resume: Some("sess-2".to_string()),
            prompt: Some("fix the login".to_string()),
            ..InteractiveOptions::default()
        })),
        InteractiveCommand {
            command: "claude.exe".to_string(),
            args: vec!["--resume".to_string(), "sess-2".to_string()],
            env: None,
        }
    );
}

#[tokio::test]
async fn unknown_format_fixture_is_unreadable_and_has_no_result_event() {
    let dir = support::Temp::new("ao-claude-unknown");
    let fixture = support::path_text(&support::fixture("claude-unknown-format.synthetic.ndjson"));
    let adapter = adapter(&["replay", &fixture]);
    for line in support::fixture_text("claude-unknown-format.synthetic.ndjson").split('\n') {
        if !line.trim().is_empty() {
            assert!(adapter.parse_event(line.trim()).is_none(), "{line}");
        }
    }
    let mut running = Running {
        handle: adapter.run("u", "hi", dir.path(), &RunOptions::default()),
    };
    let (events, exit) = support::collect(&mut running.handle).await;
    assert!(
        events
            .iter()
            .all(|event| !matches!(event, AgentEvent::Result { .. }))
    );
    assert_eq!(exit.code, Some(0));
    assert!(exit.unreadable);
}

#[tokio::test]
async fn is_installed_and_version_share_one_version_call() {
    let dir = support::Temp::new("ao-claude-ver");
    let counter = support::path_text(&dir.join("count.txt"));
    let adapter = adapter(&["version", &counter, "2.1.292 (Claude Code)"]);
    assert!(adapter.is_installed().await);
    assert_eq!(adapter.version().await.as_deref(), Some("2.1.292"));
    assert_eq!(support::read(&dir.join("count.txt")), "1");
    assert!(adapter.is_installed().await);
    assert_eq!(adapter.version().await.as_deref(), Some("2.1.292"));
    assert_eq!(support::read(&dir.join("count.txt")), "2");
}

#[tokio::test]
async fn missing_cli_resolves_exit_and_ends_events() {
    let dir = support::Temp::new("ao-claude-missing");
    let missing = dir.join("missing-cli.exe");
    let adapter = ClaudeAdapter::new(Some(legate_providers::Bin::new(support::path_text(
        &missing,
    ))));
    let mut running = Running {
        handle: adapter.run("m", "hi", dir.path(), &RunOptions::default()),
    };
    let (events, exit) = support::collect(&mut running.handle).await;
    assert!(events.is_empty());
    assert_eq!(exit.code, None);
    assert!(!exit.stderr.is_empty());
}

#[tokio::test]
async fn skills_workers_get_worker_plugins_and_the_lead_gets_lead_plugins() {
    let root = support::Temp::new("ao-claude-plugins");
    let adapter = adapter(&["argv"]);
    adapter.set_plugins(legate_providers::AgentPlugins {
        lead: vec!["L1".to_string(), "L2".to_string()],
        worker: vec!["W1".to_string()],
    });
    let bridge = bridge(&["send_job"]);
    support::mkdir(&root.join("w"));
    let mut worker = Running {
        handle: adapter.run("job-p", "hello", &root.join("w"), &RunOptions::default()),
    };
    let worker_args = support::cli_args(&mut worker.handle).await;
    let tail = |args: &[String]| {
        let at = args
            .iter()
            .position(|arg| arg == "--plugin-dir")
            .expect("plugin");
        args[at..].to_vec()
    };
    assert_eq!(
        tail(&worker_args),
        vec!["--plugin-dir".to_string(), "W1".to_string()]
    );
    let mut lead = Running {
        handle: adapter.run(
            "job-p",
            "hello",
            &root.join("l"),
            &RunOptions {
                bridge: Some(bridge),
                ..RunOptions::default()
            },
        ),
    };
    let lead_args = support::cli_args(&mut lead.handle).await;
    assert_eq!(
        tail(&lead_args),
        vec![
            "--plugin-dir".to_string(),
            "L1".to_string(),
            "--plugin-dir".to_string(),
            "L2".to_string(),
        ]
    );
    let session = adapter
        .interactive(&InteractiveOptions {
            prompt: Some("fix it".to_string()),
            ..InteractiveOptions::default()
        })
        .args;
    assert_eq!(
        tail(&session),
        vec![
            "--plugin-dir".to_string(),
            "W1".to_string(),
            "fix it".to_string()
        ]
    );
}

#[tokio::test]
async fn the_lead_loads_your_own_setup_with_the_job_tools_on_top() {
    let root = support::Temp::new("ao-claude-own-setup");
    let lead = |auto: Option<bool>| RunOptions {
        bridge: Some(bridge(&["propose_jobs"])),
        auto,
        ..RunOptions::default()
    };
    for auto in [None, Some(true)] {
        let args = args_no_note(&adapter(&["argv"]), &root.join("lead"), &lead(auto)).await;
        assert!(args.iter().all(|arg| arg != "--strict-mcp-config"));
        assert!(args.iter().all(|arg| arg != "--setting-sources"));
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--allowedTools", "mcp__orchestrator__propose_jobs"])
        );
        assert_eq!(
            args.windows(2)
                .any(|pair| pair == ["--permission-mode", "auto"]),
            auto == Some(true)
        );
    }
}

#[tokio::test]
async fn a_lead_is_told_to_start_agents_only_through_legate_and_a_worker_is_not() {
    let root = support::Temp::new("ao-claude-lead-note");
    let claude = adapter(&["argv"]);
    let note = |args: Vec<String>| {
        let at = args
            .iter()
            .position(|arg| arg == "--append-system-prompt")
            .expect("note flag");
        args[at + 1].clone()
    };
    let lead = RunOptions {
        bridge: Some(bridge(&["propose_jobs"])),
        ..RunOptions::default()
    };
    let mut lead_run = Running {
        handle: claude.run("job-1", "hello", &root.join("lead"), &lead),
    };
    assert_eq!(
        note(support::cli_args(&mut lead_run.handle).await),
        format!("{LEGATE_NOTE}\n\n{LEAD_NOTE}")
    );
    let mut worker_run = Running {
        handle: claude.run("job-2", "hello", root.path(), &RunOptions::default()),
    };
    assert_eq!(
        note(support::cli_args(&mut worker_run.handle).await),
        LEGATE_NOTE
    );
}

#[tokio::test]
async fn a_manual_lead_asks_the_person_through_the_approve_tool() {
    let root = support::Temp::new("ao-claude-approve");
    let run = |auto: Option<bool>, tools: &[&str]| RunOptions {
        bridge: Some(bridge(tools)),
        auto,
        ..RunOptions::default()
    };
    let prompt_tool = ["--permission-prompt-tool", "mcp__orchestrator__approve"];
    let manual = args_no_note(
        &adapter(&["argv"]),
        &root.join("manual"),
        &run(None, &["propose_jobs", "approve"]),
    )
    .await;
    assert!(manual.windows(2).any(|pair| pair == prompt_tool));
    let auto = args_no_note(
        &adapter(&["argv"]),
        &root.join("auto"),
        &run(Some(true), &["propose_jobs", "approve"]),
    )
    .await;
    assert!(!auto.windows(2).any(|pair| pair == prompt_tool));
    let without = args_no_note(
        &adapter(&["argv"]),
        &root.join("without"),
        &run(None, &["propose_jobs"]),
    )
    .await;
    assert!(without.iter().all(|arg| arg != "--permission-prompt-tool"));
}

#[tokio::test]
async fn a_worker_with_a_screen_gets_only_the_screen_server_and_its_tools() {
    let root = support::Temp::new("ao-claude-screen");
    let adapter = adapter(&["argv"]);
    let screen = BridgeInfo {
        url: "http://127.0.0.1:7/mcp".to_string(),
        token: "screen-token".to_string(),
        tools: vec![
            "computer".to_string(),
            "browser".to_string(),
            "screen".to_string(),
        ],
    };
    let config = support::path_text(&legate_providers::mcp::claude_config_path(
        legate_providers::computer::SERVER,
        &screen,
    ));
    let read = screen_args(
        &adapter,
        root.path(),
        &RunOptions {
            computer: Some(screen.clone()),
            ..RunOptions::default()
        },
    )
    .await;
    let at = read
        .iter()
        .position(|arg| arg == "--mcp-config")
        .expect("--mcp-config");
    assert_eq!(read[at + 1], config);
    assert!(
        read.contains(&"--strict-mcp-config".to_string()),
        "nothing but the screen"
    );
    let allowed = read
        .iter()
        .position(|arg| arg == "--allowedTools")
        .expect("--allowedTools");
    assert_eq!(
        read[allowed + 1],
        "mcp__computer__computer,mcp__computer__browser,mcp__computer__screen"
    );
    let full = screen_args(
        &adapter,
        root.path(),
        &RunOptions {
            computer: Some(screen),
            access: Some(JobAccess::Full),
            ..RunOptions::default()
        },
    )
    .await;
    assert!(full.contains(&"--mcp-config".to_string()));
    let note = read
        .iter()
        .position(|arg| arg == "--append-system-prompt")
        .unwrap();
    assert!(
        read[note + 1].ends_with(legate_providers::computer::NOTE),
        "the worker hears about its screen"
    );
    assert!(
        !full.contains(&"--allowedTools".to_string()),
        "full access needs no list"
    );
}

#[tokio::test]
async fn a_worker_gets_legates_code_tools_beside_its_screen_in_one_allow_list() {
    let root = support::Temp::new("ao-claude-tools");
    let adapter = adapter(&["argv"]);
    let screen = BridgeInfo {
        url: "http://127.0.0.1:7/mcp".to_string(),
        token: "screen-token".to_string(),
        tools: vec!["computer".to_string()],
    };
    let tools = BridgeInfo {
        url: "http://127.0.0.1:8/mcp".to_string(),
        token: "tools-token".to_string(),
        tools: vec!["outline".to_string(), "read_symbol".to_string()],
    };
    let args = screen_args(
        &adapter,
        root.path(),
        &RunOptions {
            computer: Some(screen.clone()),
            tools: Some(tools.clone()),
            ..RunOptions::default()
        },
    )
    .await;
    let configs: Vec<String> = args
        .windows(2)
        .filter(|pair| pair[0] == "--mcp-config")
        .map(|pair| pair[1].clone())
        .collect();
    let tools_config =
        legate_providers::mcp::claude_config_path(legate_providers::toolkit::SERVER, &tools);
    assert_eq!(
        configs,
        [
            support::path_text(&legate_providers::mcp::claude_config_path(
                legate_providers::computer::SERVER,
                &screen
            )),
            support::path_text(&tools_config),
        ]
    );
    let written = std::fs::read_to_string(&tools_config).unwrap();
    assert!(written.contains("\"legate-tools\"") && written.contains("Bearer tools-token"));
    let allowed: Vec<&String> = args
        .windows(2)
        .filter(|pair| pair[0] == "--allowedTools")
        .map(|pair| &pair[1])
        .collect();
    assert_eq!(
        allowed,
        ["mcp__computer__computer,mcp__legate-tools__outline,mcp__legate-tools__read_symbol"]
    );
    let note = args
        .iter()
        .position(|arg| arg == "--append-system-prompt")
        .unwrap();
    assert!(args[note + 1].ends_with(legate_providers::toolkit::NOTE));
}

/// A screen adds to the Legate note, so read the arguments as they are.
async fn screen_args(adapter: &ClaudeAdapter, cwd: &Path, opts: &RunOptions) -> Vec<String> {
    let mut running = Running {
        handle: adapter.run("job-1", "hello", cwd, opts),
    };
    support::cli_args(&mut running.handle).await
}
fn context_note() -> legate_core::ContextNote {
    legate_core::ContextNote {
        text:
            "Project context: C:/ctx/projects/shop\n- Decision (decision-vat): Prices include VAT"
                .to_string(),
        dir: "C:/ctx/projects/shop".to_string(),
        extra: vec!["C:/specs".to_string()],
    }
}

fn value_after(args: &[String], flag: &str) -> String {
    let at = args.iter().position(|arg| arg == flag).expect("flag");
    args[at + 1].clone()
}

#[tokio::test]
async fn claude_worker_with_context_gets_the_note_and_the_context_dir() {
    let root = support::Temp::new("ao-claude-context");
    let opts = RunOptions {
        access: Some(JobAccess::Edit),
        context: Some(context_note()),
        ..RunOptions::default()
    };
    let mut run = Running {
        handle: adapter(&["argv"]).run("job-1", "hello", root.path(), &opts),
    };
    let args = support::cli_args(&mut run.handle).await;
    assert!(
        args.windows(2)
            .any(|pair| pair == ["--add-dir", "C:/ctx/projects/shop"])
    );
    assert!(args.iter().all(|arg| arg != "C:/specs"));
    assert_eq!(
        value_after(&args, "--append-system-prompt"),
        format!("{LEGATE_NOTE}\n\n{}", context_note().text)
    );
}

#[tokio::test]
async fn claude_read_worker_also_reads_the_extra_folders() {
    let root = support::Temp::new("ao-claude-context-read");
    let opts = RunOptions {
        access: Some(JobAccess::Read),
        context: Some(context_note()),
        ..RunOptions::default()
    };
    let mut run = Running {
        handle: adapter(&["argv"]).run("job-1", "hello", root.path(), &opts),
    };
    let args = support::cli_args(&mut run.handle).await;
    assert!(
        args.windows(2)
            .any(|pair| pair == ["--add-dir", "C:/ctx/projects/shop"])
    );
    assert!(
        args.windows(2)
            .any(|pair| pair == ["--add-dir", "C:/specs"])
    );
}

#[test]
fn claude_terminal_note_includes_the_context() {
    let adapter = ClaudeAdapter::new(Some(legate_providers::Bin::new("claude")));
    let command = adapter.interactive(&InteractiveOptions {
        context: Some(context_note()),
        ..InteractiveOptions::default()
    });
    assert_eq!(
        value_after(&command.args, "--append-system-prompt"),
        format!("{LEGATE_NOTE}\n\n{}", context_note().text)
    );
    assert!(
        command
            .args
            .windows(2)
            .any(|pair| pair == ["--add-dir", "C:/ctx/projects/shop"])
    );
}
