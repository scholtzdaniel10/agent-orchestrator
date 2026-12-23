//! Official Codex CLI, authenticated with the person's ChatGPT account.
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use legate_core::{
    AgentEvent, FileEdit, JobAccess, ModelOption, ProviderId, RunOptions, StepPhase, StepTool,
    UsageWindow,
};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

use crate::adapter::{
    Bin, InteractiveCommand, InteractiveOptions, LimitError, ProviderAdapter, RunHandle,
};
use crate::edit_size::{cap_detail, first_line};
use crate::process::{self, VersionCache};
use crate::util::lock;

pub struct CodexAdapter {
    bin: Bin,
    version: VersionCache,
    parse_state: Mutex<ParseState>,
}

#[derive(Default)]
struct ParseState {
    session: Option<String>,
}

impl CodexAdapter {
    pub fn new(bin: Option<Bin>) -> Self {
        Self {
            bin: bin.unwrap_or_else(resolve_bin),
            version: VersionCache::new(),
            parse_state: Mutex::new(ParseState::default()),
        }
    }

    pub fn parse_events(&self, line: &str) -> Vec<AgentEvent> {
        parse_line(line, &mut lock(&self.parse_state))
    }

    pub async fn list_models(&self) -> Vec<ModelOption> {
        let Some(value) = models_cache().await else {
            return Vec::new();
        };
        value["models"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|model| model["hidden"].as_bool() != Some(true))
            .filter_map(|model| {
                let id = model["slug"].as_str()?;
                Some(ModelOption {
                    id: id.into(),
                    label: model["display_name"].as_str().unwrap_or(id).into(),
                })
            })
            .collect()
    }

    /// The effort levels the CLI's cached models support.
    pub async fn list_efforts(&self) -> Vec<String> {
        models_cache()
            .await
            .map(|value| efforts_in_cache(&value))
            .unwrap_or_default()
    }

    /// The plan's 5-hour and weekly windows, asked from `codex app-server`. Runs no turn.
    pub async fn rate_limits(&self) -> Result<Vec<UsageWindow>, String> {
        let mut cmd = tokio::process::Command::new(&self.bin.command);
        cmd.args(&self.bin.args)
            .arg("app-server")
            .env_clear()
            .envs(codex_env())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        process::hide_window(&mut cmd);
        let mut child = cmd.spawn().map_err(|err| err.to_string())?;
        let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err("codex app-server has no pipes".into());
        };
        // Stdin stays open until the answer comes: the server quits on EOF.
        let ask = concat!(
            r#"{"method":"initialize","id":0,"params":{"clientInfo":{"name":"legate","title":"Legate","version":"0"}}}"#,
            "\n",
            r#"{"method":"initialized"}"#,
            "\n",
            r#"{"method":"account/rateLimits/read","id":1}"#,
            "\n",
        );
        stdin
            .write_all(ask.as_bytes())
            .await
            .map_err(|err| err.to_string())?;
        let mut lines = tokio::io::BufReader::new(stdout).lines();
        let answer = tokio::time::timeout(std::time::Duration::from_secs(20), async {
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(message) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if message["id"].as_i64() == Some(1) {
                    return Some(message);
                }
            }
            None
        })
        .await;
        let _ = child.start_kill();
        match answer {
            Err(_) => Err("Codex took too long to report its usage.".into()),
            Ok(None) => Err("Codex closed before reporting its usage.".into()),
            Ok(Some(message)) => match message["error"]["message"].as_str() {
                Some(error) => Err(error.into()),
                None => Ok(rate_limit_windows(&message["result"])),
            },
        }
    }

    pub fn interactive(&self, opts: &InteractiveOptions) -> InteractiveCommand {
        let mut args = self.bin.args.clone();
        if let Some(model) = &opts.model {
            args.extend(["--model".into(), model.clone()]);
        }
        // Codex has no flag that appends to the system prompt; `developer_instructions` is the
        // config key for it. ponytail: this replaces one set in the person's own config.toml
        // for the session; merge theirs in if anyone sets one.
        let note = crate::note::legate_note(false, opts.context.as_ref());
        args.extend([
            "-c".into(),
            format!("developer_instructions={}", toml_string(&note)),
        ]);
        if let Some(session) = &opts.resume {
            args.extend(["resume".into(), session.clone()]);
        }
        if let Some(prompt) = &opts.prompt {
            args.push(prompt.clone());
        }
        InteractiveCommand {
            command: self.bin.command.clone(),
            args,
            env: Some(codex_env()),
        }
    }
}

