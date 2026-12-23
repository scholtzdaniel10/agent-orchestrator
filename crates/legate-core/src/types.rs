//! Domain types from `src/core/types.ts`, plus the Live usage preference.
//!
//! Serde matches the TypeScript JSON: camelCase fields, string enums as the TS literals,
//! `T | null` written as null, and `field?: T` omitted when absent. Tagged unions use `kind`.

use std::collections::BTreeMap;

#[cfg(test)]
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A worker Legate can run. `local` is the on-device model and spends its own plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderId {
    Claude,
    Codex,
    Cursor,
    Grok,
    Local,
}

impl ProviderId {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Cursor => "cursor",
            Self::Grok => "grok",
            Self::Local => "local",
        }
    }

    /// The name shown to people.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Codex => "Codex",
            Self::Cursor => "Cursor",
            Self::Grok => "Grok",
            Self::Local => "Local",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "claude" => Some(Self::Claude),
            "codex" => Some(Self::Codex),
            "cursor" => Some(Self::Cursor),
            "grok" => Some(Self::Grok),
            "local" => Some(Self::Local),
            _ => None,
        }
    }
}

/// Every worker, in display order.
pub const PROVIDERS: [ProviderId; 5] = [
    ProviderId::Claude,
    ProviderId::Codex,
    ProviderId::Cursor,
    ProviderId::Grok,
    ProviderId::Local,
];

/// Model passed to the Cursor CLI when a Grok worker has no Grok model set.
pub const GROK_DEFAULT_MODEL: &str = "grok-4.7-high";

/// Which plan a worker spends. A worker with its own plan maps to itself.
/// Grok spends Cursor's plan. Local spends its own.
pub fn plan_of(id: ProviderId) -> ProviderId {
    match id {
        ProviderId::Grok => ProviderId::Cursor,
        other => other,
    }
}

pub fn needs_usage_credits(provider: ProviderId, model: Option<&str>) -> bool {
    provider == ProviderId::Claude
        && model.is_some_and(|model| model.to_ascii_lowercase().contains("fable"))
}

pub fn is_provider_id(value: &str) -> bool {
    ProviderId::parse(value).is_some()
}

/// Interactive session: a plan, or a plain shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TerminalProvider {
    Claude,
    Codex,
    Cursor,
    Grok,
    Local,
    Shell,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobType {
    Planning,
    Debugging,
    Review,
    Refactor,
    Boilerplate,
}

impl JobType {
    pub const ALL: [Self; 5] = [
        Self::Planning,
        Self::Debugging,
        Self::Review,
        Self::Refactor,
        Self::Boilerplate,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Planning => "planning",
            Self::Debugging => "debugging",
            Self::Review => "review",
            Self::Refactor => "refactor",
            Self::Boilerplate => "boilerplate",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "planning" => Some(Self::Planning),
            "debugging" => Some(Self::Debugging),
            "review" => Some(Self::Review),
            "refactor" => Some(Self::Refactor),
            "boilerplate" => Some(Self::Boilerplate),
            _ => None,
        }
    }
}

pub fn is_job_type(value: &str) -> bool {
    JobType::parse(value).is_some()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobAccess {
    Read,
    Edit,
    Full,
}

impl JobAccess {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Edit => "edit",
            Self::Full => "full",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "read" => Some(Self::Read),
            "edit" => Some(Self::Edit),
            "full" => Some(Self::Full),
            _ => None,
        }
    }
}

pub fn is_job_access(value: &str) -> bool {
    JobAccess::parse(value).is_some()
}

