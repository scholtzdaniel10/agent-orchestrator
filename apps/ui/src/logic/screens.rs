//! The Screens panel's arithmetic and wording: where a click on the live view lands, which key
//! the person pressed, and what each screen is doing.

use legate_core::{ScreenDriver, ScreenInfo, ScreenKind, ScreenMode, ScreenState};

/// The choices a job's computer picker offers, as `(value, label)`. The values are what
/// `ComputerUse::parse_short` reads.
pub const COMPUTER_CHOICES: [(&str, &str); 5] = [
    ("none", "No computer"),
    ("browser", "Browser, in the background"),
    ("visible-browser", "Browser, visible"),
    ("virtual-desktop", "Virtual desktop"),
    ("my-desktop", "My desktop"),
];

/// Where a point on the live view falls in the screen's picture, when the picture is shown
/// whole inside its box (`object-fit: contain`). `None` for the bars around it.
#[allow(clippy::too_many_arguments)]
pub fn picture_point(
    x: f64,
    y: f64,
    left: f64,
    top: f64,
    box_w: f64,
    box_h: f64,
    picture_w: f64,
    picture_h: f64,
) -> Option<(f64, f64)> {
    if box_w <= 0.0 || box_h <= 0.0 || picture_w <= 0.0 || picture_h <= 0.0 {
        return None;
    }
    let scale = (box_w / picture_w).min(box_h / picture_h);
    let shown_w = picture_w * scale;
    let shown_h = picture_h * scale;
    let offset_x = left + (box_w - shown_w) / 2.0;
    let offset_y = top + (box_h - shown_h) / 2.0;
    let px = (x - offset_x) / scale;
    let py = (y - offset_y) / scale;
    if px < 0.0 || py < 0.0 || px > picture_w || py > picture_h {
        return None;
    }
    Some((px.round(), py.round()))
}

/// What a key press in the live view sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyPress {
    /// A character to type.
    Text(String),
    /// A combination in xdotool style: `ctrl+l`, `Return`.
    Combo(String),
}

/// A browser `KeyboardEvent` as what the screen should get. Modifier keys alone send nothing.
pub fn key_press(key: &str, ctrl: bool, alt: bool, shift: bool, meta: bool) -> Option<KeyPress> {
    let named = match key {
        "Control" | "Shift" | "Alt" | "Meta" | "AltGraph" | "CapsLock" | "Dead"
        | "Unidentified" => {
            return None;
        }
        "Enter" => "Return",
        "Backspace" => "BackSpace",
        "Tab" => "Tab",
        "Escape" => "Escape",
        "Delete" => "Delete",
        "Insert" => "Insert",
        "Home" => "Home",
        "End" => "End",
        "PageUp" => "Page_Up",
        "PageDown" => "Page_Down",
        "ArrowLeft" => "Left",
        "ArrowRight" => "Right",
        "ArrowUp" => "Up",
        "ArrowDown" => "Down",
        " " if !(ctrl || alt || meta) => return Some(KeyPress::Text(" ".to_string())),
        " " => "space",
        other => {
            let mut chars = other.chars();
            let first = chars.next()?;
            let single = chars.next().is_none();
            if single && !(ctrl || alt || meta) {
                return Some(KeyPress::Text(other.to_string()));
            }
            if single {
                let lower = first.to_lowercase().to_string();
                return Some(KeyPress::Combo(join(ctrl, alt, shift, meta, &lower)));
            }
            if other.len() <= 3 && other.starts_with('F') && other[1..].parse::<u8>().is_ok() {
                other
            } else {
                return None;
            }
        }
    };
    Some(KeyPress::Combo(join(ctrl, alt, shift, meta, named)))
}

fn join(ctrl: bool, alt: bool, shift: bool, meta: bool, key: &str) -> String {
    let mut parts = Vec::new();
    if ctrl {
        parts.push("ctrl");
    }
    if alt {
        parts.push("alt");
    }
    if shift {
        parts.push("shift");
    }
    if meta {
        parts.push("super");
    }
    parts.push(key);
    parts.join("+")
}

/// "Browser · in the background", "Browser · visible", "Virtual desktop", "My desktop".
pub fn kind_label(screen: &ScreenInfo) -> String {
    match screen.kind {
        ScreenKind::Browser => match screen.mode {
            ScreenMode::Background => "Browser · in the background".to_string(),
            ScreenMode::Visible => "Browser · visible".to_string(),
        },
        kind => kind.label().to_string(),
    }
}

/// One line on what the screen is doing.
pub fn status_line(screen: &ScreenInfo) -> String {
    if screen.state == ScreenState::Closed {
        return match screen.actions {
            0 => "Closed".to_string(),
            1 => "Closed after 1 action".to_string(),
            count => format!("Closed after {count} actions"),
        };
    }
    if screen.state == ScreenState::Starting {
        return "Starting…".to_string();
    }
    if let Some(reason) = &screen.needs_person {
        return format!("Waiting for you: {reason}");
    }
    if screen.driver == ScreenDriver::Person {
        return "You have the screen; the agent waits".to_string();
    }
    if screen.state == ScreenState::Paused {
        return "Paused while you use the mouse or keyboard".to_string();
    }
    match (&screen.last_action, screen.actions) {
        (Some(last), count) if count > 0 => format!(
            "{last} · {count} action{}",
            if count == 1 { "" } else { "s" }
        ),
        _ => "Ready".to_string(),
    }
}

