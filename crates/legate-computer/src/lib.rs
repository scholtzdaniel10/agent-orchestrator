//! Computer use for Legate's agents.
//!
//! A [`Screen`] is something an agent sees and drives: Legate's own browser
//! ([`browser::BrowserScreen`]), a Linux desktop on a virtual display
//! ([`virtual_display::VirtualScreen`]), or the person's own desktop
//! ([`desktop::DesktopScreen`], Windows only). The [`Hub`] opens and closes screens, decides who
//! drives each one (the agent, or the person who took over), serves each screen to its run as a
//! small MCP server of its own, and streams every screen to the Screens panel.

pub mod browser;
mod error;
pub mod keys;
pub mod picture;
mod screen;
pub mod virtual_display;
#[cfg(windows)]
pub mod desktop;

pub use error::{ScreenError, ScreenResult};
pub use screen::{Action, Button, Frames, PageInfo, Screen, Shot};