/// A record with `edit: true` and no `access` is `edit`; neither is `read`.
pub fn access_of(access: Option<&Value>, edit: Option<&Value>) -> JobAccess {
    if let Some(Value::String(text)) = access
        && let Some(parsed) = JobAccess::parse(text)
    {
        return parsed;
    }
    if matches!(edit, Some(Value::Bool(true))) {
        JobAccess::Edit
    } else {
        JobAccess::Read
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VersionStatus {
    Tested,
    Newer,
    Older,
    Unknown,
}

/// How a plan's CLI build reads in Usage and `legate plans`. A build with nothing to
/// compare against (local's Ollama or llama-server, an untried Codex) is still shown.
pub fn version_text(version: Option<&str>, status: VersionStatus, tested: &str) -> String {
    let Some(version) = version.filter(|text| !text.is_empty()) else {
        return "CLI version unknown".to_string();
    };
    match status {
        VersionStatus::Tested | VersionStatus::Unknown => format!("CLI {version}"),
        VersionStatus::Newer => format!("CLI {version} · newer than tested ({tested})"),
        VersionStatus::Older => {
            format!("CLI {version} · older than tested ({tested}) — update it")
        }
    }
}

/// One allowance window of a plan, as its CLI reports it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageWindow {
    pub name: String,
    /// Fraction used, 0..1.
    pub utilization: f64,
    /// Epoch seconds when the window resets, when the CLI says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StepTool {
    Say,
    Think,
    Read,
    Edit,
    Shell,
    Search,
    Web,
    Mcp,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StepPhase {
    Start,
    End,
}

/// Lines added and removed by one edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEdit {
    pub path: String,
    pub added: i64,
    pub removed: i64,
}

/// Provider-neutral view of one stream-json line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum AgentEvent {
    #[serde(rename = "init", rename_all = "camelCase")]
    Init {
        session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// The commands and skills the CLI lists (Claude's `slash_commands`), if it lists any.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        commands: Vec<String>,
    },
    #[serde(rename = "text")]
    Text { text: String },
    #[serde(rename = "step")]
    Step {
        /// Stable per tool call, so `start` and `end` pair up.
        id: String,
        phase: StepPhase,
        tool: StepTool,
        /// Short and human: "Read src/app.ts", "Edited src/app.ts".
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
        /// On `end`: false when the tool reported a failure.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ok: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        edit: Option<FileEdit>,
    },
    /// Fraction of the plan already used (0..1), the worst of its windows.
    #[serde(rename = "usage", rename_all = "camelCase")]
    Usage {
        utilization: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resets_at: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        windows: Option<Vec<UsageWindow>>,
    },
    /// The plan is spent. `resets_at` is epoch seconds when the CLI said so.
    #[serde(rename = "limit", rename_all = "camelCase")]
    Limit {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resets_at: Option<i64>,
        message: String,
    },
    #[serde(rename = "result", rename_all = "camelCase")]
    Result {
        ok: bool,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_ms: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cost_usd: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tokens: Option<i64>,
    },
}

/// How a CLI session reaches the app's local MCP bridge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BridgeInfo {
    /// For example `http://127.0.0.1:53124/mcp`.
    pub url: String,
    /// Bearer token; a new one every app start.
    pub token: String,
    /// Tool names the bridge serves.
    pub tools: Vec<String>,
}

/// Options for one headless CLI run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct RunOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resume: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bridge: Option<BridgeInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Reasoning effort, one of the levels the CLI lists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edit: Option<bool>,
    /// Full access on a bridged run enables LEG IT! lead permissions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access: Option<JobAccess>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read_dirs: Option<Vec<String>>,
    /// Lead Auto, on a Lead turn or a direct chat: a CLI with its own safety check (Claude's
    /// auto permission mode) uses it instead of `access`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto: Option<bool>,
    /// The run's screen: an MCP server (`computer`) with the computer, browser and screen tools.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub computer: Option<BridgeInfo>,
    /// Legate's code tools for a worker (`legate-tools`): outline, read_symbol and the like.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<BridgeInfo>,
    /// The project's context note and folders.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<crate::context::ContextNote>,
}

/// Physical memory, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryStatus {
    pub total: u64,
    pub available: u64,
}

/// A model a CLI can run, for the model picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelOption {
    /// What is passed to the CLI's `--model` flag.
    pub id: String,
    pub label: String,
}

