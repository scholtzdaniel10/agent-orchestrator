use legate_core::ContextNote;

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

/// The note for a run; `lead` is a run with Legate's job tools. The project's context note
/// follows when it has text.
pub fn legate_note(lead: bool, context: Option<&ContextNote>) -> String {
    let mut note = if lead {
        format!("{LEGATE_NOTE}\n\n{LEAD_NOTE}")
    } else {
        LEGATE_NOTE.to_string()
    };
    if let Some(context) = context.filter(|context| !context.text.is_empty()) {
        note.push_str("\n\n");
        note.push_str(&context.text);
    }
    note
}

/// The prompt with the note before it, for CLIs that have no system prompt flag (Cursor).
pub fn with_legate_note(prompt: &str, context: Option<&ContextNote>) -> String {
    format!("{}\n\n{prompt}", legate_note(false, context))
}

/// The folders a run may read for its project's context: the context folder always, and the
/// extra folders too for the Lead or a read-only run.
pub(crate) fn context_dirs(context: Option<&ContextNote>, with_extra: bool) -> Vec<String> {
    let Some(context) = context else {
        return Vec::new();
    };
    let mut dirs = vec![context.dir.clone()];
    if with_extra {
        dirs.extend(context.extra.iter().cloned());
    }
    dirs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legate_note_without_context_is_unchanged() {
        assert_eq!(legate_note(false, None), LEGATE_NOTE);
        assert_eq!(
            legate_note(true, None),
            format!("{LEGATE_NOTE}\n\n{LEAD_NOTE}")
        );
        let empty = ContextNote {
            text: String::new(),
            dir: "ctx".to_string(),
            extra: Vec::new(),
        };
        assert_eq!(legate_note(false, Some(&empty)), LEGATE_NOTE);
        assert_eq!(with_legate_note("go", None), format!("{LEGATE_NOTE}\n\ngo"));
    }
}
