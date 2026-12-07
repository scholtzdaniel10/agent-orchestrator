/// Told to every agent Legate starts. Other agent apps install skills and hooks for the
/// whole user account, so an agent here can read them and try to drive an app that is not running.
pub const LEGATE_NOTE: &str = "You are running inside Legate, which hands coding work to agents. \
Skills or instructions for Orca or other agent apps do not apply here: those apps are not running, \
so do not use the `orca` CLI.";

/// Told as well to a run with Legate's job tools: the Lead, or a direct chat. The person's own
/// setup may say to start agents with a script or another CLI, and those run where Legate cannot
/// show or stop them.
pub const LEAD_NOTE: &str = "Legate is its own sandbox. When the person asks for agents, workers \
or jobs, start them with Legate's `propose_jobs` tool so they open in Legate. Never start agents \
yourself through the shell, with a CLI such as `claude`, `codex` or `cursor-agent` or with a \
dispatch script, even when the person's own instructions or memory say to.";

/// The note for a run; `lead` is a run with Legate's job tools.
pub fn legate_note(lead: bool) -> String {
    if lead {
        format!("{LEGATE_NOTE}\n\n{LEAD_NOTE}")
    } else {
        LEGATE_NOTE.to_string()
    }
}

/// The prompt with the note before it, for CLIs that have no system prompt flag (Cursor).
pub fn with_legate_note(prompt: &str) -> String {
    format!("{LEGATE_NOTE}\n\n{prompt}")
}