/// Provider order for one job type. The first entry is the first choice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobRules {
    pub planning: Vec<ProviderId>,
    pub debugging: Vec<ProviderId>,
    pub review: Vec<ProviderId>,
    pub refactor: Vec<ProviderId>,
    pub boilerplate: Vec<ProviderId>,
}

impl JobRules {
    pub fn get(&self, job: JobType) -> &[ProviderId] {
        match job {
            JobType::Planning => &self.planning,
            JobType::Debugging => &self.debugging,
            JobType::Review => &self.review,
            JobType::Refactor => &self.refactor,
            JobType::Boilerplate => &self.boilerplate,
        }
    }
}

/// Estimated allowance per plan, in the units of a run's weight, per rolling window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanAllowance {
    pub window_hours: f64,
    pub units: f64,
}

/// How routing leans toward a plan that is behind an even-usage pace.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaceRules {
    /// Score multiplier is `1 + weight * slack`.
    pub weight: f64,
    /// Lower bound of that multiplier.
    pub min: f64,
    /// Upper bound of that multiplier.
    pub max: f64,
    /// A plan is at risk of wasting allowance when slack is at least this.
    pub at_risk_slack: f64,
    /// And no more than this share of its window is left.
    pub at_risk_left: f64,
}

/// The settings file: router `rules.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouterRules {
    pub rules: JobRules,
    pub fallback_fit: f64,
    /// Keyed by the plan a worker spends. Grok has no row; it spends Cursor's.
    pub allowance: BTreeMap<ProviderId, PlanAllowance>,
    /// Hours to rest a provider after a limit error that gave no reset time.
    pub default_rest_hours: f64,
    /// Absent when the file has no pace block. Callers then use [`crate::DEFAULT_PACE`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pace: Option<PaceRules>,
    /// How many jobs one plan may run at once. Clamped to 1..=8.
    pub max_parallel: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LeadRole {
    User,
    Lead,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LeadStatus {
    Streaming,
    Done,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LeadMessageKind {
    Report,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProposalStatus {
    Waiting,
    Running,
    Dismissed,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApprovalStatus {
    Waiting,
    Allowed,
    Denied,
}

/// The Lead's CLI asking the person before it uses a tool (Manual mode). Kept on the turn's
/// message under [`LeadMessage::APPROVALS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeadApproval {
    pub id: String,
    /// The tool the CLI wants to use, such as `Bash` or `Edit`.
    pub tool: String,
    /// What it would do: the command, the file, or the tool's input.
    pub detail: String,
    pub status: ApprovalStatus,
}

impl LeadMessage {
    /// Key in [`LeadMessage::extra`] holding the turn's [`LeadApproval`]s.
    pub const APPROVALS: &'static str = "approvals";
    /// Key in [`LeadMessage::extra`] naming the message whose jobs a report is about.
    pub const REPORT_FOR: &'static str = "reportFor";
    /// Key in [`LeadMessage::extra`] holding the decisions the turn saved to the project's
    /// context.
    pub const SAVED_CONTEXT: &'static str = "savedContext";

    pub fn saved_context(&self) -> Vec<crate::context::SavedContext> {
        self.extra
            .get(Self::SAVED_CONTEXT)
            .and_then(|value| serde_json::from_value(value.clone()).ok())
            .unwrap_or_default()
    }

    pub fn set_saved_context(&mut self, saved: &[crate::context::SavedContext]) {
        if saved.is_empty() {
            self.extra.remove(Self::SAVED_CONTEXT);
        } else if let Ok(value) = serde_json::to_value(saved) {
            self.extra.insert(Self::SAVED_CONTEXT.to_string(), value);
        }
    }

    /// The message whose jobs this report is about.
    pub fn report_for(&self) -> Option<&str> {
        self.extra.get(Self::REPORT_FOR).and_then(Value::as_str)
    }

    pub fn approvals(&self) -> Vec<LeadApproval> {
        self.extra
            .get(Self::APPROVALS)
            .and_then(|value| serde_json::from_value(value.clone()).ok())
            .unwrap_or_default()
    }

    pub fn set_approvals(&mut self, approvals: &[LeadApproval]) {
        if let Ok(value) = serde_json::to_value(approvals) {
            self.extra.insert(Self::APPROVALS.to_string(), value);
        }
    }
}

/// One job in a lead's plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposedJob {
    pub title: String,
    #[serde(rename = "type")]
    pub job_type: JobType,
    pub access: JobAccess,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<ProviderId>,
    pub prompt: String,
    /// The job works on a screen: Legate's browser, a virtual desktop, or the person's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub computer: Option<crate::ComputerUse>,
    /// Held until a plan is about to reset with allowance left over.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub when_spare: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeadProposal {
    pub summary: String,
    pub jobs: Vec<ProposedJob>,
    pub status: ProposalStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_ids: Option<Vec<String>>,
}

/// One message in the lead chat. A lead message grows while its turn streams.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeadMessage {
    pub id: String,
    pub role: LeadRole,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<ProviderId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub status: LeadStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<LeadMessageKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<LeadProposal>,
    /// Keys the TypeScript object had that this struct does not name.
    #[serde(default, flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeadChat {
    pub id: String,
    pub title: String,
    /// Epoch ms of the last message.
    pub updated_at: i64,
    pub active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direct: Option<ProviderId>,
    /// Where a chat mirrored from another app started: `claude-app` or `claude-code`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The chat is a Claude Code session, so it can be opened in the Claude app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_session: Option<bool>,
    /// The chat is a Cursor CLI chat, so it can be opened in an interactive Cursor terminal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor_session: Option<bool>,
    /// For a chat mirrored from another app: the tokens its conversation carries (the newest
    /// turn's context). A send from Legate re-reads all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_tokens: Option<u64>,
    /// The Claude app is carrying this chat's session on (its newest turn came from the app).
    /// The app never shows turns sent from Legate; the Lead chat says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_claude_app: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TerminalStatus {
    Running,
    Exited,
    Sleeping,
}

/// One interactive CLI session, shown as a terminal tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalInfo {
    pub id: String,
    pub provider: TerminalProvider,
    pub title: String,
    pub status: TerminalStatus,
    pub exit_code: Option<i64>,
    pub model: Option<String>,
    /// Epoch ms.
    pub started_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<String>,
}

