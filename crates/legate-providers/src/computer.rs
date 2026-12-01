//! A job's screen, as each CLI is told about it: one MCP server called `computer` with the
//! `computer`, `browser` and `screen` tools, served by Legate on 127.0.0.1.

use std::path::{Path, PathBuf};

use legate_core::BridgeInfo;

use crate::error::ProviderError;

/// The MCP server's name in each CLI's config.
pub const SERVER: &str = "computer";

/// What a worker with a screen is told, once.
pub const NOTE: &str = "This job has a screen of its own, through the computer MCP server: the computer tool sees and drives it with screenshots, mouse and keyboard; on a browser screen the browser tool works with pages directly (snapshot, then click or type by ref), which is faster and surer. Look before you act, and check the result after. Never type passwords, payment details or other secrets, and never get past a CAPTCHA or a sign-in yourself: use the screen tool's ask_person to hand the screen to the person and wait. In your final answer, say what you did on the screen and what you saw.";

/// Claude Code's names for the screen's tools: `mcp__computer__browser`.
pub fn claude_tools(screen: &BridgeInfo) -> Vec<String> {
    screen
        .tools
        .iter()
        .map(|tool| format!("mcp__{SERVER}__{tool}"))
        .collect()
}

/// Where a Claude run's screen config goes: Legate's temp folder, never the job's own folder.
pub fn claude_config_path(screen: &BridgeInfo) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    screen.url.hash(&mut hash);
    screen.token.hash(&mut hash);
    std::env::temp_dir()
        .join("legate")
        .join(format!("computer-mcp-{:016x}.json", hash.finish()))
}

/// Write the `--mcp-config` file for a Claude run with a screen.
pub fn write_claude_config(screen: &BridgeInfo) -> Result<PathBuf, ProviderError> {
    let path = claude_config_path(screen);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let body = serde_json::json!({
        "mcpServers": {
            SERVER: {
                "type": "http",
                "url": screen.url,
                "headers": { "Authorization": format!("Bearer {}", screen.token) }
            }
        }
    })
    .to_string();
    if std::fs::read_to_string(&path).ok().as_deref() != Some(body.as_str()) {
        std::fs::write(&path, body)?;
    }
    Ok(path)
}

/// Codex `-c` overrides that add the screen's server. The token comes from
/// [`CODEX_TOKEN_ENV`].
pub fn codex_overrides(screen: &BridgeInfo) -> Vec<String> {
    vec![
        "-c".to_string(),
        format!(
            "mcp_servers.{SERVER}.url={}",
            serde_json::to_string(&screen.url).unwrap_or_default()
        ),
        "-c".to_string(),
        format!("mcp_servers.{SERVER}.bearer_token_env_var=\"{CODEX_TOKEN_ENV}\""),
    ]
}

pub const CODEX_TOKEN_ENV: &str = "LEGATE_SCREEN_TOKEN";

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

