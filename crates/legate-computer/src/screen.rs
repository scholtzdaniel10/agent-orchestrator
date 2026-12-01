//! One screen an agent drives, whatever is behind it.

use std::sync::Arc;

use async_trait::async_trait;
use legate_core::{ScreenKind, ScreenMode};
use tokio::sync::watch;

use crate::error::{ScreenError, ScreenResult};

/// One JPEG picture of a screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shot {
    pub jpeg: Vec<u8>,
    /// Size of the picture, in pixels. Agent coordinates are in this space.
    pub width: u32,
    pub height: u32,
}

/// The newest picture for the live view, or `None` before the first one.
pub type Frames = watch::Receiver<Option<Arc<Shot>>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

impl Button {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "middle" => Some(Self::Middle),
            _ => None,
        }
    }
}

/// What an agent (or the person, from the live view) does on a screen.
///
/// Coordinates are pixels in the screen's agent picture: the [`Shot`] that
/// [`Screen::screenshot`] returns. Each screen maps them to its own space.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// `count` is 1, 2 or 3. `modifiers` are held while clicking (`shift`, `ctrl`, `alt`, `super`).
    Click {
        x: f64,
        y: f64,
        button: Button,
        count: u8,
        modifiers: Vec<String>,
    },
    Move {
        x: f64,
        y: f64,
    },
    /// Press at `from`, move to `to`, release.
    Drag {
        from: (f64, f64),
        to: (f64, f64),
    },
    MouseDown {
        x: f64,
        y: f64,
        button: Button,
    },
    MouseUp {
        x: f64,
        y: f64,
        button: Button,
    },
    /// Literal text, typed into whatever has focus. `\n` presses Enter.
    Type {
        text: String,
    },
    /// One key combination in xdotool style: `ctrl+l`, `Return`, `shift+Tab`, `a`.
    Key {
        combo: String,
    },
    /// Hold a key combination down for `millis`.
    HoldKey {
        combo: String,
        millis: u64,
    },
    /// Scroll at a point. `dx`/`dy` are wheel clicks; positive `dy` scrolls down.
    Scroll {
        x: f64,
        y: f64,
        dx: f64,
        dy: f64,
    },
}

impl Action {
    /// A few words for the Screens panel: "Clicked at 640, 212".
    pub fn describe(&self) -> String {
        match self {
            Self::Click {
                x,
                y,
                count,
                button,
                ..
            } => {
                let what = match (button, count) {
                    (Button::Right, _) => "Right-clicked",
                    (Button::Middle, _) => "Middle-clicked",
                    (_, 2) => "Double-clicked",
                    (_, 3) => "Triple-clicked",
                    _ => "Clicked",
                };
                format!("{what} at {:.0}, {:.0}", x, y)
            }
            Self::Move { x, y } => format!("Moved to {:.0}, {:.0}", x, y),
            Self::Drag { from, to } => format!(
                "Dragged from {:.0}, {:.0} to {:.0}, {:.0}",
                from.0, from.1, to.0, to.1
            ),
            Self::MouseDown { .. } => "Pressed the mouse button".to_string(),
            Self::MouseUp { .. } => "Released the mouse button".to_string(),
            Self::Type { text } => {
                let count = text.chars().count();
                format!(
                    "Typed {count} character{}",
                    if count == 1 { "" } else { "s" }
                )
            }
            Self::Key { combo } => format!("Pressed {combo}"),
            Self::HoldKey { combo, .. } => format!("Held {combo}"),
            Self::Scroll { dy, dx, .. } => {
                let way = if *dy > 0.0 {
                    "down"
                } else if *dy < 0.0 {
                    "up"
                } else if *dx > 0.0 {
                    "right"
                } else {
                    "left"
                };
                format!("Scrolled {way}")
            }
        }
    }
}

/// What a screen shows, for the panel and for the agent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PageInfo {
    pub url: Option<String>,
    pub title: Option<String>,
}

/// One screen. Implementations are cheap to share (`Arc<dyn Screen>`), and every method may be
/// called from any Tokio worker.
#[async_trait]
pub trait Screen: Send + Sync {
    fn kind(&self) -> ScreenKind;

    fn mode(&self) -> ScreenMode;

    /// Size of the agent picture, in pixels.
    fn size(&self) -> (u32, u32);

    /// A JPEG of the whole screen at the agent picture's size.
    async fn screenshot(&self) -> ScreenResult<Shot>;

    /// A closer look at `region` (`x0, y0, x1, y1` in agent picture pixels), scaled up so its
    /// longer side is about `long_side` pixels.
    async fn zoom(&self, region: [f64; 4], long_side: u32) -> ScreenResult<Shot>;

    async fn act(&self, action: &Action) -> ScreenResult<()>;

    /// Pictures the screen pushes by itself while [`Screen::set_live`] is on (the browser's
    /// screencast). `None` means the caller polls [`Screen::screenshot`] instead.
    fn frames(&self) -> Option<Frames> {
        None
    }

    /// Someone is (or no longer is) watching the live view.
    async fn set_live(&self, _on: bool) {}

    fn page(&self) -> PageInfo {
        PageInfo::default()
    }

    /// Switch between background and visible, keeping the work (a browser reopens its pages).
    async fn set_mode(&self, _mode: ScreenMode) -> ScreenResult<()> {
        Err(ScreenError::Unsupported(
            "this screen cannot switch between background and visible".to_string(),
        ))
    }

    /// The person used their own mouse or keyboard since the screen's last action (only the
    /// person's own desktop can tell).
    fn person_active(&self) -> bool {
        false
    }

    /// How long ago the person last used their own mouse or keyboard, when they have since the
    /// screen's last action. `None` when they have not (or the screen cannot tell).
    fn person_input_age(&self) -> Option<std::time::Duration> {
        None
    }

    /// Start a program on the screen (the virtual desktop only).
    async fn launch(&self, _command: &str) -> ScreenResult<String> {
        Err(ScreenError::Unsupported(
            "only a virtual desktop can start programs".to_string(),
        ))
    }

    /// The browser behind the screen, for page-level tools.
    fn browser(&self) -> Option<&crate::browser::BrowserScreen> {
        None
    }

    /// Stop the screen and everything it started. Safe to call twice.
    async fn close(&self);
}
