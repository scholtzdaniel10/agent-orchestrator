//! The MCP tools a run gets for its screen: `computer` (pixels, mouse and keys, on any
//! screen), `browser` (page-level tools, on a browser screen) and `screen` (about the screen,
//! and asking the person for help).

use std::sync::{Arc, Weak};
use std::time::Duration;

use base64::Engine;
use legate_bridge::{BridgeTool, ToolContent, ToolError};
use legate_core::{JobAccess, ScreenKind};
use serde_json::{Map, Value, json};

use crate::error::{ScreenError, ScreenResult};
use crate::hub::{Entry, Hub, lock};
use crate::screen::{Action, Button, Shot};

pub const COMPUTER: &str = "computer";
pub const BROWSER: &str = "browser";
pub const SCREEN: &str = "screen";

/// How long an action waits for the screen to settle before its screenshot.
const SETTLE: Duration = Duration::from_millis(350);
/// Zoom pictures' longer side.
const ZOOM_SIDE: u32 = 1024;
/// Characters of page text returned at most.
const TEXT_LIMIT: usize = 20_000;

/// The tools for one screen.
pub(crate) fn screen_tools(
    hub: Weak<Hub>,
    id: &str,
    kind: ScreenKind,
    access: JobAccess,
) -> Vec<BridgeTool> {
    let mut tools = Vec::new();
    {
        let hub = hub.clone();
        let id = id.to_string();
        tools.push(BridgeTool::with_content(
            COMPUTER,
            computer_description(kind),
            computer_schema(),
            move |args| {
                let hub = hub.clone();
                let id = id.clone();
                async move { computer(hub, &id, args).await }
            },
        ));
    }
    if kind == ScreenKind::Browser {
        let hub = hub.clone();
        let id = id.to_string();
        tools.push(BridgeTool::with_content(
            BROWSER,
            BROWSER_DESCRIPTION,
            browser_schema(),
            move |args| {
                let hub = hub.clone();
                let id = id.clone();
                async move { browser(hub, &id, args).await }
            },
        ));
    }
    {
        let id = id.to_string();
        let can_launch = kind == ScreenKind::Virtual && access == JobAccess::Full;
        tools.push(BridgeTool::with_content(
            SCREEN,
            screen_description(kind, can_launch),
            screen_schema(kind == ScreenKind::Virtual),
            move |args| {
                let hub = hub.clone();
                let id = id.clone();
                async move { screen(hub, &id, args, can_launch).await }
            },
        ));
    }
    tools
}

fn computer_description(kind: ScreenKind) -> String {
    let what = match kind {
        ScreenKind::Browser => {
            "a web browser (only the page area: there is no address bar here; use the browser tool to open pages)"
        }
        ScreenKind::Virtual => "a Linux desktop on a virtual display",
        ScreenKind::Desktop => {
            "the person's own Windows desktop. Be careful: this is their real computer. If they use the mouse or keyboard you are paused until they stop"
        }
    };
    format!(
        "See and use {what} with the mouse and keyboard. Start with action screenshot. Coordinates are pixels in the newest screenshot. Every action except screenshot, zoom and cursor_position returns a fresh screenshot of the result. Actions: screenshot; left_click, right_click, middle_click, double_click, triple_click (coordinate, optional text naming modifier keys held, as \"shift\" or \"ctrl\"); mouse_move (coordinate); left_click_drag (start_coordinate to coordinate); left_mouse_down, left_mouse_up; type (text; \\n presses Enter); key (text: one combination in xdotool style, as \"ctrl+l\", \"Return\", \"shift+Tab\"); hold_key (text, duration in seconds); scroll (coordinate, scroll_direction, scroll_amount in wheel clicks); wait (duration in seconds); zoom (region [x0, y0, x1, y1], to read small text); cursor_position."
    )
}