#[async_trait]
impl ProviderAdapter for CodexAdapter {
    fn id(&self) -> ProviderId {
        ProviderId::Codex
    }
    async fn is_installed(&self) -> bool {
        self.version.installed(&self.bin).await
    }
    async fn version(&self) -> Option<String> {
        crate::versions::parse_cli_version(self.id(), &self.version.stdout(&self.bin).await)
    }
    async fn is_signed_in(&self) -> bool {
        let result = process::run_captured(&self.bin, &["login".into(), "status".into()]).await;
        chatgpt_login(result.code, &result.stdout, &result.stderr)
    }
    fn run(&self, _job_id: &str, prompt: &str, cwd: &Path, opts: &RunOptions) -> RunHandle {
        let state = Arc::new(Mutex::new(ParseState::default()));
        let mut env = codex_env();
        if let Some(bridge) = &opts.bridge {
            env.insert("LEGATE_MCP_TOKEN".into(), bridge.token.clone());
        }
        let screen = opts.computer.as_ref().filter(|_| opts.bridge.is_none());
        if let Some(screen) = screen {
            env.insert(
                crate::computer::CODEX_TOKEN_ENV.into(),
                screen.token.clone(),
            );
        }
        let tools = opts.tools.as_ref().filter(|_| opts.bridge.is_none());
        if let Some(tools) = tools {
            env.insert(crate::toolkit::CODEX_TOKEN_ENV.into(), tools.token.clone());
        }
        let mut prompt = prompt.to_string();
        if screen.is_some() {
            prompt = format!("{prompt}\n\n{}", crate::computer::NOTE);
        }
        if tools.is_some() {
            prompt = format!("{prompt}\n\n{}", crate::toolkit::NOTE);
        }
        process::spawn_cli(process::SpawnSpec {
            bin: self.bin.clone(),
            args: run_args(opts),
            prompt: format!(
                "{}\n\n{prompt}",
                crate::note::legate_note(opts.bridge.is_some(), opts.context.as_ref())
            ),
            cwd: cwd.to_path_buf(),
            env: Some(env),
            parse: Arc::new(move |line| parse_line(line, &mut lock(&state))),
            cleanup: None,
        })
    }
    fn parse_event(&self, line: &str) -> Option<AgentEvent> {
        self.parse_events(line).into_iter().next()
    }
    fn is_limit_error(&self, error: LimitError<'_>) -> bool {
        match error {
            LimitError::Event(event) => matches!(event, AgentEvent::Limit { .. }),
            LimitError::Text(text) => is_limit(text),
        }
    }
}

fn resolve_bin() -> Bin {
    if cfg!(windows) {
        if let Some(path) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path) {
                let exe = dir.join("codex.exe");
                if exe.is_file() {
                    return Bin::new(exe.to_string_lossy());
                }
            }
        }
        if let Some(appdata) = std::env::var_os("APPDATA") {
            let script = std::path::PathBuf::from(appdata)
                .join("npm/node_modules/@openai/codex/bin/codex.js");
            if script.is_file() {
                return Bin::with_args("node", [script.to_string_lossy().to_string()]);
            }
        }
    }
    Bin::new("codex")
}
/// `result.rateLimits` from `account/rateLimits/read`, named the way Claude's windows are.
fn rate_limit_windows(result: &Value) -> Vec<UsageWindow> {
    ["primary", "secondary"]
        .iter()
        .filter_map(|key| {
            let window = &result["rateLimits"][key];
            let name = match window["windowDurationMins"].as_i64()? {
                240..=360 => "five_hour",
                9_000..=11_000 => "seven_day",
                _ => return None,
            };
            Some(UsageWindow {
                name: name.into(),
                utilization: window["usedPercent"].as_f64()? / 100.0,
                resets_at: window["resetsAt"].as_i64(),
            })
        })
        .collect()
}

