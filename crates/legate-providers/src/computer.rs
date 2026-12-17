//! A job's screen, as each CLI is told about it: one MCP server called `computer` with the
//! `computer`, `browser` and `screen` tools, served by Legate on 127.0.0.1.

/// The MCP server's name in each CLI's config.
pub const SERVER: &str = "computer";

/// What a worker with a screen is told, once.
pub const NOTE: &str = "This job has a screen of its own, through the computer MCP server: the computer tool sees and drives it with screenshots, mouse and keyboard; on a browser screen the browser tool works with pages directly (snapshot, then click or type by ref), which is faster and surer. Look before you act, and check the result after. Never type passwords, payment details or other secrets, and never get past a CAPTCHA or a sign-in yourself: use the screen tool's ask_person to hand the screen to the person and wait. In your final answer, say what you did on the screen and what you saw.";

/// The env var a Codex run reads the screen server's token from.
pub const CODEX_TOKEN_ENV: &str = "LEGATE_SCREEN_TOKEN";

#[cfg(test)]
mod tests {
    use super::*;
    use legate_core::BridgeInfo;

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
            crate::mcp::claude_tools(SERVER, &screen()),
            [
                "mcp__computer__computer",
                "mcp__computer__browser",
                "mcp__computer__screen"
            ]
        );
        let path = crate::mcp::write_claude_config(SERVER, &screen()).unwrap();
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
            crate::mcp::codex_overrides(SERVER, CODEX_TOKEN_ENV, &screen())[1],
            "mcp_servers.computer.url=\"http://127.0.0.1:5000/mcp\""
        );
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