const BROWSER_DESCRIPTION: &str = "Work with web pages in this screen's browser at the page level, which is faster and surer than pixels. Use snapshot to read the page as an outline: every control has a ref (like e12) that click, type, select and hover take. Refs last until the page changes; take a new snapshot after. Actions: navigate (url); back; forward; reload; snapshot; click (ref, optional double); type (ref, text, optional clear to replace what is there, optional submit to press Enter); select (ref, values: options of a drop-down list by text or value); hover (ref); press (key: one combination, as \"Enter\" or \"ctrl+a\", sent to what has focus); text (the page's readable text); find (text: lines that contain it); wait_for (text, optional gone, optional seconds); dialog (accept, optional text: answer a confirm or prompt dialog); tabs; new_tab (optional url); select_tab (index); close_tab (index). Sites the person has signed in to on Legate's browser stay signed in. Never type passwords, card numbers or other secrets: ask the person with the screen tool instead.";

fn screen_description(kind: ScreenKind, can_launch: bool) -> String {
    let mut text = "About this screen, and asking the person for help. Actions: info (what the screen is and what it shows); ask_person (reason): hand the screen to the person and wait until they give it back, for anything you must not or cannot do yourself, such as signing in, typing a password or payment details, solving a CAPTCHA, or a decision that is theirs; the reason is shown to them, so say plainly what you need.".to_string();
    if kind == ScreenKind::Virtual {
        if can_launch {
            text.push_str(" launch (command): start a program on the virtual desktop, as \"firefox https://example.com\" or \"xterm\".");
        } else {
            text.push_str(" Starting programs (launch) needs a job with full access.");
        }
    }
    text
}

fn computer_schema() -> Value {
    json!({
        "type": "object",
        "required": ["action"],
        "properties": {
            "action": { "type": "string", "enum": [
                "screenshot", "left_click", "right_click", "middle_click", "double_click",
                "triple_click", "mouse_move", "left_click_drag", "left_mouse_down",
                "left_mouse_up", "type", "key", "hold_key", "scroll", "wait", "zoom",
                "cursor_position"
            ]},
            "coordinate": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2 },
            "start_coordinate": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2 },
            "text": { "type": "string" },
            "scroll_direction": { "type": "string", "enum": ["up", "down", "left", "right"] },
            "scroll_amount": { "type": "number", "minimum": 1, "maximum": 30 },
            "duration": { "type": "number", "minimum": 0, "maximum": 30 },
            "region": { "type": "array", "items": { "type": "number" }, "minItems": 4, "maxItems": 4 }
        }
    })
}

fn browser_schema() -> Value {
    json!({
        "type": "object",
        "required": ["action"],
        "properties": {
            "action": { "type": "string", "enum": [
                "navigate", "back", "forward", "reload", "snapshot", "click", "type", "select",
                "hover", "press", "text", "find", "wait_for", "dialog", "tabs", "new_tab",
                "select_tab", "close_tab"
            ]},
            "url": { "type": "string" },
            "ref": { "type": "string" },
            "text": { "type": "string" },
            "values": { "type": "array", "items": { "type": "string" } },
            "key": { "type": "string" },
            "clear": { "type": "boolean" },
            "submit": { "type": "boolean" },
            "double": { "type": "boolean" },
            "gone": { "type": "boolean" },
            "accept": { "type": "boolean" },
            "seconds": { "type": "number", "minimum": 0.5, "maximum": 60 },
            "index": { "type": "integer", "minimum": 0 }
        }
    })
}

fn screen_schema(virtual_desktop: bool) -> Value {
    let mut actions = vec!["info", "ask_person"];
    if virtual_desktop {
        actions.push("launch");
    }
    json!({
        "type": "object",
        "required": ["action"],
        "properties": {
            "action": { "type": "string", "enum": actions },
            "reason": { "type": "string", "maxLength": 600 },
            "command": { "type": "string", "maxLength": 2000 }
        }
    })
}

// ---- Arguments ----------------------------------------------------------------------------

fn text_arg(args: &Map<String, Value>, key: &str) -> Option<String> {
    args.get(key).and_then(Value::as_str).map(str::to_string)
}