fn codex_env() -> BTreeMap<String, String> {
    subscription_env(std::env::vars().collect())
}
fn subscription_env(source: BTreeMap<String, String>) -> BTreeMap<String, String> {
    source
        .into_iter()
        .filter(|(key, _)| {
            !matches!(
                key.to_ascii_uppercase().as_str(),
                "OPENAI_API_KEY" | "CODEX_API_KEY" | "CODEX_THREAD_ID"
            )
        })
        .collect()
}
fn chatgpt_login(code: Option<i32>, stdout: &str, stderr: &str) -> bool {
    code == Some(0)
        && format!("{stdout}\n{stderr}")
            .to_lowercase()
            .contains("chatgpt")
}
/// A TOML basic string: a JSON string literal is one, since serde_json never writes `\/`.
fn toml_string(text: &str) -> String {
    serde_json::Value::String(text.to_string()).to_string()
}

fn run_args(opts: &RunOptions) -> Vec<String> {
    // A Lead (a bridged run) loads the person's own Codex config (MCP servers, sandbox, skills)
    // with Legate's job tools added. Manual runs in the sandbox that config sets; nothing can ask,
    // so anything needing approval is refused. Auto uses Codex's own automatic review. Workers
    // ignore that config, keeping the official CLI's saved auth: their access is Legate's to set.
    // Codex uses its native sandbox: workspace-write permits commands inside that sandbox.
    let lead = opts.bridge.is_some();
    let access = if lead {
        match opts.access {
            Some(JobAccess::Full) => JobAccess::Full,
            _ if opts.auto == Some(true) => JobAccess::Edit,
            _ => JobAccess::Read,
        }
    } else {
        opts.access.unwrap_or(if opts.edit == Some(true) {
            JobAccess::Edit
        } else {
            JobAccess::Read
        })
    };
    let sandbox = match access {
        JobAccess::Read => "read-only",
        JobAccess::Edit => "workspace-write",
        JobAccess::Full => "danger-full-access",
    };
    let mut args: Vec<String> = vec!["exec".into(), "--json".into()];
    if !lead {
        args.push("--ignore-user-config".into());
    }
    args.extend(["--skip-git-repo-check", "--color", "never"].map(String::from));
    if lead && access == JobAccess::Edit {
        // Codex's automatic review picks workspace-write itself and refuses `--sandbox`.
        args.push("--approve-for-me".into());
    } else {
        if !(lead && access == JobAccess::Read) {
            args.extend(["--sandbox".into(), sandbox.into()]);
        }
        args.extend(["-c".into(), "approval_policy=\"never\"".into()]);
    }
    if lead && access != JobAccess::Full {
        let context = crate::note::context_dirs(opts.context.as_ref(), true);
        for dir in opts.read_dirs.iter().flatten().chain(&context) {
            args.extend(["--add-dir".into(), dir.clone()]);
        }
    }
    if !lead {
        args.extend(["-c".into(), "mcp_servers={}".into()]);
        if let Some(screen) = &opts.computer {
            args.extend(crate::mcp::codex_overrides(
                crate::computer::SERVER,
                crate::computer::CODEX_TOKEN_ENV,
                screen,
            ));
        }
        if let Some(tools) = &opts.tools {
            args.extend(crate::mcp::codex_overrides(
                crate::toolkit::SERVER,
                crate::toolkit::CODEX_TOKEN_ENV,
                tools,
            ));
        }
        // The native Windows CLI requires an explicit backend when user config is ignored.
        // Use the supported legacy backend; MXC is not available on all installations.
        if cfg!(windows) {
            args.extend(["-c".into(), "windows.sandbox=\"unelevated\"".into()]);
        }
    }
    if let Some(model) = &opts.model {
        args.extend(["--model".into(), model.clone()]);
    }
    if let Some(effort) = &opts.effort {
        args.extend([
            "-c".into(),
            format!(
                "model_reasoning_effort={}",
                serde_json::to_string(effort).unwrap_or_default()
            ),
        ]);
    }
    if let Some(bridge) = &opts.bridge {
        args.extend([
            "-c".into(),
            format!(
                "mcp_servers.orchestrator.url={}",
                serde_json::to_string(&bridge.url).unwrap_or_default()
            ),
            "-c".into(),
            "mcp_servers.orchestrator.bearer_token_env_var=\"LEGATE_MCP_TOKEN\"".into(),
            "-c".into(),
            format!(
                "mcp_servers.orchestrator.enabled_tools={}",
                serde_json::to_string(&bridge.tools).unwrap_or_default()
            ),
        ]);
    }
    if let Some(session) = &opts.resume {
        args.extend(["resume".into(), session.clone()]);
    }
    args.push("-".into());
    args
}