/// Cursor reads MCP servers and permissions from the job folder's `.cursor/`. Add the screen's
/// server to `mcp.json` and allow its tools in `cli.json`, keeping whatever the project has
/// there, and return how to put both back. `allow` is the permission list a worker without a
/// screen would get (the edit permissions, or nothing).
pub fn cursor_files(
    cwd: &Path,
    screen: &BridgeInfo,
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
    mcp["mcpServers"][SERVER] = serde_json::json!({
        "url": screen.url,
        "headers": { "Authorization": format!("Bearer {}", screen.token) }
    });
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
    let rule = format!("Mcp({SERVER}:*)");
    if let Some(list) = cli["permissions"]["allow"].as_array_mut()
        && !list.iter().any(|item| item.as_str() == Some(rule.as_str()))
    {
        list.push(serde_json::Value::String(rule));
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
            tools: vec![
                "computer".to_string(),
                "browser".to_string(),
                "screen".to_string(),
            ],
        }
    }

    #[test]
    fn claude_sees_the_tools_under_the_computer_server() {
        assert_eq!(
            claude_tools(&screen()),
            [
                "mcp__computer__computer",
                "mcp__computer__browser",
                "mcp__computer__screen"
            ]
        );
        let path = write_claude_config(&screen()).unwrap();
        let written: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            written["mcpServers"]["computer"]["url"],
            "http://127.0.0.1:5000/mcp"
        );
        assert_eq!(
            written["mcpServers"]["computer"]["headers"]["Authorization"],
            "Bearer tok"
        );
        assert_eq!(
            codex_overrides(&screen())[1],
            "mcp_servers.computer.url=\"http://127.0.0.1:5000/mcp\""
        );
    }

    #[test]
    fn cursor_files_keep_the_projects_own_and_put_everything_back() {
        let root =
            std::env::temp_dir().join(format!("legate-cursor-screen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        // A folder with no .cursor: everything Legate writes goes away after.
        std::fs::create_dir_all(&root).unwrap();
        let restore = cursor_files(&root, &screen(), &["Read(**)"], &["Shell(*)"]).unwrap();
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
        let restore = cursor_files(&root, &screen(), &[], &[]).unwrap();
        let mcp: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join(".cursor/mcp.json")).unwrap())
                .unwrap();
        assert_eq!(mcp["mcpServers"]["db"]["command"], "db-mcp");
        assert_eq!(
            mcp["mcpServers"]["computer"]["url"],
            "http://127.0.0.1:5000/mcp"
        );
        let cli: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join(".cursor/cli.json")).unwrap())
                .unwrap();
        assert_eq!(
            cli["permissions"]["allow"],
            serde_json::json!(["Shell(npm test)", "Mcp(computer:*)"])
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

/// A step title for a call to one of the screen's tools: "Opened https://…", "Clicked at
/// 640, 212", "Asked you: sign in". `None` for other tools.
pub fn step_title(tool: &str, input: &serde_json::Value) -> Option<String> {
    let text = |key: &str| input.get(key).and_then(serde_json::Value::as_str).map(clip);
    let action = input
        .get("action")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    let point = || {
        input
            .get("coordinate")
            .and_then(serde_json::Value::as_array)
            .filter(|pair| pair.len() == 2)
            .map(|pair| {
                format!(
                    " at {}, {}",
                    pair[0].as_f64().unwrap_or(0.0).round(),
                    pair[1].as_f64().unwrap_or(0.0).round()
                )
            })
            .unwrap_or_default()
    };
    let title = match (tool, action) {
        ("computer", "screenshot") => "Looked at the screen".to_string(),
        ("computer", "left_click") => format!("Clicked{}", point()),
        ("computer", "double_click") => format!("Double-clicked{}", point()),
        ("computer", "triple_click") => format!("Triple-clicked{}", point()),
        ("computer", "right_click") => format!("Right-clicked{}", point()),
        ("computer", "mouse_move") => format!("Moved the mouse{}", point()),
        ("computer", "left_click_drag") => format!("Dragged to{}", point()),
        ("computer", "type") => "Typed".to_string(),
        ("computer", "key") => format!("Pressed {}", text("text").unwrap_or_default()),
        ("computer", "scroll") => format!(
            "Scrolled {}",
            text("scroll_direction").unwrap_or_else(|| "down".to_string())
        ),
        ("computer", "zoom") => "Zoomed in".to_string(),
        ("computer", "wait") => "Waited".to_string(),
        ("browser", "navigate") => format!("Opened {}", text("url").unwrap_or_default()),
        ("browser", "snapshot") => "Read the page".to_string(),
        ("browser", "text") => "Read the page's text".to_string(),
        ("browser", "find") => format!("Looked for \"{}\"", text("text").unwrap_or_default()),
        ("browser", "click") => format!("Clicked {}", text("ref").unwrap_or_default()),
        ("browser", "type") => format!("Typed into {}", text("ref").unwrap_or_default()),
        ("browser", "select") => format!("Chose in {}", text("ref").unwrap_or_default()),
        ("browser", "press") => format!(
            "Pressed {}",
            text("key").or_else(|| text("text")).unwrap_or_default()
        ),
        ("browser", "back") => "Went back".to_string(),
        ("browser", "wait_for") => format!("Waited for \"{}\"", text("text").unwrap_or_default()),
        ("screen", "ask_person") => format!("Asked you: {}", text("reason").unwrap_or_default()),
        ("screen", "launch") => format!("Started {}", text("command").unwrap_or_default()),
        ("screen", _) => "Checked the screen".to_string(),
        ("computer" | "browser", other) => format!("{tool}: {other}"),
        _ => return None,
    };
    Some(title.trim_end().to_string())
}

fn clip(text: &str) -> String {
    let line = text.lines().next().unwrap_or("");
    if line.chars().count() > 80 {
        format!("{}…", line.chars().take(79).collect::<String>())
    } else {
        line.to_string()
    }
}

#[cfg(test)]
mod title_tests {
    use super::step_title;
    use serde_json::json;

    #[test]
    fn screen_steps_say_what_happened() {
        assert_eq!(
            step_title(
                "browser",
                &json!({"action": "navigate", "url": "https://example.com"})
            )
            .as_deref(),
            Some("Opened https://example.com")
        );
        assert_eq!(
            step_title(
                "computer",
                &json!({"action": "left_click", "coordinate": [640.4, 212]})
            )
            .as_deref(),
            Some("Clicked at 640, 212")
        );
        assert_eq!(
            step_title(
                "screen",
                &json!({"action": "ask_person", "reason": "Sign in"})
            )
            .as_deref(),
            Some("Asked you: Sign in")
        );
        assert_eq!(step_title("send_job", &json!({})), None);
    }
}