fn need_text(args: &Map<String, Value>, key: &str, action: &str) -> ScreenResult<String> {
    text_arg(args, key)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| ScreenError::Invalid(format!("{action} needs {key}")))
}

fn point(args: &Map<String, Value>, key: &str, action: &str) -> ScreenResult<(f64, f64)> {
    let pair = args
        .get(key)
        .and_then(Value::as_array)
        .filter(|pair| pair.len() == 2)
        .ok_or_else(|| ScreenError::Invalid(format!("{action} needs {key} as [x, y]")))?;
    match (pair[0].as_f64(), pair[1].as_f64()) {
        (Some(x), Some(y)) => Ok((x, y)),
        _ => Err(ScreenError::Invalid(format!("{key} must be two numbers"))),
    }
}

fn modifiers(args: &Map<String, Value>) -> Vec<String> {
    text_arg(args, "text")
        .map(|text| {
            text.split(['+', ' ', ','])
                .map(str::trim)
                .filter(|part| !part.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Turn a `computer` call into an [`Action`], or `None` for the actions that are not input.
pub(crate) fn computer_action(
    args: &Map<String, Value>,
    mouse: (f64, f64),
) -> ScreenResult<Option<Action>> {
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .ok_or_else(|| ScreenError::Invalid("action is required".to_string()))?;
    let click = |button: Button, count: u8| -> ScreenResult<Option<Action>> {
        let (x, y) = match args.get("coordinate") {
            Some(_) => point(args, "coordinate", action)?,
            None => mouse,
        };
        Ok(Some(Action::Click {
            x,
            y,
            button,
            count,
            modifiers: modifiers(args),
        }))
    };
    match action {
        "screenshot" | "zoom" | "wait" | "cursor_position" => Ok(None),
        "left_click" => click(Button::Left, 1),
        "right_click" => click(Button::Right, 1),
        "middle_click" => click(Button::Middle, 1),
        "double_click" => click(Button::Left, 2),
        "triple_click" => click(Button::Left, 3),
        "mouse_move" => {
            let (x, y) = point(args, "coordinate", action)?;
            Ok(Some(Action::Move { x, y }))
        }
        "left_click_drag" => {
            let from = match args.get("start_coordinate") {
                Some(_) => point(args, "start_coordinate", action)?,
                None => mouse,
            };
            let to = point(args, "coordinate", action)?;
            Ok(Some(Action::Drag { from, to }))
        }
        "left_mouse_down" | "left_mouse_up" => {
            let (x, y) = match args.get("coordinate") {
                Some(_) => point(args, "coordinate", action)?,
                None => mouse,
            };
            Ok(Some(if action == "left_mouse_down" {
                Action::MouseDown {
                    x,
                    y,
                    button: Button::Left,
                }
            } else {
                Action::MouseUp {
                    x,
                    y,
                    button: Button::Left,
                }
            }))
        }
        "type" => {
            let text = text_arg(args, "text")
                .ok_or_else(|| ScreenError::Invalid("type needs text".to_string()))?;
            Ok(Some(Action::Type { text }))
        }
        "key" => Ok(Some(Action::Key {
            combo: need_text(args, "text", action)?,
        })),
        "hold_key" => {
            let seconds = args.get("duration").and_then(Value::as_f64).unwrap_or(0.5);
            Ok(Some(Action::HoldKey {
                combo: need_text(args, "text", action)?,
                millis: (seconds.clamp(0.0, 10.0) * 1000.0) as u64,
            }))
        }
        "scroll" => {
            let (x, y) = match args.get("coordinate") {
                Some(_) => point(args, "coordinate", action)?,
                None => mouse,
            };
            let amount = args
                .get("scroll_amount")
                .and_then(Value::as_f64)
                .unwrap_or(3.0)
                .clamp(1.0, 30.0);
            let (dx, dy) = match args.get("scroll_direction").and_then(Value::as_str) {
                Some("up") => (0.0, -amount),
                Some("down") | None => (0.0, amount),
                Some("left") => (-amount, 0.0),
                Some("right") => (amount, 0.0),
                Some(other) => {
                    return Err(ScreenError::Invalid(format!(
                        "scroll_direction must be up, down, left or right, not {other}"
                    )));
                }
            };
            Ok(Some(Action::Scroll { x, y, dx, dy }))
        }
        other => Err(ScreenError::Invalid(format!("unknown action: {other}"))),
    }
}

// ---- Replies ------------------------------------------------------------------------------

fn image(shot: &Shot) -> ToolContent {
    ToolContent::Image {
        data: base64::engine::general_purpose::STANDARD.encode(&shot.jpeg),
        mime_type: "image/jpeg".to_string(),
    }
}

fn where_now(entry: &Entry) -> String {
    let page = entry.screen.page();
    match (
        page.title.filter(|t| !t.is_empty()),
        page.url.filter(|u| !u.is_empty()),
    ) {
        (Some(title), Some(url)) => format!(" Now showing \"{title}\" ({url})."),
        (None, Some(url)) => format!(" Now showing {url}."),
        (Some(title), None) => format!(" In front: \"{title}\"."),
        (None, None) => String::new(),
    }
}

fn tool_error(err: ScreenError) -> ToolError {
    ToolError::new(err.to_string())
}

fn hub_and_entry(hub: &Weak<Hub>, id: &str) -> Result<(Arc<Hub>, Arc<Entry>), ToolError> {
    let hub = hub
        .upgrade()
        .ok_or_else(|| ToolError::new("Legate is shutting down"))?;
    let entry = hub.entry(id).map_err(tool_error)?;
    Ok((hub, entry))
}

async fn settle(entry: &Entry) {
    match entry.screen.browser() {
        Some(browser) => browser.settle().await,
        None => tokio::time::sleep(SETTLE).await,
    }
}

async fn computer(
    hub: Weak<Hub>,
    id: &str,
    args: Map<String, Value>,
) -> Result<Vec<ToolContent>, ToolError> {
    let (hub, entry) = hub_and_entry(&hub, id)?;
    let outcome = computer_inner(&hub, &entry, &args).await;
    if let Err(err) = &outcome {
        hub.note_error(&entry, &err.to_string());
    }
    outcome.map_err(tool_error)
}

async fn computer_inner(
    hub: &Arc<Hub>,
    entry: &Arc<Entry>,
    args: &Map<String, Value>,
) -> ScreenResult<Vec<ToolContent>> {
    let mouse = *lock(&entry.mouse);
    let name = args.get("action").and_then(Value::as_str).unwrap_or("");
    let Some(action) = computer_action(args, mouse)? else {
        return match name {
            "screenshot" => {
                let shot = entry.screen.screenshot().await?;
                hub.note_page(entry);
                Ok(vec![
                    ToolContent::Text(format!(
                        "Screenshot, {}x{} pixels.{}",
                        shot.width,
                        shot.height,
                        where_now(entry)
                    )),
                    image(&shot),
                ])
            }
            "zoom" => {
                let region = args
                    .get("region")
                    .and_then(Value::as_array)
                    .filter(|region| region.len() == 4)
                    .and_then(|region| {
                        let values: Vec<f64> = region.iter().filter_map(Value::as_f64).collect();
                        (values.len() == 4).then(|| [values[0], values[1], values[2], values[3]])
                    })
                    .ok_or_else(|| {
                        ScreenError::Invalid("zoom needs region as [x0, y0, x1, y1]".to_string())
                    })?;
                let shot = entry.screen.zoom(region, ZOOM_SIDE).await?;
                Ok(vec![
                    ToolContent::Text(format!(
                        "Zoomed into [{:.0}, {:.0}, {:.0}, {:.0}]. Coordinates for actions are still in the full screenshot.",
                        region[0], region[1], region[2], region[3]
                    )),
                    image(&shot),
                ])
            }
            "wait" => {
                let seconds = args.get("duration").and_then(Value::as_f64).unwrap_or(1.0);
                tokio::time::sleep(Duration::from_secs_f64(seconds.clamp(0.0, 30.0))).await;
                let shot = entry.screen.screenshot().await?;
                hub.note_page(entry);
                Ok(vec![
                    ToolContent::Text(format!("Waited {seconds:.1} s.{}", where_now(entry))),
                    image(&shot),
                ])
            }
            _ => Ok(vec![ToolContent::Text(format!(
                "The mouse is at [{:.0}, {:.0}].",
                mouse.0, mouse.1
            ))]),
        };
    };
    hub.agent_turn(entry).await?;
    entry.screen.act(&action).await?;
    if let Some(at) = action_point(&action) {
        *lock(&entry.mouse) = at;
    }
    let done = action.describe();
    settle(entry).await;
    let shot = entry.screen.screenshot().await?;
    hub.note_action(entry, done.clone());
    Ok(vec![
        ToolContent::Text(format!("{done}.{}", where_now(entry))),
        image(&shot),
    ])
}

fn action_point(action: &Action) -> Option<(f64, f64)> {
    match action {
        Action::Click { x, y, .. }
        | Action::Move { x, y }
        | Action::MouseDown { x, y, .. }
        | Action::MouseUp { x, y, .. }
        | Action::Scroll { x, y, .. } => Some((*x, *y)),
        Action::Drag { to, .. } => Some(*to),
        _ => None,
    }
}

async fn browser(
    hub: Weak<Hub>,
    id: &str,
    args: Map<String, Value>,
) -> Result<Vec<ToolContent>, ToolError> {
    let (hub, entry) = hub_and_entry(&hub, id)?;
    let outcome = browser_inner(&hub, &entry, &args).await;
    match &outcome {
        Ok(_) => hub.note_page(&entry),
        Err(err) => hub.note_error(&entry, &err.to_string()),
    }
    outcome
        .map(|text| vec![ToolContent::Text(text)])
        .map_err(tool_error)
}

async fn browser_inner(
    hub: &Arc<Hub>,
    entry: &Arc<Entry>,
    args: &Map<String, Value>,
) -> ScreenResult<String> {
    let browser = entry
        .screen
        .browser()
        .ok_or_else(|| ScreenError::Unsupported("this screen has no browser".to_string()))?;
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .ok_or_else(|| ScreenError::Invalid("action is required".to_string()))?;
    let reads_only = matches!(action, "snapshot" | "text" | "find" | "tabs" | "wait_for");
    if !reads_only {
        hub.agent_turn(entry).await?;
    }
    let reference = || need_text(args, "ref", action);
    let flag = |key: &str| args.get(key).and_then(Value::as_bool).unwrap_or(false);
    let index = || {
        args.get("index")
            .and_then(Value::as_u64)
            .map(|index| index as usize)
            .ok_or_else(|| ScreenError::Invalid(format!("{action} needs index")))
    };
    let (done, then_snapshot) = match action {
        "navigate" => {
            let page = browser.navigate(&need_text(args, "url", action)?).await?;
            (format!("Opened {}.", page.url.unwrap_or_default()), true)
        }
        "back" => (
            format!(
                "Went back to {}.",
                browser.history(-1).await?.url.unwrap_or_default()
            ),
            true,
        ),
        "forward" => (
            format!(
                "Went forward to {}.",
                browser.history(1).await?.url.unwrap_or_default()
            ),
            true,
        ),
        "reload" => {
            browser.reload().await?;
            ("Reloaded.".to_string(), true)
        }
        "snapshot" => return browser.snapshot().await,
        "click" => {
            let count = if flag("double") { 2 } else { 1 };
            let done = browser
                .click_ref(&reference()?, count, Button::Left)
                .await?;
            browser.settle().await;
            (done, true)
        }
        "type" => {
            let text = text_arg(args, "text").unwrap_or_default();
            let submit = flag("submit");
            let done = browser
                .type_ref(&reference()?, &text, flag("clear"), submit)
                .await?;
            (done, submit)
        }
        "select" => {
            let values: Vec<String> = args
                .get("values")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
            if values.is_empty() {
                return Err(ScreenError::Invalid("select needs values".to_string()));
            }
            let done = browser.select_ref(&reference()?, &values).await?;
            browser.settle().await;
            (done, true)
        }
        "hover" => (browser.hover_ref(&reference()?).await?, false),
        "press" => {
            let key =
                need_text(args, "key", action).or_else(|_| need_text(args, "text", action))?;
            entry
                .screen
                .act(&Action::Key { combo: key.clone() })
                .await?;
            browser.settle().await;
            (format!("Pressed {key}."), false)
        }
        "text" => return browser.text(TEXT_LIMIT).await,
        "find" => return browser.find(&need_text(args, "text", action)?).await,
        "wait_for" => {
            let seconds = args.get("seconds").and_then(Value::as_f64).unwrap_or(10.0);
            return browser
                .wait_for(&need_text(args, "text", action)?, flag("gone"), seconds)
                .await;
        }
        "dialog" => {
            let accept = args.get("accept").and_then(Value::as_bool).unwrap_or(true);
            let done = browser
                .dialog(accept, text_arg(args, "text").as_deref())
                .await?;
            (done, true)
        }
        "tabs" => {
            let tabs = browser.tabs().await?;
            return Ok(tabs
                .iter()
                .enumerate()
                .map(|(index, tab)| {
                    format!(
                        "{index}{} {} ({})",
                        if tab.active { " (current)" } else { "" },
                        if tab.title.is_empty() {
                            "Untitled"
                        } else {
                            &tab.title
                        },
                        tab.url
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"));
        }
        "new_tab" => {
            let page = browser.new_tab(text_arg(args, "url").as_deref()).await?;
            (
                format!("Opened a new tab at {}.", page.url.unwrap_or_default()),
                true,
            )
        }
        "select_tab" => {
            let page = browser.select_tab(index()?).await?;
            (
                format!("Switched to {}.", page.url.unwrap_or_default()),
                true,
            )
        }
        "close_tab" => (browser.close_tab(index()?).await?, true),
        other => return Err(ScreenError::Invalid(format!("unknown action: {other}"))),
    };
    hub.note_action(entry, done.clone());
    if then_snapshot {
        let snapshot = browser.snapshot().await?;
        Ok(format!("{done}\n\n{snapshot}"))
    } else {
        Ok(done)
    }
}

async fn screen(
    hub: Weak<Hub>,
    id: &str,
    args: Map<String, Value>,
    can_launch: bool,
) -> Result<Vec<ToolContent>, ToolError> {
    let (hub, entry) = hub_and_entry(&hub, id)?;
    let action = args.get("action").and_then(Value::as_str).unwrap_or("");
    match action {
        "info" => {
            let info = entry.info();
            let (width, height) = entry.screen.size();
            let mut text = format!(
                "{} ({}), {}x{} pixels. {}",
                info.kind.label(),
                info.mode.label().to_lowercase(),
                width,
                height,
                match info.driver {
                    legate_core::ScreenDriver::Agent => "You are driving it.",
                    legate_core::ScreenDriver::Person =>
                        "The person has it right now; your actions wait until they hand it back.",
                }
            );
            text.push_str(&where_now(&entry));
            Ok(vec![ToolContent::Text(text)])
        }
        "ask_person" => {
            let reason = text_arg(&args, "reason")
                .map(|reason| reason.trim().to_string())
                .filter(|reason| !reason.is_empty())
                .ok_or_else(|| ToolError::new("ask_person needs a reason the person can act on"))?;
            let handed_back = hub.ask_person(&entry, &reason).await.map_err(tool_error)?;
            if !handed_back {
                return Ok(vec![ToolContent::Text(
                    "The person has not handed the screen back yet. Carry on with something else, or ask again later.".to_string(),
                )]);
            }
            let shot = entry.screen.screenshot().await.map_err(tool_error)?;
            hub.note_page(&entry);
            Ok(vec![
                ToolContent::Text(format!(
                    "The person handed the screen back.{} Look before you act: they may have changed things.",
                    where_now(&entry)
                )),
                image(&shot),
            ])
        }
        "launch" => {
            if !can_launch {
                return Err(ToolError::new(
                    "starting programs needs a virtual desktop and a job with full access",
                ));
            }
            hub.agent_turn(&entry).await.map_err(tool_error)?;
            let command = text_arg(&args, "command")
                .filter(|command| !command.trim().is_empty())
                .ok_or_else(|| ToolError::new("launch needs command"))?;
            let started = entry.screen.launch(&command).await.map_err(tool_error)?;
            tokio::time::sleep(Duration::from_secs(2)).await;
            let shot = entry.screen.screenshot().await.map_err(tool_error)?;
            hub.note_action(&entry, format!("Started {command}"));
            Ok(vec![ToolContent::Text(started), image(&shot)])
        }
        other => Err(ToolError::new(format!("unknown action: {other}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap()
    }

    #[test]
    fn computer_calls_become_actions() {
        let mouse = (5.0, 6.0);
        assert_eq!(
            computer_action(
                &args(json!({"action": "double_click", "coordinate": [10, 20]})),
                mouse
            )
            .unwrap(),
            Some(Action::Click {
                x: 10.0,
                y: 20.0,
                button: Button::Left,
                count: 2,
                modifiers: vec![]
            })
        );
        assert_eq!(
            computer_action(
                &args(json!({"action": "left_click", "text": "ctrl+shift"})),
                mouse
            )
            .unwrap(),
            Some(Action::Click {
                x: 5.0,
                y: 6.0,
                button: Button::Left,
                count: 1,
                modifiers: vec!["ctrl".into(), "shift".into()]
            })
        );
        assert_eq!(
            computer_action(&args(json!({"action": "scroll", "coordinate": [1, 2], "scroll_direction": "up", "scroll_amount": 4})), mouse).unwrap(),
            Some(Action::Scroll { x: 1.0, y: 2.0, dx: 0.0, dy: -4.0 })
        );
        assert_eq!(
            computer_action(&args(json!({"action": "left_click_drag", "start_coordinate": [1, 1], "coordinate": [9, 9]})), mouse).unwrap(),
            Some(Action::Drag { from: (1.0, 1.0), to: (9.0, 9.0) })
        );
        assert_eq!(
            computer_action(
                &args(json!({"action": "hold_key", "text": "shift", "duration": 2})),
                mouse
            )
            .unwrap(),
            Some(Action::HoldKey {
                combo: "shift".into(),
                millis: 2000
            })
        );
        assert_eq!(
            computer_action(&args(json!({"action": "screenshot"})), mouse).unwrap(),
            None
        );
        assert!(computer_action(&args(json!({"action": "type"})), mouse).is_err());
        assert!(
            computer_action(
                &args(json!({"action": "mouse_move", "coordinate": [1]})),
                mouse
            )
            .is_err()
        );
        assert!(computer_action(&args(json!({"action": "teleport"})), mouse).is_err());
    }

    #[test]
    fn only_browsers_get_page_tools_and_only_full_virtual_jobs_launch() {
        let names = |kind, access| -> Vec<String> {
            screen_tools(Weak::new(), "s1", kind, access)
                .into_iter()
                .map(|tool| tool.name)
                .collect()
        };
        assert_eq!(
            names(ScreenKind::Browser, JobAccess::Read),
            ["computer", "browser", "screen"]
        );
        assert_eq!(
            names(ScreenKind::Desktop, JobAccess::Full),
            ["computer", "screen"]
        );
        assert!(
            screen_description(ScreenKind::Virtual, false).contains("needs a job with full access")
        );
        assert!(screen_description(ScreenKind::Virtual, true).contains("launch (command)"));
        assert_eq!(
            screen_schema(true)["properties"]["action"]["enum"][2],
            "launch"
        );
    }
}