/// The screen a job works on, if it has one open (or had one lately).
pub fn screen_of_job<'a>(screens: &'a [ScreenInfo], job: &str) -> Option<&'a ScreenInfo> {
    screens
        .iter()
        .filter(|screen| screen.job.as_deref() == Some(job))
        .max_by_key(|screen| (screen.state != ScreenState::Closed, screen.opened_at))
}

/// Screens waiting for the person.
pub fn waiting_for_person(screens: &[ScreenInfo]) -> usize {
    screens
        .iter()
        .filter(|screen| screen.state != ScreenState::Closed && screen.needs_person.is_some())
        .count()
}

/// Screens open right now.
pub fn open_count(screens: &[ScreenInfo]) -> usize {
    screens
        .iter()
        .filter(|screen| screen.state != ScreenState::Closed)
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen() -> ScreenInfo {
        ScreenInfo {
            id: "s1".into(),
            title: "Check the site".into(),
            kind: ScreenKind::Browser,
            mode: ScreenMode::Background,
            state: ScreenState::Ready,
            driver: ScreenDriver::Agent,
            job: Some("j1".into()),
            url: None,
            page_title: None,
            width: 1280,
            height: 800,
            live_url: None,
            shot_url: None,
            needs_person: None,
            last_action: None,
            error: None,
            opened_at: 1,
            actions: 0,
        }
    }

    #[test]
    fn clicks_land_in_the_picture_not_the_bars() {
        // A 1280x800 picture in a 640x640 box: shown at 640x400, 120 px bars above and below.
        assert_eq!(
            picture_point(320.0, 320.0, 0.0, 0.0, 640.0, 640.0, 1280.0, 800.0),
            Some((640.0, 400.0))
        );
        assert_eq!(
            picture_point(0.0, 120.0, 0.0, 0.0, 640.0, 640.0, 1280.0, 800.0),
            Some((0.0, 0.0))
        );
        assert_eq!(
            picture_point(320.0, 50.0, 0.0, 0.0, 640.0, 640.0, 1280.0, 800.0),
            None
        );
        assert_eq!(
            picture_point(110.0, 70.0, 100.0, 50.0, 200.0, 125.0, 1280.0, 800.0),
            Some((64.0, 128.0))
        );
        assert_eq!(
            picture_point(1.0, 1.0, 0.0, 0.0, 0.0, 10.0, 10.0, 10.0),
            None
        );
    }

    #[test]
    fn keys_become_text_or_combinations() {
        assert_eq!(
            key_press("a", false, false, false, false),
            Some(KeyPress::Text("a".into()))
        );
        assert_eq!(
            key_press("A", false, false, true, false),
            Some(KeyPress::Text("A".into()))
        );
        assert_eq!(
            key_press("l", true, false, false, false),
            Some(KeyPress::Combo("ctrl+l".into()))
        );
        assert_eq!(
            key_press("T", true, false, true, false),
            Some(KeyPress::Combo("ctrl+shift+t".into()))
        );
        assert_eq!(
            key_press("Enter", false, false, false, false),
            Some(KeyPress::Combo("Return".into()))
        );
        assert_eq!(
            key_press("ArrowLeft", false, false, true, false),
            Some(KeyPress::Combo("shift+Left".into()))
        );
        assert_eq!(
            key_press("F5", false, false, false, false),
            Some(KeyPress::Combo("F5".into()))
        );
        assert_eq!(
            key_press(" ", false, false, false, false),
            Some(KeyPress::Text(" ".into()))
        );
        assert_eq!(key_press("Shift", false, false, true, false), None);
        assert_eq!(key_press("MediaPlay", false, false, false, false), None);
    }

    #[test]
    fn the_status_says_who_has_the_screen() {
        let mut item = screen();
        assert_eq!(status_line(&item), "Ready");
        item.last_action = Some("Clicked at 4, 5".into());
        item.actions = 3;
        assert_eq!(status_line(&item), "Clicked at 4, 5 · 3 actions");
        item.needs_person = Some("Sign in to the staging site".into());
        assert_eq!(
            status_line(&item),
            "Waiting for you: Sign in to the staging site"
        );
        item.needs_person = None;
        item.driver = ScreenDriver::Person;
        assert_eq!(status_line(&item), "You have the screen; the agent waits");
        item.state = ScreenState::Closed;
        assert_eq!(status_line(&item), "Closed after 3 actions");
        assert_eq!(kind_label(&screen()), "Browser · in the background");
    }

    #[test]
    fn a_job_finds_its_open_screen_first() {
        let mut old = screen();
        old.id = "old".into();
        old.state = ScreenState::Closed;
        old.opened_at = 5;
        let live = screen();
        let list = vec![old, live];
        assert_eq!(
            screen_of_job(&list, "j1").map(|s| s.id.as_str()),
            Some("s1")
        );
        assert_eq!(screen_of_job(&list, "j2"), None);
        assert_eq!(open_count(&list), 1);
        assert_eq!(waiting_for_person(&list), 0);
        assert_eq!(COMPUTER_CHOICES[0].0, "none");
    }
}