/// One file touched by a job, as git reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedFile {
    pub path: String,
    /// Lines added; null for a binary file.
    pub insertions: Option<i64>,
    /// Lines removed; null for a binary file.
    pub deletions: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SetupState {
    Running,
    Stopped,
    Failed,
    Done,
}

/// A job's pending change: the worktree it edited.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeSet {
    /// First 8 characters of the job id.
    pub id: String,
    /// Always `orch/<id>`.
    pub branch: String,
    pub path: String,
    pub files: Vec<ChangedFile>,
    pub insertions: i64,
    pub deletions: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<SetupState>,
    /// What Legate found about this change: checks it ran and a guard on the tests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof: Option<crate::proof::Proof>,
}

/// The folder jobs and terminals work in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectInfo {
    pub path: String,
    pub is_repo: bool,
    pub branch: Option<String>,
}

/// `left` shows what remains of a plan. `used` matches Claude's own usage page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UsageShows {
    Left,
    Used,
}

/// When the lead can run a proposed plan.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LeadMode {
    Auto,
    Legit,
    #[default]
    #[serde(other)]
    Manual,
}

/// Which Cursor models the pickers list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CursorModels {
    Own,
    All,
}

/// What the Lead chat does with a long chat mirrored from another app (the Claude app, the
/// Claude Code CLI). Sending there starts a fresh CLI run that re-reads the whole conversation,
/// which costs as much as many ordinary turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LargeChats {
    /// Say what a send will cost and ask before the first one.
    #[default]
    Ask,
    /// Show them but do not send from Legate.
    Readonly,
}

