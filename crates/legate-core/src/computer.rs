//! Computer use: screens an agent can see and drive.
//!
//! A screen is one of three kinds. A **browser** is Legate's own Chrome or Edge, with its own
//! profile, never the person's. A **virtual** desktop is a Linux desktop on a virtual display
//! (Xvfb, in WSL on Windows). **My desktop** is the person's own screen, and only when they
//! allow it in Settings.
//!
//! Every screen runs in one of two modes. **Background** never puts a window in front of the
//! person: the browser runs headless, the virtual desktop has no window at all. **Visible**
//! shows the work as it happens: a real browser window on the person's desktop. Either way the
//! Screens panel shows a live view, and the person can take over at any time.

use serde::{Deserialize, Serialize};

/// What an agent drives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ScreenKind {
    /// Legate's own browser.
    #[default]
    Browser,
    /// A Linux desktop on a virtual display.
    Virtual,
    /// The person's own desktop.
    Desktop,
}

impl ScreenKind {
    pub const ALL: [Self; 3] = [Self::Browser, Self::Virtual, Self::Desktop];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Browser => "browser",
            Self::Virtual => "virtual",
            Self::Desktop => "desktop",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == value)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Browser => "Browser",
            Self::Virtual => "Virtual desktop",
            Self::Desktop => "My desktop",
        }
    }

    /// The person's own desktop is always in front of them.
    pub const fn can_run_in_background(self) -> bool {
        !matches!(self, Self::Desktop)
    }
}

/// Whether the work shows on the person's screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ScreenMode {
    /// Nothing appears in front of the person; the Screens panel still shows it live.
    #[default]
    Background,
    /// A real window the person can watch.
    Visible,
}

impl ScreenMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Background => "background",
            Self::Visible => "visible",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "background" | "headless" => Some(Self::Background),
            "visible" | "headed" => Some(Self::Visible),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Background => "In the background",
            Self::Visible => "Visible",
        }
    }
}

/// A job's request for a screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ComputerUse {
    pub kind: ScreenKind,
    #[serde(default)]
    pub mode: ScreenMode,
    /// Where a browser starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

impl ComputerUse {
    /// The short forms the Lead's `propose_jobs` and the CLI accept: `browser`,
    /// `visible-browser`, `virtual-desktop`, `my-desktop`; `none` and `""` mean no computer.
    pub fn parse_short(value: &str) -> Result<Option<Self>, String> {
        let (kind, mode) = match value.trim() {
            "" | "none" | "no" | "off" => return Ok(None),
            "browser" | "background-browser" | "headless-browser" => {
                (ScreenKind::Browser, ScreenMode::Background)
            }
            "visible-browser" | "headed-browser" | "browser-visible" => {
                (ScreenKind::Browser, ScreenMode::Visible)
            }
            "virtual" | "virtual-desktop" => (ScreenKind::Virtual, ScreenMode::Background),
            "desktop" | "my-desktop" => (ScreenKind::Desktop, ScreenMode::Visible),
            other => {
                return Err(format!(
                    "computer must be browser, visible-browser, virtual-desktop or my-desktop, not {other}"
                ));
            }
        };
        Ok(Some(Self {
            kind,
            mode,
            url: None,
        }))
    }

    /// The short form [`ComputerUse::parse_short`] reads back.
    pub fn short(&self) -> &'static str {
        match (self.kind, self.mode) {
            (ScreenKind::Browser, ScreenMode::Background) => "browser",
            (ScreenKind::Browser, ScreenMode::Visible) => "visible-browser",
            (ScreenKind::Virtual, _) => "virtual-desktop",
            (ScreenKind::Desktop, _) => "my-desktop",
        }
    }

    /// "Browser, in the background", "Browser, visible", "Virtual desktop", "My desktop".
    pub fn label(&self) -> String {
        match self.kind {
            ScreenKind::Browser => match self.mode {
                ScreenMode::Background => "Browser, in the background".to_string(),
                ScreenMode::Visible => "Browser, visible".to_string(),
            },
            kind => kind.label().to_string(),
        }
    }

    /// The mode a screen of this kind really runs in.
    pub fn effective_mode(&self) -> ScreenMode {
        if self.kind.can_run_in_background() {
            self.mode
        } else {
            ScreenMode::Visible
        }
    }
}

/// Who is driving a screen right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ScreenDriver {
    #[default]
    Agent,
    Person,
}

/// How far a screen has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ScreenState {
    #[default]
    Starting,
    Ready,
    /// The person moved the mouse or typed on their own desktop; the agent waits.
    Paused,
    Closed,
    Failed,
}

