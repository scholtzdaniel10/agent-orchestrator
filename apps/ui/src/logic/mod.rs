//! Pure helpers ported from `src/renderer/src`. One module per TypeScript file.

pub mod agent_deck;
pub mod agent_tabs;
pub mod commit_graph;
pub mod context_repo;
pub mod crabd;
pub mod diff_lines;
pub mod field_agents;
pub mod file_tree;
pub mod flow_events;
pub mod history_format;
pub mod inbox;
pub mod job_steps;
pub mod large_chat;
pub mod layout;
pub mod layout_presets;
pub mod lead_pick;
pub mod lead_queue;
pub mod log_place;
pub mod new_task;
pub mod plan_review;
pub mod proofs;
pub mod rich_text;
pub mod setup_seen;
pub mod sidebar_cards;
pub mod slash;
pub mod terminal_bus;
pub mod terminal_sleep;
pub mod theme;
pub mod update_check;
pub mod usage_format;
pub mod worktree_label;

pub mod project_workspace;

pub mod screens;
pub mod workflow_setup;