/// When Legate asks a plan of another vendor to review a finished change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SecondOpinionMode {
    Off,
    /// A button on the Proof card, so no allowance is spent by surprise.
    #[default]
    Ask,
    /// After the checks of every editing job.
    Always,
}

/// Context size, in tokens, from which a mirrored chat counts as large.
pub const LARGE_CHAT_TOKENS: u64 = 100_000;

/// Default base URL for a local llama-server or Ollama.
pub const DEFAULT_LOCAL_URL: &str = "http://127.0.0.1:11434";
/// Default model name on that server.
pub const DEFAULT_LOCAL_MODEL: &str = "coder-agent";
/// Default Ollama `num_ctx` for local jobs.
pub const DEFAULT_LOCAL_NUM_CTX: i64 = 65_536;
/// Lowest context length a local job may request.
pub const LOCAL_NUM_CTX_MIN: i64 = 4_096;
/// Highest context length a local job may request.
pub const LOCAL_NUM_CTX_MAX: i64 = 262_144;

fn default_local_url() -> String {
    DEFAULT_LOCAL_URL.to_string()
}

fn default_local_model() -> String {
    DEFAULT_LOCAL_MODEL.to_string()
}

fn default_local_num_ctx() -> i64 {
    DEFAULT_LOCAL_NUM_CTX
}

/// Preferences set on the Settings page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Prefs {
    /// Jobs one plan may run at once, 1..=8. Null uses the rules file.
    pub max_parallel: Option<i64>,
    /// Terminal text size in pixels, 10..=22.
    pub terminal_font_size: i64,
    /// Desktop notification when a job ends while no app window is focused.
    pub notify: bool,
    /// Folder GitHub clones go into. Null asks every time.
    pub clone_dir: Option<String>,
    /// Whole-window scale in percent: 80, 90, 100, 110, or 120.
    pub ui_scale: i64,
    pub usage_shows: UsageShows,
    #[serde(default)]
    pub lead_mode: LeadMode,
    pub cursor_models: CursorModels,
    #[serde(default)]
    pub large_chats: LargeChats,
    #[serde(default)]
    pub second_opinion: SecondOpinionMode,
    /// Read Claude's usage with a tiny turn every 10 minutes while a window is open.
    pub usage_check: bool,
    #[serde(default)]
    pub off_plans: Vec<ProviderId>,
    /// llama.cpp or Ollama base URL.
    #[serde(default = "default_local_url")]
    pub local_url: String,
    /// Model name on that server.
    #[serde(default = "default_local_model")]
    pub local_model: String,
    /// Smaller model for the liteagent cascade. Null runs only `local_model`.
    #[serde(default)]
    pub local_small_model: Option<String>,
    /// Context length for Ollama (`num_ctx`), clamped to 4096..=262144.
    #[serde(default = "default_local_num_ctx")]
    pub local_num_ctx: i64,
    #[serde(default)]
    pub computer: crate::ComputerPrefs,
    /// Linked context repos (`owner/name`); the first is the default.
    #[serde(default)]
    pub context_repos: Vec<String>,
}

/// Read-only facts for the Settings page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub version: String,
    pub data_dir: String,
    pub worktrees_dir: String,
    pub rules_max_parallel: i64,
}

/// One worktree of a project shown in the sidebar while another project is open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectWorktree {
    pub id: String,
    pub name: String,
    pub branch: String,
    pub files: i64,
    pub insertions: i64,
    pub deletions: i64,
    pub working: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectEntry {
    pub path: String,
    pub is_repo: bool,
    pub branch: Option<String>,
    pub active: bool,
    pub changes: i64,
    pub insertions: i64,
    pub deletions: i64,
    pub dirty: i64,
    pub ahead: i64,
    pub behind: i64,
    pub chats: i64,
    pub running: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktrees: Option<Vec<ProjectWorktree>>,
}

