//! Computer use for Legate's agents.
//!
//! A [`Screen`] is something an agent sees and drives: Legate's own browser
//! ([`browser::BrowserScreen`]), a Linux desktop on a virtual display
//! ([`virtual_display::VirtualScreen`]), or the person's own desktop
//! ([`desktop::DesktopScreen`], Windows only). The [`Hub`] opens and closes screens, decides who
//! drives each one (the agent, or the person who took over), serves each screen to its run as a
//! small MCP server of its own, and streams every screen to the Screens panel.

pub mod browser;
mod browser_js;
pub mod cdp;
#[cfg(windows)]
pub mod desktop;
mod error;
pub mod hub;
pub mod keys;
mod live;
pub mod picture;
mod screen;
pub mod tools;
pub mod virtual_display;

pub use error::{ScreenError, ScreenResult};
pub use hub::{Hub, OpenRequest};
pub use screen::{Action, Button, Frames, PageInfo, Screen, Shot};
