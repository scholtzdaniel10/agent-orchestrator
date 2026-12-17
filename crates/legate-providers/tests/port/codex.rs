use super::support;
use legate_providers::{
    AgentEvent, BridgeInfo, CodexAdapter, InteractiveOptions, JobAccess, LEAD_NOTE, LEGATE_NOTE,
    ProviderAdapter, RunOptions,
};

#[tokio::test]
async fn codex_spawns_the_official_protocol_and_forwards_stdin() {
    let temp = support::Temp::new("codex-protocol");
    let path = temp.join("events.ndjson");
    std::fs::write(&path, concat!(
        "{\"type\":\"thread.started\",\"thread_id\":\"codex-test\"}\n",
        "{\"type\":\"item.completed\",\"item\":{\"id\":\"m1\",\"type\":\"agent_message\",\"text\":\"ok\"}}\n",
        "{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":3,\"output_tokens\":2}}\n"
    )).unwrap();
    let file = support::path_text(&path);
    let adapter = CodexAdapter::new(Some(support::fake(&["replay", &file])));
    let mut run = adapter.run(
        "job",
        "reply exactly ok",
        temp.path(),
        &RunOptions::default(),
    );
    let (events, exit) = support::collect(&mut run).await;
    assert_eq!(exit.code, Some(0));
    assert!(!exit.unreadable);
    assert!(exit.stderr.contains("reply exactly ok"));
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Result {
            ok: true,
            tokens: Some(5),
            ..
        }
    )));
}

#[tokio::test]
async fn a_codex_worker_gets_legates_code_tools_with_the_token_off_argv() {
    let temp = support::Temp::new("codex-tools");
    let adapter = CodexAdapter::new(Some(support::fake(&["argv"])));
    let opts = RunOptions {
        tools: Some(BridgeInfo {
            url: "http://127.0.0.1:8/mcp".into(),
            token: "private-tools-token".into(),
            tools: vec!["outline".into()],
        }),
        ..RunOptions::default()
    };
    let mut run = adapter.run("job", "plan", temp.path(), &opts);
    let args = support::cli_args(&mut run).await;
    assert!(args.windows(2).any(|a| a
        == [
            "-c",
            "mcp_servers.legate-tools.url=\"http://127.0.0.1:8/mcp\""
        ]));
    assert!(args.windows(2).any(|a| a
        == [
            "-c",
            "mcp_servers.legate-tools.bearer_token_env_var=\"LEGATE_TOOLS_TOKEN\""
        ]));
    assert!(!args.iter().any(|a| a.contains("private-tools-token")));
}

#[tokio::test]
async fn a_manual_codex_lead_uses_your_sandbox_and_keeps_bridge_token_off_argv() {
    let temp = support::Temp::new("codex-lead");
    let adapter = CodexAdapter::new(Some(support::fake(&["argv"])));
    let opts = RunOptions {
        access: Some(JobAccess::Edit),
        model: Some("test-model".into()),
        effort: Some("xhigh".into()),
        resume: Some("known-thread".into()),
        bridge: Some(BridgeInfo {
            url: "http://127.0.0.1:9/mcp".into(),
            token: "private-bridge-token".into(),
            tools: vec!["get_status".into()],
        }),
        ..RunOptions::default()
    };
    let mut run = adapter.run("job", "plan", temp.path(), &opts);
    let args = support::cli_args(&mut run).await;
    assert!(args.iter().all(|a| a != "--sandbox"));
    assert!(args.iter().any(|a| a == "approval_policy=\"never\""));
    assert!(args.windows(2).any(|a| a == ["--model", "test-model"]));
    assert!(
        args.windows(2)
            .any(|a| a == ["-c", "model_reasoning_effort=\"xhigh\""])
    );
    assert!(args.windows(2).any(|a| a == ["resume", "known-thread"]));
    assert!(args.iter().any(|a| a.contains("LEGATE_MCP_TOKEN")));
    assert!(!args.iter().any(|a| a.contains("private-bridge-token")));
}

#[tokio::test]
async fn a_codex_lead_is_told_to_start_agents_only_through_legate_and_a_worker_is_not() {
    let temp = support::Temp::new("codex-lead-note");
    let path = temp.join("events.ndjson");
    std::fs::write(
        &path,
        "{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":1,\"output_tokens\":1}}\n",
    )
    .unwrap();
    let adapter = CodexAdapter::new(Some(support::fake(&["replay", &support::path_text(&path)])));
    let lead = RunOptions {
        bridge: Some(BridgeInfo {
            url: "http://127.0.0.1:9/mcp".into(),
            token: "t".into(),
            tools: vec!["propose_jobs".into()],
        }),
        ..RunOptions::default()
    };
    let (_, exit) = support::collect(&mut adapter.run("job", "plan", temp.path(), &lead)).await;
    assert!(exit.stderr.contains(LEAD_NOTE));
    let (_, exit) =
        support::collect(&mut adapter.run("job", "plan", temp.path(), &RunOptions::default()))
            .await;
    assert!(exit.stderr.contains("plan"));
    assert!(!exit.stderr.contains(LEAD_NOTE));
}

#[tokio::test]
async fn codex_missing_binary_returns_a_readable_failure() {
    let temp = support::Temp::new("codex-missing");
    let adapter = CodexAdapter::new(Some(legate_providers::Bin::new("legate-no-such-codex")));
    let mut run = adapter.run("job", "hello", temp.path(), &RunOptions::default());
    let (_, exit) = support::collect(&mut run).await;
    assert_eq!(exit.code, None);
    assert!(!exit.stderr.is_empty());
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

#[test]
fn codex_terminal_gets_the_note() {
    let adapter = CodexAdapter::new(Some(legate_providers::Bin::new("codex")));
    let command = adapter.interactive(&InteractiveOptions {
        context: Some(context_note()),
        prompt: Some("go".to_string()),
        ..InteractiveOptions::default()
    });
    let at = command.args.iter().position(|arg| arg == "-c").expect("-c");
    let value = command.args[at + 1]
        .strip_prefix("developer_instructions=")
        .expect("developer_instructions");
    // A JSON string literal is also a valid TOML basic string.
    let note: String = serde_json::from_str(value).expect("quoted");
    assert_eq!(note, format!("{LEGATE_NOTE}\n\n{}", context_note().text));
    assert_eq!(command.args.last().map(String::as_str), Some("go"));
    let plain = adapter.interactive(&InteractiveOptions::default());
    assert!(
        plain
            .args
            .iter()
            .any(|arg| arg.starts_with("developer_instructions="))
    );
}

#[tokio::test]
async fn a_codex_lead_reads_the_context_folders() {
    let temp = support::Temp::new("codex-context");
    let adapter = CodexAdapter::new(Some(support::fake(&["argv"])));
    let opts = RunOptions {
        bridge: Some(BridgeInfo {
            url: "http://127.0.0.1:9/mcp".into(),
            token: "t".into(),
            tools: vec!["get_status".into()],
        }),
        context: Some(context_note()),
        ..RunOptions::default()
    };
    let mut run = adapter.run("job", "plan", temp.path(), &opts);
    let args = support::cli_args(&mut run).await;
    assert!(
        args.windows(2)
            .any(|pair| pair == ["--add-dir", "C:/ctx/projects/shop"])
    );
    assert!(
        args.windows(2)
            .any(|pair| pair == ["--add-dir", "C:/specs"])
    );
}