/// One repository from `gh repo list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubRepo {
    pub name_with_owner: String,
    pub description: String,
    pub is_private: bool,
    pub updated_at: String,
}

#[cfg(test)]
fn round_trip<T>(value: &T) -> Result<T, serde_json::Error>
where
    T: Serialize + DeserializeOwned,
{
    serde_json::from_str(&serde_json::to_string(value)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_with_nothing_to_compare_against_is_still_shown() {
        assert_eq!(
            version_text(Some("0.6.5"), VersionStatus::Unknown, "unknown"),
            "CLI 0.6.5"
        );
        assert_eq!(
            version_text(None, VersionStatus::Unknown, "1.0"),
            "CLI version unknown"
        );
        assert_eq!(
            version_text(Some(""), VersionStatus::Tested, "1.0"),
            "CLI version unknown"
        );
        assert_eq!(
            version_text(Some("1.0.0"), VersionStatus::Older, "2.1.292"),
            "CLI 1.0.0 · older than tested (2.1.292) — update it"
        );
    }

    #[test]
    fn providers_keep_display_order_and_local_spends_itself() {
        assert_eq!(
            PROVIDERS.map(ProviderId::as_str),
            ["claude", "codex", "cursor", "grok", "local"]
        );
        assert_eq!(plan_of(ProviderId::Grok), ProviderId::Cursor);
        assert_eq!(plan_of(ProviderId::Local), ProviderId::Local);
        assert_eq!(plan_of(ProviderId::Claude), ProviderId::Claude);
        assert!(is_provider_id("local"));
        assert!(is_provider_id("codex"));
    }

    #[test]
    fn claude_fable_models_need_usage_credits() {
        for model in ["fable", "claude-fable-5-2", "claude-fable-5-1", "FABLE"] {
            assert!(needs_usage_credits(ProviderId::Claude, Some(model)));
        }
        assert!(!needs_usage_credits(
            ProviderId::Claude,
            Some("claude-opus-5-5")
        ));
        assert!(!needs_usage_credits(ProviderId::Claude, None));
        assert!(!needs_usage_credits(ProviderId::Cursor, Some("fable")));
    }

    #[test]
    fn access_of_matches_the_typescript_record_rule() {
        let edit = Value::Bool(true);
        let read = Value::String("read".to_string());
        assert_eq!(access_of(Some(&read), Some(&edit)), JobAccess::Read);
        assert_eq!(access_of(None, Some(&edit)), JobAccess::Edit);
        assert_eq!(access_of(None, None), JobAccess::Read);
        assert_eq!(
            access_of(Some(&Value::Bool(true)), Some(&edit)),
            JobAccess::Edit
        );
    }

    #[test]
    fn agent_event_step_json_matches_typescript() {
        let event = AgentEvent::Step {
            id: "t1".to_string(),
            phase: StepPhase::End,
            tool: StepTool::Edit,
            title: "Edited src/app.ts".to_string(),
            detail: Some("updated".to_string()),
            ok: Some(true),
            edit: Some(FileEdit {
                path: "src/app.ts".to_string(),
                added: 3,
                removed: 1,
            }),
        };
        let json = serde_json::to_string(&event).unwrap();
        assert_eq!(
            json,
            concat!(
                r#"{"kind":"step","id":"t1","phase":"end","tool":"edit","#,
                r#""title":"Edited src/app.ts","detail":"updated","ok":true,"#,
                r#""edit":{"path":"src/app.ts","added":3,"removed":1}}"#
            )
        );
        assert_eq!(round_trip(&event).unwrap(), event);

        let bare = AgentEvent::Step {
            id: "t1".to_string(),
            phase: StepPhase::Start,
            tool: StepTool::Read,
            title: "Read src/app.ts".to_string(),
            detail: None,
            ok: None,
            edit: None,
        };
        assert_eq!(
            serde_json::to_string(&bare).unwrap(),
            r#"{"kind":"step","id":"t1","phase":"start","tool":"read","title":"Read src/app.ts"}"#
        );
    }
}
