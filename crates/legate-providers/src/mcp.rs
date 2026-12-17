//! A loopback MCP server of Legate's (a job's screen, or its code tools) as each CLI is told
//! about it.

use std::path::{Path, PathBuf};

use legate_core::BridgeInfo;

use crate::error::ProviderError;

/// Claude Code's names for a server's tools: `mcp__computer__browser`.
pub fn claude_tools(server: &str, info: &BridgeInfo) -> Vec<String> {
    info.tools
        .iter()
        .map(|tool| format!("mcp__{server}__{tool}"))
        .collect()
}

/// Where a Claude run's config for `server` goes: Legate's temp folder, never the job's folder.
pub fn claude_config_path(server: &str, info: &BridgeInfo) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    info.url.hash(&mut hash);
    info.token.hash(&mut hash);
    std::env::temp_dir()
        .join("legate")
        .join(format!("{server}-mcp-{:016x}.json", hash.finish()))
}

/// Write the `--mcp-config` file for `server` in a Claude run.
pub fn write_claude_config(server: &str, info: &BridgeInfo) -> Result<PathBuf, ProviderError> {
    let path = claude_config_path(server, info);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let body = serde_json::json!({
        "mcpServers": {
            server: {
                "type": "http",
                "url": info.url,
                "headers": { "Authorization": format!("Bearer {}", info.token) }
            }
        }
    })
    .to_string();
    if std::fs::read_to_string(&path).ok().as_deref() != Some(body.as_str()) {
        std::fs::write(&path, body)?;
    }
    Ok(path)
}

/// Codex `-c` overrides that add `server`. The token comes from the env var `token_env`.
pub fn codex_overrides(server: &str, token_env: &str, info: &BridgeInfo) -> Vec<String> {
    vec![
        "-c".to_string(),
        format!(
            "mcp_servers.{server}.url={}",
            serde_json::to_string(&info.url).unwrap_or_default()
        ),
        "-c".to_string(),
        format!("mcp_servers.{server}.bearer_token_env_var=\"{token_env}\""),
    ]
}

/// A file Legate changed in a job's folder for a Cursor run, and how to put it back.
struct Kept {
    path: PathBuf,
    /// What was there before; `None` when Legate created the file.
    before: Option<Vec<u8>>,
}

/// Put back what [`cursor_files`] changed.
pub struct CursorRestore {
    kept: Vec<Kept>,
    created_dir: Option<PathBuf>,
}

impl CursorRestore {
    pub fn restore(self) {
        for kept in self.kept {
            match kept.before {
                Some(bytes) => {
                    let _ = std::fs::write(&kept.path, bytes);
                }
                None => {
                    let _ = std::fs::remove_file(&kept.path);
                }
            }
        }
        if let Some(dir) = self.created_dir {
            let empty = std::fs::read_dir(&dir)
                .map(|mut entries| entries.next().is_none())
                .unwrap_or(false);
            if empty {
                let _ = std::fs::remove_dir(&dir);
            }
        }
    }
}

