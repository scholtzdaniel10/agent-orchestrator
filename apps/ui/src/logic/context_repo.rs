//! Text for Settings → Project context.

use legate_core::{ContextRepoStatus, GithubRepo};

use super::usage_format::ago_phrase;

const REPO_NAME: &str = "legate-context";

/// What the repo field starts with: `{login}/legate-context`.
pub fn default_repo_name(login: Option<&str>) -> String {
    match login.map(str::trim).filter(|login| !login.is_empty()) {
        Some(login) => format!("{login}/{REPO_NAME}"),
        None => REPO_NAME.to_string(),
    }
}

/// A linked repo's sync state: its last error, else when it last synced.
pub fn sync_line(repo: &ContextRepoStatus, now: i64) -> String {
    if let Some(error) = &repo.last_error {
        return error.clone();
    }
    match repo.last_sync {
        Some(at) => format!("Synced {}", ago_phrase(at, now)),
        None => "Not synced yet".to_string(),
    }
}

/// The person's private repos that are not linked yet.
pub fn unlinked_private(repos: &[GithubRepo], linked: &[String]) -> Vec<String> {
    repos
        .iter()
        .filter(|repo| repo.is_private && !linked.contains(&repo.name_with_owner))
        .map(|repo| repo.name_with_owner.clone())
        .collect()
}

pub fn entries_line(count: usize) -> String {
    if count == 1 {
        "1 entry".to_string()
    } else {
        format!("{count} entries")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(name: &str, private: bool) -> GithubRepo {
        GithubRepo {
            name_with_owner: name.to_string(),
            description: String::new(),
            is_private: private,
            updated_at: String::new(),
        }
    }

    #[test]
    fn default_repo_name_uses_the_login() {
        assert_eq!(default_repo_name(Some("ada")), "ada/legate-context");
        assert_eq!(default_repo_name(Some("  ")), "legate-context");
        assert_eq!(default_repo_name(None), "legate-context");
    }

    #[test]
    fn sync_line_shows_the_error_first() {
        let mut status = ContextRepoStatus {
            name_with_owner: "ada/notes".to_string(),
            is_default: true,
            last_sync: None,
            last_error: None,
        };
        assert_eq!(sync_line(&status, 0), "Not synced yet");
        status.last_sync = Some(0);
        assert_eq!(sync_line(&status, 5 * 60_000), "Synced 5 min ago");
        status.last_error = Some("push rejected".to_string());
        assert_eq!(sync_line(&status, 5 * 60_000), "push rejected");
    }

    #[test]
    fn unlinked_private_repos_only() {
        let list = [
            repo("ada/open", false),
            repo("ada/notes", true),
            repo("ada/ctx", true),
        ];
        assert_eq!(
            unlinked_private(&list, &["ada/ctx".to_string()]),
            ["ada/notes"]
        );
    }

    #[test]
    fn entries_line_counts() {
        assert_eq!(entries_line(1), "1 entry");
        assert_eq!(entries_line(0), "0 entries");
        assert_eq!(entries_line(12), "12 entries");
    }
}
