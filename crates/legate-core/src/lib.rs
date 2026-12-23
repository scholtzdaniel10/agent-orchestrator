//! Types, settings, paths, ids, and router rules shared by every Legate crate.
//!
//! No Tokio, and no dependency that needs a non-wasm target. The store and the router
//! build on these types.

pub mod api;
pub mod computer;
pub mod context;
pub mod context_scout;
pub mod coupling;
pub mod ids;
pub mod images;
pub mod job;
pub mod paths;
pub mod proof;
pub mod review;
pub mod rules;
pub mod search;
pub mod settings;
pub mod studies;
pub mod types;

mod util;

pub use api::{
    BranchStatus, BuiltInSkill, FileContent, FileEntry, FileList, FileStatus, FoundSkill, GivenTo,
    PlanProblem, PlanState, PlanStatus, PlanWindow, SkillFolderReport, SkillsState,
};
pub use computer::{
    ComputerPrefs, ComputerUse, MAX_SCREENS_LIMIT, PersonInput, ScreenDriver, ScreenInfo,
    ScreenKind, ScreenMode, ScreenState,
};
pub use context::{
    ContextFor, ContextNote, ContextRepoStatus, ContextStatus, Entry, EntryKind,
    ProjectContextSettings, ProjectContextStatus, SavedContext,
};
pub use coupling::{Conflict, Coupling, SharedFile};
pub use ids::{IdHit, IdItem, resolve_id};
pub use job::{JobRecord, JobStatus, JobStep, JobStepStatus};
pub use paths::{EnvVars, Platform, data_dir, legacy_data_dir, resolve_project};
pub use proof::{
    BIG_FILE_GROWTH, BIG_FILE_LINES, BigFile, ChecksState, ProjectChecks, Proof, ProofCheck,
    ReviewState, SecondOpinion, SkipMark, TestGuard, asks_for_tests, big_file_line, big_files,
    guard_line, is_test_path, suggest_checks, test_guard,
};
pub use review::{
    REVIEW_DIFF_MAX, VERDICT_ISSUES, VERDICT_LGTM, diff_hash, pick_reviewer, read_verdict,
    review_prompt, same_vendor,
};
pub use rules::{DEFAULT_MAX_PARALLEL, DEFAULT_PACE, RulesError, load_rules};
pub use search::{DEFAULT_SEARCH_LIMIT, SearchHit, SearchKind, SearchQuery, SnippetPart};
pub use settings::{DEFAULT_UI_SCALE, Settings, SettingsError, UI_SCALES, is_valid_model};
pub use types::{
    AgentEvent, AppInfo, ApprovalStatus, BridgeInfo, ChangeSet, ChangedFile, CursorModels,
    DEFAULT_LOCAL_MODEL, DEFAULT_LOCAL_NUM_CTX, DEFAULT_LOCAL_URL, FileEdit, GROK_DEFAULT_MODEL,
    GithubRepo, JobAccess, JobRules, JobType, LARGE_CHAT_TOKENS, LOCAL_NUM_CTX_MAX,
    LOCAL_NUM_CTX_MIN, LargeChats, LeadApproval, LeadChat, LeadMessage, LeadMessageKind, LeadMode,
    LeadProposal, LeadRole, LeadStatus, MemoryStatus, ModelOption, PROVIDERS, PaceRules,
    PlanAllowance, Prefs, ProjectEntry, ProjectInfo, ProjectWorktree, ProposalStatus, ProposedJob,
    ProviderId, RouterRules, RunOptions, SecondOpinionMode, SetupState, StepPhase, StepTool,
    TerminalInfo, TerminalProvider, TerminalStatus, UsageShows, UsageWindow, VersionStatus,
    access_of, is_job_access, is_job_type, is_provider_id, needs_usage_credits, plan_of,
    version_text,
};