/// One screen, as the Screens panel shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenInfo {
    pub id: String,
    pub title: String,
    pub kind: ScreenKind,
    pub mode: ScreenMode,
    pub state: ScreenState,
    pub driver: ScreenDriver,
    /// The job driving it, if a job opened it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<String>,
    /// A browser's current page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The page's title or the focused window's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_title: Option<String>,
    /// Size of the picture agents see, in pixels.
    pub width: u32,
    pub height: u32,
    /// MJPEG stream of the screen for an `<img>`, on 127.0.0.1 with a secret path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_url: Option<String>,
    /// One JPEG of the screen now, same secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shot_url: Option<String>,
    /// The agent asked the person to do something (sign in, solve a check); why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_person: Option<String>,
    /// What the agent did last, for the panel ("Clicked Sign in").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub opened_at: i64,
    /// Agent actions so far.
    #[serde(default)]
    pub actions: u64,
}

/// Input the person sends from the live view while they drive.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PersonInput {
    /// Coordinates are in the screen's picture, as `ScreenInfo.width` and `height` measure it.
    Click {
        x: f64,
        y: f64,
        #[serde(default)]
        button: Option<String>,
        #[serde(default)]
        count: Option<u8>,
    },
    Move {
        x: f64,
        y: f64,
    },
    Scroll {
        x: f64,
        y: f64,
        dx: f64,
        dy: f64,
    },
    /// Literal text.
    Text {
        text: String,
    },
    /// A key with modifiers, as `ctrl+l`, `Return`, `shift+Tab`.
    Key {
        combo: String,
    },
    /// Browser only.
    Navigate {
        url: String,
    },
}

/// Settings > Computer use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ComputerPrefs {
    /// Jobs may use a computer at all.
    pub enabled: bool,
    /// The mode a screen opens in when the job does not say.
    pub default_mode: ScreenMode,
    /// `auto`, `chrome`, `edge`, or a path to a Chromium-based browser.
    pub browser: String,
    /// Keep one browser profile, so a site you sign in to stays signed in for later jobs.
    pub keep_sign_ins: bool,
    /// Jobs may drive your own desktop. Off unless you turn it on.
    pub allow_desktop: bool,
    /// On your desktop, the agent stops while you use the mouse or keyboard.
    pub pause_on_input: bool,
    /// WSL distribution for the virtual desktop on Windows. Empty uses the default.
    pub wsl_distro: String,
    /// Screens open at once.
    pub max_screens: u32,
}

impl Default for ComputerPrefs {
    fn default() -> Self {
        Self {
            enabled: true,
            default_mode: ScreenMode::Background,
            browser: "auto".to_string(),
            keep_sign_ins: true,
            allow_desktop: false,
            pause_on_input: true,
            wsl_distro: String::new(),
            max_screens: 4,
        }
    }
}

/// Largest number of screens open at once that Settings allows.
pub const MAX_SCREENS_LIMIT: u32 = 8;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_forms_read_back() {
        for short in [
            "browser",
            "visible-browser",
            "virtual-desktop",
            "my-desktop",
        ] {
            let use_ = ComputerUse::parse_short(short).unwrap().unwrap();
            assert_eq!(use_.short(), short);
        }
        assert_eq!(ComputerUse::parse_short("none").unwrap(), None);
        assert_eq!(ComputerUse::parse_short("").unwrap(), None);
        assert!(ComputerUse::parse_short("printer").is_err());
    }

    #[test]
    fn my_desktop_is_always_visible() {
        let mine = ComputerUse {
            kind: ScreenKind::Desktop,
            mode: ScreenMode::Background,
            url: None,
        };
        assert_eq!(mine.effective_mode(), ScreenMode::Visible);
        let browser = ComputerUse::parse_short("browser").unwrap().unwrap();
        assert_eq!(browser.effective_mode(), ScreenMode::Background);
    }

    #[test]
    fn person_input_reads_from_the_ui() {
        let input: PersonInput =
            serde_json::from_str(r#"{"type":"click","x":10.5,"y":4,"count":2}"#).unwrap();
        assert_eq!(
            input,
            PersonInput::Click {
                x: 10.5,
                y: 4.0,
                button: None,
                count: Some(2)
            }
        );
        let prefs: ComputerPrefs = serde_json::from_str("{}").unwrap();
        assert_eq!(prefs, ComputerPrefs::default());
        assert!(!prefs.allow_desktop);
    }
}