fn parse_line(line: &str, state: &mut ParseState) -> Vec<AgentEvent> {
    let Ok(value) = serde_json::from_str::<Value>(line) else {
        return Vec::new();
    };
    match value["type"].as_str().unwrap_or("") {
        "thread.started" => {
            let Some(id) = value["thread_id"].as_str() else {
                return Vec::new();
            };
            state.session = Some(id.into());
            vec![AgentEvent::Init {
                session_id: id.into(),
                model: None,
                commands: Vec::new(),
            }]
        }
        "turn.completed" => {
            let usage = &value["usage"];
            let tokens = usage["input_tokens"]
                .as_i64()
                .zip(usage["output_tokens"].as_i64())
                .map(|(a, b)| a + b);
            vec![AgentEvent::Result {
                ok: true,
                text: String::new(),
                session_id: state.session.clone(),
                duration_ms: None,
                cost_usd: None,
                tokens,
            }]
        }
        "turn.failed" => {
            let message = value["error"]["message"]
                .as_str()
                .unwrap_or("Codex turn failed");
            if is_limit(message) {
                vec![AgentEvent::Limit {
                    message: message.into(),
                    resets_at: None,
                }]
            } else {
                vec![AgentEvent::Result {
                    ok: false,
                    text: message.into(),
                    session_id: state.session.clone(),
                    duration_ms: None,
                    cost_usd: None,
                    tokens: None,
                }]
            }
        }
        "error" if is_limit(value["message"].as_str().unwrap_or("")) => vec![AgentEvent::Limit {
            message: value["message"].as_str().unwrap_or_default().into(),
            resets_at: None,
        }],
        kind @ ("item.started" | "item.updated" | "item.completed") => {
            item_events(&value["item"], kind == "item.completed")
        }
        _ => Vec::new(),
    }
}