/// Cursor reads MCP servers and permissions from the job folder's `.cursor/`. Add Legate's
/// `servers` to `mcp.json` and allow their tools in `cli.json`, keeping whatever the project has
/// there, and return how to put both back. `allow` is the permission list a worker without them
/// would get (the edit permissions, or nothing).
pub fn cursor_files(
    cwd: &Path,
    servers: &[(&str, &BridgeInfo)],
    allow: &[&str],
    deny: &[&str],
) -> Result<CursorRestore, ProviderError> {
    let dir = cwd.join(".cursor");
    let created_dir = (!dir.exists()).then(|| dir.clone());
    std::fs::create_dir_all(&dir)?;
    let mut kept = Vec::new();

    let mcp_path = dir.join("mcp.json");
    let mcp_before = std::fs::read(&mcp_path).ok();
    let mut mcp: serde_json::Value = mcp_before
        .as_deref()
        .and_then(|bytes| serde_json::from_slice(bytes).ok())
        .filter(serde_json::Value::is_object)
        .unwrap_or_else(|| serde_json::json!({}));
    if !mcp["mcpServers"].is_object() {
        mcp["mcpServers"] = serde_json::json!({});
    }
    for (server, info) in servers {
        mcp["mcpServers"][*server] = serde_json::json!({
            "url": info.url,
            "headers": { "Authorization": format!("Bearer {}", info.token) }
        });
    }
    std::fs::write(&mcp_path, mcp.to_string())?;
    kept.push(Kept {
        path: mcp_path,
        before: mcp_before,
    });

    let cli_path = dir.join("cli.json");
    let cli_before = std::fs::read(&cli_path).ok();
    let mut cli: serde_json::Value = cli_before
        .as_deref()
        .and_then(|bytes| serde_json::from_slice(bytes).ok())
        .filter(serde_json::Value::is_object)
        .unwrap_or_else(|| serde_json::json!({ "permissions": { "allow": allow, "deny": deny } }));
    if !cli["permissions"].is_object() {
        cli["permissions"] = serde_json::json!({ "allow": [], "deny": [] });
    }
    if !cli["permissions"]["allow"].is_array() {
        cli["permissions"]["allow"] = serde_json::json!([]);
    }
    if let Some(list) = cli["permissions"]["allow"].as_array_mut() {
        for (server, _) in servers {
            let rule = format!("Mcp({server}:*)");
            if !list.iter().any(|item| item.as_str() == Some(rule.as_str())) {
                list.push(serde_json::Value::String(rule));
            }
        }
    }
    std::fs::write(&cli_path, cli.to_string())?;
    kept.push(Kept {
        path: cli_path,
        before: cli_before,
    });
    Ok(CursorRestore { kept, created_dir })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen() -> BridgeInfo {
        BridgeInfo {
            url: "http://127.0.0.1:5000/mcp".to_string(),
            token: "tok".to_string(),
            tools: vec!["computer".to_string()],
        }
    }

    fn tools() -> BridgeInfo {
        BridgeInfo {
            url: "http://127.0.0.1:5001/mcp".to_string(),
            token: "tools".to_string(),
            tools: vec!["outline".to_string()],
        }
    }

    #[test]
    fn cursor_files_keep_the_projects_own_and_put_everything_back() {
        let root =
            std::env::temp_dir().join(format!("legate-cursor-screen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        // A folder with no .cursor: everything Legate writes goes away after.
        std::fs::create_dir_all(&root).unwrap();
        let restore = cursor_files(
            &root,
            &[("computer", &screen())],
            &["Read(**)"],
            &["Shell(*)"],
        )
        .unwrap();
        let cli: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join(".cursor/cli.json")).unwrap())
                .unwrap();
        assert_eq!(
            cli["permissions"]["allow"],
            serde_json::json!(["Read(**)", "Mcp(computer:*)"])
        );
        assert_eq!(cli["permissions"]["deny"], serde_json::json!(["Shell(*)"]));
        restore.restore();
        assert!(!root.join(".cursor").exists());

        // A project with its own MCP servers and permissions keeps them.
        std::fs::create_dir_all(root.join(".cursor")).unwrap();
        let own_mcp = r#"{"mcpServers":{"db":{"command":"db-mcp"}}}"#;
        let own_cli = r#"{"permissions":{"allow":["Shell(npm test)"],"deny":[]}}"#;
        std::fs::write(root.join(".cursor/mcp.json"), own_mcp).unwrap();
        std::fs::write(root.join(".cursor/cli.json"), own_cli).unwrap();
        let restore = cursor_files(
            &root,
            &[("computer", &screen()), ("legate-tools", &tools())],
            &[],
            &[],
        )
        .unwrap();
        let mcp: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join(".cursor/mcp.json")).unwrap())
                .unwrap();
        assert_eq!(mcp["mcpServers"]["db"]["command"], "db-mcp");
        assert_eq!(
            mcp["mcpServers"]["computer"]["url"],
            "http://127.0.0.1:5000/mcp"
        );
        assert_eq!(
            mcp["mcpServers"]["legate-tools"]["headers"]["Authorization"],
            "Bearer tools"
        );
        let cli: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join(".cursor/cli.json")).unwrap())
                .unwrap();
        assert_eq!(
            cli["permissions"]["allow"],
            serde_json::json!(["Shell(npm test)", "Mcp(computer:*)", "Mcp(legate-tools:*)"])
        );
        restore.restore();
        assert_eq!(
            std::fs::read_to_string(root.join(".cursor/mcp.json")).unwrap(),
            own_mcp
        );
        assert_eq!(
            std::fs::read_to_string(root.join(".cursor/cli.json")).unwrap(),
            own_cli
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