fn item_events(item: &Value, ended: bool) -> Vec<AgentEvent> {
    let id = item["id"].as_str().unwrap_or("codex-item");
    let kind = item["type"].as_str().unwrap_or("");
    let text = item["text"].as_str().unwrap_or("");
    if kind == "agent_message" || kind == "reasoning" {
        if !ended || text.is_empty() {
            return Vec::new();
        }
        let mut events = Vec::new();
        if kind == "agent_message" {
            events.push(AgentEvent::Text { text: text.into() });
        }
        events.push(step(
            id,
            ended,
            if kind == "reasoning" {
                StepTool::Think
            } else {
                StepTool::Say
            },
            first_line(text),
            Some(text),
            true,
            None,
        ));
        return events;
    }
    if kind == "file_change" {
        return item["changes"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .filter_map(|(i, change)| {
                let path = change["path"].as_str()?;
                Some(step(
                    &format!("{id}-{i}"),
                    ended,
                    StepTool::Edit,
                    &format!("Edited {path}"),
                    None,
                    item["status"] != "failed",
                    Some(FileEdit {
                        path: path.into(),
                        added: 0,
                        removed: 0,
                    }),
                ))
            })
            .collect();
    }
    let (tool, title, detail) = match kind {
        "command_execution" => (
            StepTool::Shell,
            format!(
                "Ran {}",
                first_line(item["command"].as_str().unwrap_or("command"))
            ),
            item["aggregated_output"]
                .as_str()
                .or_else(|| item["command"].as_str()),
        ),
        "mcp_tool_call" => {
            let tool = item["tool"].as_str().unwrap_or("MCP tool");
            let title = (item["server"].as_str() == Some(crate::computer::SERVER))
                .then(|| crate::computer::step_title(tool, &item["arguments"]))
                .flatten()
                .unwrap_or_else(|| tool.to_string());
            (StepTool::Mcp, title, None)
        }
        "web_search" => (
            StepTool::Web,
            item["query"].as_str().unwrap_or("Web search").into(),
            None,
        ),
        _ => return Vec::new(),
    };
    let ok = item["status"] != "failed" && item["exit_code"].as_i64().is_none_or(|code| code == 0);
    vec![step(id, ended, tool, &title, detail, ok, None)]
}

fn step(
    id: &str,
    ended: bool,
    tool: StepTool,
    title: &str,
    detail: Option<&str>,
    ok: bool,
    edit: Option<FileEdit>,
) -> AgentEvent {
    AgentEvent::Step {
        id: id.into(),
        phase: if ended {
            StepPhase::End
        } else {
            StepPhase::Start
        },
        tool,
        title: cap_detail(title).into(),
        detail: detail.map(|s| cap_detail(s).into()),
        ok: ended.then_some(ok),
        edit,
    }
}
fn is_limit(text: &str) -> bool {
    let text = text.to_lowercase();
    [
        "usage limit",
        "rate limit",
        "rate_limit",
        "insufficient_quota",
        "quota exceeded",
    ]
    .iter()
    .any(|word| text.contains(word))
}

/// `models_cache.json` in the Codex home, where the CLI keeps the models it can run.
async fn models_cache() -> Option<Value> {
    let home = std::env::var_os("CODEX_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .or_else(|| std::env::var_os("HOME"))
                .map(|p| std::path::PathBuf::from(p).join(".codex"))
        })?;
    let bytes = tokio::fs::read(home.join("models_cache.json")).await.ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Every effort level a visible cached model lists, first seen first.
/// ponytail: one list for all models; filter by the chosen model if a level a model lacks errors.
fn efforts_in_cache(value: &Value) -> Vec<String> {
    let mut levels: Vec<String> = Vec::new();
    let models = value["models"].as_array().into_iter().flatten();
    for model in models.filter(|model| model["hidden"].as_bool() != Some(true)) {
        let listed = model["supported_reasoning_levels"]
            .as_array()
            .into_iter()
            .flatten();
        for level in listed.filter_map(|level| level["effort"].as_str()) {
            if !levels.iter().any(|seen| seen == level) {
                levels.push(level.to_string());
            }
        }
    }
    levels
}

#[cfg(test)]
mod tests {
    use super::*;
    use legate_core::BridgeInfo;

    #[test]
    fn efforts_are_every_level_the_cached_models_list_in_order() {
        let cache = serde_json::json!({ "models": [
            { "slug": "a", "supported_reasoning_levels": [{ "effort": "low" }, { "effort": "high" }] },
            { "slug": "b", "supported_reasoning_levels": [{ "effort": "high" }, { "effort": "ultra" }] },
            { "slug": "c", "hidden": true, "supported_reasoning_levels": [{ "effort": "secret" }] },
        ]});
        assert_eq!(efforts_in_cache(&cache), ["low", "high", "ultra"]);
        assert!(efforts_in_cache(&serde_json::json!({})).is_empty());
    }
    #[test]
    fn rate_limits_become_five_hour_and_seven_day_windows() {
        let result = serde_json::json!({ "rateLimits": {
            "primary": { "usedPercent": 2, "windowDurationMins": 300, "resetsAt": 1_795_595_847 },
            "secondary": { "usedPercent": 16.5, "windowDurationMins": 10080, "resetsAt": 1_796_107_261 },
        }});
        let windows = rate_limit_windows(&result);
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0].name, "five_hour");
        assert!((windows[0].utilization - 0.02).abs() < 1e-9);
        assert_eq!(windows[0].resets_at, Some(1_795_595_847));
        assert_eq!(windows[1].name, "seven_day");
        assert!((windows[1].utilization - 0.165).abs() < 1e-9);
        assert!(
            rate_limit_windows(&serde_json::json!({ "rateLimits": { "primary": null } }))
                .is_empty()
        );
    }

    /// Talks to the real CLI: `cargo test -p legate-providers live_codex -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn live_codex_rate_limits() {
        let windows = CodexAdapter::new(None).rate_limits().await.unwrap();
        assert!(!windows.is_empty(), "{windows:?}");
        eprintln!("{windows:?}");
    }

    #[test]
    fn codex_parses_thread_messages_and_token_usage() {
        let adapter = CodexAdapter::new(None);
        assert!(
            matches!(adapter.parse_events(r#"{"type":"thread.started","thread_id":"session-1"}"#).first(), Some(AgentEvent::Init { session_id, .. }) if session_id == "session-1")
        );
        assert!(
            matches!(adapter.parse_events(r#"{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"done"}}"#).first(), Some(AgentEvent::Text { text }) if text == "done")
        );
        assert!(
            matches!(adapter.parse_events(r#"{"type":"turn.completed","usage":{"input_tokens":10,"cached_input_tokens":7,"output_tokens":2}}"#).first(), Some(AgentEvent::Result { ok:true, tokens:Some(12), session_id:Some(id), .. }) if id == "session-1")
        );
    }
    #[test]
    fn codex_uses_explicit_sandbox_and_never_requests_approvals() {
        for (access, sandbox) in [
            (JobAccess::Read, "read-only"),
            (JobAccess::Edit, "workspace-write"),
            (JobAccess::Full, "danger-full-access"),
        ] {
            let args = run_args(&RunOptions {
                access: Some(access),
                ..RunOptions::default()
            });
            assert!(args.windows(2).any(|a| a == ["--sandbox", sandbox]));
            assert!(args.iter().any(|a| a == "approval_policy=\"never\""));
            assert!(args.iter().any(|a| a == "--ignore-user-config"));
            assert_eq!(
                args.iter().any(|a| a == "windows.sandbox=\"unelevated\""),
                cfg!(windows)
            );
        }
    }
    #[test]
    fn a_codex_lead_loads_your_own_config_and_maps_the_lead_modes() {
        let bridge = BridgeInfo {
            url: "http://127.0.0.1:9/mcp".into(),
            token: "t".into(),
            tools: vec!["propose_jobs".into()],
        };
        let lead = |access: Option<JobAccess>, auto: Option<bool>| {
            run_args(&RunOptions {
                bridge: Some(bridge.clone()),
                access,
                auto,
                read_dirs: Some(vec!["/work/project".into()]),
                ..RunOptions::default()
            })
        };
        for args in [
            lead(None, None),
            lead(None, Some(true)),
            lead(Some(JobAccess::Full), None),
        ] {
            assert!(args.iter().all(|a| a != "--ignore-user-config"));
            assert!(args.iter().all(|a| a != "mcp_servers={}"));
            assert!(args.iter().all(|a| a != "windows.sandbox=\"unelevated\""));
            assert!(
                args.iter()
                    .any(|a| a.starts_with("mcp_servers.orchestrator.url="))
            );
        }
        let manual = lead(None, None);
        assert!(manual.iter().all(|a| a != "--sandbox"));
        assert!(manual.iter().any(|a| a == "approval_policy=\"never\""));
        assert!(
            manual
                .windows(2)
                .any(|a| a == ["--add-dir", "/work/project"])
        );
        let auto = lead(None, Some(true));
        assert!(auto.iter().any(|a| a == "--approve-for-me"));
        assert!(auto.iter().all(|a| a != "--sandbox"));
        assert!(auto.iter().all(|a| a != "approval_policy=\"never\""));
        assert!(auto.windows(2).any(|a| a == ["--add-dir", "/work/project"]));
        let legit = lead(Some(JobAccess::Full), Some(true));
        assert!(
            legit
                .windows(2)
                .any(|a| a == ["--sandbox", "danger-full-access"])
        );
        assert!(legit.iter().all(|a| a != "--approve-for-me"));
    }
    #[test]
    fn codex_only_accepts_chatgpt_subscription_authentication() {
        assert!(chatgpt_login(Some(0), "Logged in using ChatGPT", ""));
        assert!(!chatgpt_login(Some(0), "Logged in using an API key", ""));
        assert!(!chatgpt_login(Some(1), "Logged in using ChatGPT", ""));
    }
    #[test]
    fn codex_reports_limit_and_failed_turns() {
        let adapter = CodexAdapter::new(None);
        assert!(matches!(
            adapter
                .parse_events(
                    r#"{"type":"turn.failed","error":{"message":"You've hit your usage limit"}}"#
                )
                .first(),
            Some(AgentEvent::Limit { .. })
        ));
        assert!(matches!(
            adapter
                .parse_events(r#"{"type":"turn.failed","error":{"message":"server unavailable"}}"#)
                .first(),
            Some(AgentEvent::Result { ok: false, .. })
        ));
    }
    #[test]
    fn codex_does_not_forward_api_keys_or_another_thread_context() {
        let env = subscription_env(BTreeMap::from([
            ("OPENAI_API_KEY".into(), "private".into()),
            ("CODEX_API_KEY".into(), "private".into()),
            ("CODEX_THREAD_ID".into(), "parent-thread".into()),
            ("PATH".into(), "tools".into()),
        ]));
        assert_eq!(env, BTreeMap::from([("PATH".into(), "tools".into())]));
    }
    #[test]
    fn codex_streams_commands_edits_and_failures_as_steps() {
        let adapter = CodexAdapter::new(None);
        let start=adapter.parse_events(r#"{"type":"item.started","item":{"id":"c1","type":"command_execution","command":"cargo test"}}"#);
        assert!(matches!(
            &start[0],
            AgentEvent::Step {
                phase: StepPhase::Start,
                tool: StepTool::Shell,
                ..
            }
        ));
        let end=adapter.parse_events(r#"{"type":"item.completed","item":{"id":"c1","type":"command_execution","command":"cargo test","exit_code":1,"status":"failed","aggregated_output":"FAIL"}}"#);
        assert!(matches!(
            &end[0],
            AgentEvent::Step {
                phase: StepPhase::End,
                ok: Some(false),
                ..
            }
        ));
        let edit=adapter.parse_events(r#"{"type":"item.completed","item":{"id":"e1","type":"file_change","status":"completed","changes":[{"path":"src/lib.rs","kind":"update"}]}}"#);
        assert!(
            matches!(&edit[0],AgentEvent::Step{tool:StepTool::Edit,edit:Some(file),..} if file.path=="src/lib.rs")
        );
        assert!(adapter.parse_events("not JSON").is_empty());
    }
}

#[cfg(test)]
mod screen_tests {
    use super::*;
    use legate_core::BridgeInfo;

    #[test]
    fn a_worker_with_a_screen_adds_only_the_screen_server() {
        let opts = RunOptions {
            computer: Some(BridgeInfo {
                url: "http://127.0.0.1:7/mcp".to_string(),
                token: "screen-token".to_string(),
                tools: vec!["computer".to_string()],
            }),
            ..RunOptions::default()
        };
        let args = run_args(&opts);
        let empty = args.iter().position(|arg| arg == "mcp_servers={}").unwrap();
        let url = args
            .iter()
            .position(|arg| arg == "mcp_servers.computer.url=\"http://127.0.0.1:7/mcp\"")
            .unwrap();
        assert!(
            url > empty,
            "the screen server is added after the user's are cleared"
        );
        assert!(args.contains(
            &"mcp_servers.computer.bearer_token_env_var=\"LEGATE_SCREEN_TOKEN\"".to_string()
        ));
        assert!(
            !args.iter().any(|arg| arg.contains("screen-token")),
            "the token stays out of argv"
        );
    }
}
